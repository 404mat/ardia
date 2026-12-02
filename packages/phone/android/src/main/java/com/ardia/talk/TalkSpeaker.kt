package com.ardia.talk

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.media.PlaybackParams
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.Process
import android.os.SystemClock
import androidx.annotation.MainThread
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.CancellationException
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

@MainThread
class TalkSpeaker internal constructor(
    private val engine: Engine,
    private val seams: Seams,
    initialVoice: String,
) {
    interface Engine {
        val voices: List<String>
        fun setVoice(name: String)
        fun speak(text: String, onAudio: (FloatArray) -> Boolean)
        fun close()
    }

    interface Track {
        fun write(pcm: FloatArray, offset: Int, count: Int): Int
        fun play()
        fun pause()
        fun flush()
        fun release()
        fun head(): Long
        fun setSpeed(rate: Float)
        fun setMarker(frames: Long)
        fun startThresholdFrames(): Long
    }

    interface Seams {
        fun track(onHead: () -> Unit): Track
        fun work(task: () -> Unit): Boolean
        fun stopWork()
        fun main(task: () -> Unit)
        fun mainAfter(millis: Long, task: () -> Unit)
        fun now(): Long
        fun audioPriority() {}
        fun recordingFile(file: File): RandomAccessFile = RandomAccessFile(file, "rw")
    }

    var isSpeaking = false
        private set
    var isPaused = false
        private set
    var voice: String = initialVoice
        private set
    var currentBlock = 0
        private set
    var blocks: List<String> = emptyList()
        private set
    val voices: List<String> get() = engine.voices

    var onFinished: (() -> Unit)? = null
    var onFirstAudio: ((Long) -> Unit)? = null
    var onFailure: ((String) -> Unit)? = null
    var onUtterance: ((Int, String) -> Unit)? = null
    var onProgress: ((Double) -> Unit)? = null
    var onStopped: ((Long) -> Unit)? = null
    var onRecordingFailed: ((Throwable) -> Unit)? = null

    var rate: Float = 1f
        set(value) {
            field = if (value.isFinite()) value.coerceIn(MIN_RATE, MAX_RATE) else 1f
            playback?.applyRate(field)
        }

    private var playback: Playback? = null
    private var needsRestart = false
    private var deadRestarts = 0
    private var stallSince = 0L
    private var closed = false
    private var recorder: Recorder? = null

    private class VoiceRequest(val name: String, val waiters: List<(Result<Unit>) -> Unit>)

    private val voiceLock = Any()
    private var pendingVoice: VoiceRequest? = null

    fun setVoice(name: String, done: ((Result<Unit>) -> Unit)? = null) {
        val chosen = TalkVoiceFolder.voiceName(name)?.takeIf { it in engine.voices }
        if (chosen == null || closed) {
            done?.invoke(Result.failure(IllegalArgumentException("no voice named that")))
            return
        }
        val request = VoiceRequest(chosen, listOfNotNull(done))
        val superseded = synchronized(voiceLock) { pendingVoice.also { pendingVoice = request } }
        superseded?.waiters?.forEach { it(Result.failure(CancellationException("a later voice change replaced this one"))) }
        if (!seams.work { applyRequestedVoice() }) failPendingVoice("Talk to Me is closed")
    }

    fun record(file: File): Result<Unit> {
        finishRecording().onFailure { onRecordingFailed?.invoke(it) }
        return runCatching {
            val opened = seams.recordingFile(file)
            try {
                Recorder(opened)
            } catch (failure: Exception) {
                runCatching { opened.close() }
                throw failure
            }
        }.onSuccess { recorder = it }.map { }
    }

    fun finishRecording(): Result<Unit> {
        val ending = recorder ?: return Result.success(Unit)
        recorder = null
        return ending.finish()
    }

    fun play(texts: List<String>, from: Int = 0) {
        deadRestarts = 0
        start(texts, from)
    }

    fun pause() {
        if (!isSpeaking || isPaused) return
        isPaused = true
        playback?.pause()
    }

    fun resume() {
        if (!isSpeaking || !isPaused) return
        isPaused = false
        stallSince = seams.now()
        val current = playback
        if (needsRestart || current == null) {
            start(blocks, currentBlock)
            return
        }
        if (!current.resume()) restartAfterDeadTrack(current)
    }

    fun stop() {
        halt()
        blocks = emptyList()
        currentBlock = 0
    }

    fun close() {
        if (closed) return
        stop()
        finishRecording()
        closed = true
        failPendingVoice("Talk to Me is closed")
        seams.work { engine.close() }
        seams.stopWork()
    }

    private fun start(texts: List<String>, from: Int) {
        halt()
        if (closed) return
        blocks = texts.map { it.trim() }.filter { it.isNotEmpty() }
        val first = from.coerceAtLeast(0)
        if (first >= blocks.size) return
        val current = try {
            Playback(rate, recorder)
        } catch (failure: Exception) {
            blocks = emptyList()
            onFailure?.invoke("the audio output didn't start: ${failure.message ?: failure.javaClass.simpleName}")
            return
        }
        currentBlock = first
        isSpeaking = true
        isPaused = false
        playback = current
        reportProgress()
        val queued = blocks
        if (!seams.work { drain(current, queued, first) }) {
            failed(current, "Talk to Me is closed")
            return
        }
        stallSince = seams.now()
        watch(current, -1L)
    }

    private fun halt() {
        needsRestart = false
        isSpeaking = false
        isPaused = false
        val ending = playback ?: return
        playback = null
        val stoppedAt = seams.now()
        ending.cancel()
        val queued = seams.work {
            ending.release()
            val waited = seams.now() - stoppedAt
            seams.main { onStopped?.invoke(waited) }
        }
        if (!queued) ending.release()
    }

    private fun drain(current: Playback, queued: List<String>, from: Int) {
        try {
            seams.audioPriority()
            var index = from
            while (index < queued.size && !current.ended) {
                applyRequestedVoice()
                val block = index
                seams.main { if (playback === current) onUtterance?.invoke(block, queued[block]) }
                engine.speak(queued[block]) { pcm -> current.write(pcm, block) }
                if (current.ended) break
                index++
            }
            if (!current.ended) current.finishWriting()
        } catch (failure: Exception) {
            seams.main { failed(current, failure.message ?: failure.javaClass.simpleName) }
            return
        }
        val refused = current.refused
        when {
            refused != null -> seams.main { failed(current, "the audio output refused the audio (error $refused)") }
            current.dead -> seams.main { restartAfterDeadTrack(current) }
            !current.cancelled -> seams.main { settleIfDone(current) }
        }
    }

    private fun applyRequestedVoice() {
        val request = synchronized(voiceLock) { pendingVoice.also { pendingVoice = null } } ?: return
        val result = runCatching { engine.setVoice(request.name) }
        seams.main {
            if (result.isSuccess) voice = request.name
            request.waiters.forEach { it(result) }
        }
    }

    private fun failPendingVoice(message: String) {
        val request = synchronized(voiceLock) { pendingVoice.also { pendingVoice = null } } ?: return
        request.waiters.forEach { it(Result.failure(IllegalStateException(message))) }
    }

    private fun watch(current: Playback, lastHead: Long) {
        seams.mainAfter(WATCH_MILLIS) {
            if (playback !== current) return@mainAfter
            heard(current)
            if (playback !== current) return@mainAfter
            val now = seams.now()
            val head = current.head()
            if (isPaused || head != lastHead || !current.hasQueuedAudio(head)) stallSince = now
            if (now - stallSince >= STALL_MILLIS) {
                current.markDead()
                restartAfterDeadTrack(current)
            } else {
                watch(current, head)
            }
        }
    }

    private fun restartAfterDeadTrack(current: Playback) {
        if (playback !== current || !isSpeaking) return
        current.blockAt(current.head())?.takeIf { it > currentBlock }?.let { currentBlock = it }
        deadRestarts += 1
        if (deadRestarts > MAX_DEAD_RESTARTS) {
            failed(current, "the audio output stopped")
            return
        }
        if (isPaused) needsRestart = true else start(blocks, currentBlock)
    }

    private fun failed(current: Playback, message: String) {
        if (playback !== current) return
        stop()
        onFailure?.invoke(message)
    }

    private fun heard(current: Playback) {
        if (playback !== current) return
        val block = current.blockAt(current.head())
        if (block != null && block != currentBlock) {
            currentBlock = block
            reportProgress()
        }
        settleIfDone(current)
    }

    private fun firstAudio(current: Playback, waited: Long) {
        if (playback === current) onFirstAudio?.invoke(waited)
    }

    private fun reportProgress() {
        if (blocks.isEmpty()) return
        onProgress?.invoke(currentBlock.toDouble() / blocks.size)
    }

    private fun settleIfDone(current: Playback) {
        if (playback !== current || !isSpeaking || !current.playedThrough()) return
        isSpeaking = false
        isPaused = false
        playback = null
        deadRestarts = 0
        if (!seams.work { current.release() }) current.release()
        val progressed = onProgress
        val finished = onFinished
        progressed?.invoke(1.0)
        finished?.invoke()
    }

    private inner class Playback(rate: Float, private val recorder: Recorder?) {
        private val lock = ReentrantLock()
        private val room = lock.newCondition()
        private val askedAt = seams.now()
        private val starts = mutableListOf<Pair<Long, Int>>()
        private var written = 0L
        private var total = -1L
        private var started = false
        private var paused = false
        private var firstReported = false
        private var released = false

        @Volatile
        var cancelled = false
            private set

        @Volatile
        var dead = false
            private set

        @Volatile
        var refused: Int? = null
            private set

        val ended: Boolean get() = cancelled || dead || refused != null

        private val track: Track = seams.track { heard(this) }

        init {
            applyRate(rate)
        }

        fun applyRate(rate: Float) {
            lock.withLock { if (!released) runCatching { track.setSpeed(rate) } }
        }

        fun head(): Long = lock.withLock { if (released) 0L else runCatching { track.head() }.getOrDefault(0L) }

        fun hasQueuedAudio(head: Long): Boolean = lock.withLock { started && !paused && head < written }

        fun write(pcm: FloatArray, block: Int): Boolean {
            lock.withLock {
                if (ended) return false
                if (starts.lastOrNull()?.second != block) starts += written to block
            }
            recorder?.write(pcm)
            return push(pcm)
        }

        private fun push(pcm: FloatArray): Boolean {
            var offset = 0
            while (offset < pcm.size) {
                val count = lock.withLock {
                    if (ended || released) return false
                    track.write(pcm, offset, pcm.size - offset)
                }
                if (count == DEAD_OBJECT) {
                    markDead()
                    return false
                }
                if (count < 0) {
                    lock.withLock {
                        refused = count
                        room.signalAll()
                    }
                    return false
                }
                offset += count
                lock.withLock {
                    if (!firstReported && count > 0) {
                        firstReported = true
                        val waited = seams.now() - askedAt
                        seams.main { firstAudio(this, waited) }
                    }
                    written += count
                    if (!started && !paused && written >= PREROLL_FRAMES) startLocked()
                    if (ended) return false
                    if (offset < pcm.size) room.await(WAIT_MILLIS, TimeUnit.MILLISECONDS)
                }
            }
            return true
        }

        fun finishWriting(): Boolean {
            val end = lock.withLock { written }
            if (!push(FloatArray(PAD_FRAMES))) return false
            val unprimed = lock.withLock { if (released) 0L else runCatching { track.startThresholdFrames() }.getOrDefault(0L) - written }
            if (unprimed > 0 && !push(FloatArray(unprimed.coerceAtMost(Int.MAX_VALUE.toLong()).toInt()))) return false
            lock.withLock {
                total = end
                if (!started && !paused) startLocked()
                if (!released && total > 0) track.setMarker(total)
            }
            return true
        }

        fun playedThrough(): Boolean = lock.withLock {
            total == 0L || (total > 0 && !released && runCatching { track.head() }.getOrDefault(0L) >= total)
        }

        fun blockAt(head: Long): Int? = lock.withLock { starts.lastOrNull { it.first <= head }?.second }

        fun pause() {
            lock.withLock {
                paused = true
                if (started && !released) runCatching { track.pause() }
            }
        }

        fun resume(): Boolean = lock.withLock {
            paused = false
            room.signalAll()
            if (released) return@withLock true
            runCatching {
                if (started) track.play() else if (written >= PREROLL_FRAMES || total >= 0) startLocked()
            }.isSuccess
        }

        fun markDead() {
            lock.withLock {
                dead = true
                room.signalAll()
            }
        }

        fun cancel() {
            lock.withLock {
                cancelled = true
                if (!released) {
                    runCatching { track.pause() }
                    runCatching { track.flush() }
                }
                room.signalAll()
            }
        }

        fun release() {
            lock.withLock {
                if (released) return
                released = true
                cancelled = true
                runCatching { track.release() }
                room.signalAll()
            }
        }

        private fun startLocked() {
            if (released) return
            track.play()
            started = true
        }
    }

    private class Recorder(file: RandomAccessFile) {
        private val lock = Any()
        private var out: RandomAccessFile? = file.apply {
            setLength(0)
            write(ByteArray(WAV_HEADER))
        }
        private var samples = 0L
        private var failure: IOException? = null

        fun write(pcm: FloatArray) {
            synchronized(lock) {
                val target = out ?: return
                val bytes = ByteBuffer.allocate(pcm.size * 2).order(ByteOrder.LITTLE_ENDIAN)
                for (sample in pcm) bytes.putShort((sample.coerceIn(-1f, 1f) * 32767f).toInt().toShort())
                try {
                    target.write(bytes.array())
                    samples += pcm.size
                } catch (error: IOException) {
                    failure = error
                    out = null
                    runCatching { target.close() }
                }
            }
        }

        fun finish(): Result<Unit> {
            synchronized(lock) {
                failure?.let { return Result.failure(it) }
                val target = out ?: return Result.success(Unit)
                out = null
                return finishWriting(target)
            }
        }

        private fun finishWriting(target: RandomAccessFile): Result<Unit> =
            runCatching {
                target.use {
                    val data = (samples * 2).coerceAtMost(Int.MAX_VALUE.toLong() - 36).toInt()
                    val header = ByteBuffer.allocate(WAV_HEADER).order(ByteOrder.LITTLE_ENDIAN)
                        .put("RIFF".toByteArray()).putInt(36 + data).put("WAVEfmt ".toByteArray()).putInt(16)
                        .putShort(1).putShort(1).putInt(SAMPLE_RATE).putInt(SAMPLE_RATE * 2).putShort(2).putShort(16)
                        .put("data".toByteArray()).putInt(data)
                    it.seek(0)
                    it.write(header.array())
                }
            }
    }

    private class AudioTrackOutput(onHead: () -> Unit, main: Handler) : Track {
        private val track = AudioTrack.Builder()
            .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
            .setAudioFormat(AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_FLOAT).setSampleRate(SAMPLE_RATE).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
            .setTransferMode(AudioTrack.MODE_STREAM)
            .setBufferSizeInBytes(maxOf(AudioTrack.getMinBufferSize(SAMPLE_RATE, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_FLOAT) * (MAX_RATE.toInt() + 1), BUFFER_FRAMES * 4))
            .build()

        init {
            if (track.state != AudioTrack.STATE_INITIALIZED) {
                track.release()
                throw IllegalStateException("the audio track didn't initialise")
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) track.setStartThresholdInFrames(PREROLL_FRAMES)
            track.setPositionNotificationPeriod(PROGRESS_FRAMES)
            track.setPlaybackPositionUpdateListener(object : AudioTrack.OnPlaybackPositionUpdateListener {
                override fun onMarkerReached(track: AudioTrack) = onHead()
                override fun onPeriodicNotification(track: AudioTrack) = onHead()
            }, main)
        }

        override fun write(pcm: FloatArray, offset: Int, count: Int): Int = track.write(pcm, offset, count, AudioTrack.WRITE_NON_BLOCKING)
        override fun play() = track.play()
        override fun pause() = track.pause()
        override fun flush() = track.flush()
        override fun head(): Long = track.playbackHeadPosition.toLong() and 0xffffffffL
        override fun setSpeed(rate: Float) {
            track.playbackParams = PlaybackParams().setSpeed(rate).setPitch(1f)
        }
        override fun setMarker(frames: Long) {
            track.setNotificationMarkerPosition(frames.coerceAtMost(Int.MAX_VALUE.toLong()).toInt())
        }
        override fun release() {
            track.setPlaybackPositionUpdateListener(null)
            track.release()
        }
        override fun startThresholdFrames(): Long =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PREROLL_FRAMES.toLong() else track.bufferSizeInFrames.toLong()
    }

    private class PhononEngine(private val tts: Phonon) : Engine {
        override val voices: List<String> get() = tts.voices
        override fun setVoice(name: String) = tts.setVoice(name)
        override fun speak(text: String, onAudio: (FloatArray) -> Boolean) {
            tts.speak(text, onAudio)
        }
        override fun close() = tts.close()
    }

    private class AndroidSeams : Seams {
        private val handler = Handler(Looper.getMainLooper())
        private val worker = Executors.newSingleThreadExecutor { Thread(it, "talk-speaker") }

        override fun track(onHead: () -> Unit): Track = AudioTrackOutput(onHead, handler)
        override fun work(task: () -> Unit): Boolean =
            try {
                worker.execute(task)
                true
            } catch (_: RejectedExecutionException) {
                false
            }
        override fun stopWork() = worker.shutdown()
        override fun main(task: () -> Unit) {
            handler.post(task)
        }
        override fun mainAfter(millis: Long, task: () -> Unit) {
            handler.postDelayed(task, millis)
        }
        override fun now(): Long = SystemClock.elapsedRealtime()
        override fun audioPriority() = Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
    }

    companion object {
        const val SAMPLE_RATE = Phonon.SAMPLE_RATE
        const val PREROLL_FRAMES = SAMPLE_RATE / 10
        const val MIN_RATE = 0.5f
        const val MAX_RATE = 2f
        const val DEFAULT_VOICE = "Harper"
        const val WARM_UP_TEXT = "Ready."
        internal const val PAD_FRAMES = SAMPLE_RATE / 4
        internal const val WATCH_MILLIS = 1_000L
        internal const val STALL_MILLIS = 3_000L
        internal const val MAX_DEAD_RESTARTS = 2
        internal const val DEAD_OBJECT = AudioTrack.ERROR_DEAD_OBJECT
        private const val PROGRESS_FRAMES = SAMPLE_RATE / 10
        private const val BUFFER_FRAMES = SAMPLE_RATE / 2
        private const val WAIT_MILLIS = 20L
        private const val WAV_HEADER = 44

        fun load(models: File, voice: String?, warmUp: Boolean = true, threads: Int = Phonon.DEFAULT_THREADS, done: (Result<TalkSpeaker>) -> Unit) {
            val seams = AndroidSeams()
            val queued = seams.work {
                val loaded = runCatching {
                    val tts = Phonon.load(models, threads = threads)
                    try {
                        val chosen = TalkVoiceFolder.voiceName(voice)?.takeIf { it in tts.voices } ?: DEFAULT_VOICE
                        tts.setVoice(chosen)
                        if (warmUp) tts.speak(WARM_UP_TEXT) { true }
                        tts to chosen
                    } catch (failure: Throwable) {
                        tts.close()
                        throw failure
                    }
                }
                seams.main {
                    val result = loaded.map { (tts, chosen) -> TalkSpeaker(PhononEngine(tts), seams, chosen) }
                    if (result.isFailure) seams.stopWork()
                    done(result)
                }
            }
            if (!queued) done(Result.failure(IllegalStateException("Talk to Me couldn't start its worker")))
        }
    }
}
