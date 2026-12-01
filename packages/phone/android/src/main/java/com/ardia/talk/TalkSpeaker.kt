package com.ardia.talk

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.media.PlaybackParams
import android.os.Handler
import android.os.Looper
import android.os.Process
import android.os.SystemClock
import androidx.annotation.MainThread
import java.io.File
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

@MainThread
class TalkSpeaker private constructor(
    private val tts: Phonon,
    private val worker: ExecutorService,
    initialVoice: String,
) {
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
    val voices: List<String> get() = tts.voices

    var onFinished: (() -> Unit)? = null
    var onFirstAudio: ((Long) -> Unit)? = null
    var onFailure: ((String) -> Unit)? = null
    var onUtterance: ((Int, String) -> Unit)? = null
    var onProgress: ((Double) -> Unit)? = null
    var onStopped: ((Long) -> Unit)? = null

    var rate: Float = 1f
        set(value) {
            field = if (value.isFinite()) value.coerceIn(MIN_RATE, MAX_RATE) else 1f
            playback?.applyRate(field)
        }

    private val main = Handler(Looper.getMainLooper())
    private var playback: Playback? = null
    private var needsRestart = false
    private var closed = false
    private var recorder: Recorder? = null

    @Volatile
    private var requestedVoice: String? = null
    private val voiceWaiters = mutableListOf<(Result<Unit>) -> Unit>()

    fun setVoice(name: String, done: ((Result<Unit>) -> Unit)? = null) {
        val chosen = TalkVoiceFolder.voiceName(name)?.takeIf { it in tts.voices }
        if (chosen == null || closed) {
            done?.invoke(Result.failure(IllegalArgumentException("no voice named that")))
            return
        }
        requestedVoice = chosen
        done?.let { voiceWaiters += it }
        if (!isSpeaking) worker.execute { applyRequestedVoice() }
    }

    fun record(file: File) {
        recorder?.finish()
        recorder = Recorder(file)
    }

    fun finishRecording() {
        recorder?.finish()
        recorder = null
    }

    fun play(texts: List<String>, from: Int = 0) {
        halt()
        if (closed) return
        blocks = texts.map { it.trim() }.filter { it.isNotEmpty() }
        val start = from.coerceAtLeast(0)
        if (start >= blocks.size) return
        currentBlock = start
        isSpeaking = true
        isPaused = false
        reportProgress()
        val current = Playback(rate, recorder)
        playback = current
        val queued = blocks
        worker.execute { drain(current, queued, start) }
    }

    fun pause() {
        if (!isSpeaking || isPaused) return
        isPaused = true
        playback?.pause()
    }

    fun resume() {
        if (!isSpeaking || !isPaused) return
        isPaused = false
        if (needsRestart) {
            play(blocks, currentBlock)
            return
        }
        playback?.resume()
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
        worker.execute { tts.close() }
        worker.shutdown()
    }

    private fun halt() {
        needsRestart = false
        isSpeaking = false
        isPaused = false
        val ending = playback ?: return
        playback = null
        val stoppedAt = SystemClock.elapsedRealtime()
        ending.cancel()
        if (!worker.isShutdown) worker.execute {
            ending.release()
            val waited = SystemClock.elapsedRealtime() - stoppedAt
            main.post { onStopped?.invoke(waited) }
        }
    }

    private fun drain(current: Playback, queued: List<String>, from: Int) {
        Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
        var index = from
        while (index < queued.size && !current.cancelled) {
            applyRequestedVoice()
            val block = index
            main.post { if (playback === current) onUtterance?.invoke(block, queued[block]) }
            val failure = runCatching { tts.speak(queued[block]) { pcm -> current.write(pcm, block) } }.exceptionOrNull()
            if (current.cancelled) return
            if (current.dead) {
                main.post { restartAfterDeadTrack(current) }
                return
            }
            if (failure != null) {
                main.post {
                    if (playback !== current) return@post
                    stop()
                    onFailure?.invoke(failure.message ?: failure.javaClass.simpleName)
                }
                return
            }
            index++
        }
        if (current.cancelled) return
        current.finishWriting()
        main.post { settleIfDone(current) }
    }

    private fun applyRequestedVoice() {
        val wanted = requestedVoice ?: return
        requestedVoice = null
        val result = runCatching { tts.setVoice(wanted) }
        main.post {
            if (result.isSuccess) voice = wanted
            val waiting = voiceWaiters.toList()
            voiceWaiters.clear()
            waiting.forEach { it(result) }
        }
    }

    private fun restartAfterDeadTrack(current: Playback) {
        if (playback !== current || !isSpeaking) return
        if (isPaused) needsRestart = true else play(blocks, currentBlock)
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
        if (!worker.isShutdown) worker.execute { current.release() }
        onProgress?.invoke(1.0)
        onFinished?.invoke()
    }

    private inner class Playback(rate: Float, private val recorder: Recorder?) {
        private val lock = ReentrantLock()
        private val room = lock.newCondition()
        private val askedAt = SystemClock.elapsedRealtime()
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

        private val track: AudioTrack = AudioTrack.Builder()
            .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
            .setAudioFormat(AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_FLOAT).setSampleRate(SAMPLE_RATE).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
            .setTransferMode(AudioTrack.MODE_STREAM)
            .setBufferSizeInBytes(maxOf(AudioTrack.getMinBufferSize(SAMPLE_RATE, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_FLOAT), BUFFER_FRAMES * 4))
            .build()

        init {
            applyRate(rate)
            track.setPositionNotificationPeriod(PROGRESS_FRAMES)
            track.setPlaybackPositionUpdateListener(object : AudioTrack.OnPlaybackPositionUpdateListener {
                override fun onMarkerReached(track: AudioTrack) = heard(this@Playback)
                override fun onPeriodicNotification(track: AudioTrack) = heard(this@Playback)
            }, main)
        }

        fun applyRate(rate: Float) {
            lock.withLock {
                if (!released) runCatching { track.playbackParams = PlaybackParams().setSpeed(rate).setPitch(1f) }
            }
        }

        fun head(): Long = lock.withLock { if (released) 0L else track.playbackHeadPosition.toLong() and 0xffffffffL }

        fun write(pcm: FloatArray, block: Int): Boolean {
            lock.withLock {
                if (cancelled) return false
                if (starts.lastOrNull()?.second != block) starts += written to block
                if (!firstReported) {
                    firstReported = true
                    val waited = SystemClock.elapsedRealtime() - askedAt
                    main.post { firstAudio(this, waited) }
                }
            }
            recorder?.write(pcm)
            return push(pcm)
        }

        private fun push(pcm: FloatArray): Boolean {
            var offset = 0
            while (offset < pcm.size) {
                val count = lock.withLock {
                    if (cancelled || released) return false
                    track.write(pcm, offset, pcm.size - offset, AudioTrack.WRITE_NON_BLOCKING)
                }
                if (count < 0) {
                    dead = true
                    return false
                }
                offset += count
                lock.withLock {
                    written += count
                    if (!started && !paused && written >= PREROLL_FRAMES) startLocked()
                    if (cancelled) return false
                    if (offset < pcm.size) room.await(WAIT_MILLIS, TimeUnit.MILLISECONDS)
                }
            }
            return true
        }

        fun finishWriting() {
            val end = lock.withLock { written }
            push(FloatArray(PAD_FRAMES))
            lock.withLock {
                total = end
                if (!started && !paused) startLocked()
                if (!released && total > 0) track.setNotificationMarkerPosition(total.coerceAtMost(Int.MAX_VALUE.toLong()).toInt())
            }
        }

        fun playedThrough(): Boolean = lock.withLock {
            total == 0L || (total > 0 && !released && (track.playbackHeadPosition.toLong() and 0xffffffffL) >= total)
        }

        fun blockAt(head: Long): Int? = lock.withLock { starts.lastOrNull { it.first <= head }?.second }

        fun pause() {
            lock.withLock {
                paused = true
                if (started && !released) track.pause()
            }
        }

        fun resume() {
            lock.withLock {
                paused = false
                if (!released) {
                    if (started) track.play() else if (written >= PREROLL_FRAMES || total >= 0) startLocked()
                }
                room.signalAll()
            }
        }

        fun cancel() {
            lock.withLock {
                cancelled = true
                if (!released) {
                    track.pause()
                    track.flush()
                }
                room.signalAll()
            }
        }

        fun release() {
            lock.withLock {
                if (released) return
                released = true
                cancelled = true
                track.setPlaybackPositionUpdateListener(null)
                track.release()
                room.signalAll()
            }
        }

        private fun startLocked() {
            if (released) return
            track.play()
            started = true
        }
    }

    private class Recorder(file: File) {
        private val lock = Any()
        private var out: RandomAccessFile? = RandomAccessFile(file, "rw").apply {
            setLength(0)
            write(ByteArray(WAV_HEADER))
        }
        private var samples = 0L

        fun write(pcm: FloatArray) {
            synchronized(lock) {
                val target = out ?: return
                val bytes = ByteBuffer.allocate(pcm.size * 2).order(ByteOrder.LITTLE_ENDIAN)
                for (sample in pcm) bytes.putShort((sample.coerceIn(-1f, 1f) * 32767f).toInt().toShort())
                target.write(bytes.array())
                samples += pcm.size
            }
        }

        fun finish() {
            synchronized(lock) {
                val target = out ?: return
                out = null
                val data = (samples * 2).coerceAtMost(Int.MAX_VALUE.toLong() - 36).toInt()
                val header = ByteBuffer.allocate(WAV_HEADER).order(ByteOrder.LITTLE_ENDIAN)
                    .put("RIFF".toByteArray()).putInt(36 + data).put("WAVEfmt ".toByteArray()).putInt(16)
                    .putShort(1).putShort(1).putInt(SAMPLE_RATE).putInt(SAMPLE_RATE * 2).putShort(2).putShort(16)
                    .put("data".toByteArray()).putInt(data)
                target.seek(0)
                target.write(header.array())
                target.close()
            }
        }
    }

    companion object {
        const val SAMPLE_RATE = Phonon.SAMPLE_RATE
        const val PREROLL_FRAMES = SAMPLE_RATE / 10
        const val MIN_RATE = 0.5f
        const val MAX_RATE = 2f
        const val DEFAULT_VOICE = "Harper"
        const val WARM_UP_TEXT = "Ready."
        private const val PROGRESS_FRAMES = SAMPLE_RATE / 10
        private const val BUFFER_FRAMES = SAMPLE_RATE / 2
        private const val PAD_FRAMES = SAMPLE_RATE / 4
        private const val WAIT_MILLIS = 20L
        private const val WAV_HEADER = 44

        fun load(models: File, voice: String?, warmUp: Boolean = true, threads: Int = Phonon.DEFAULT_THREADS, done: (Result<TalkSpeaker>) -> Unit) {
            val worker = Executors.newSingleThreadExecutor { Thread(it, "talk-speaker") }
            val main = Handler(Looper.getMainLooper())
            worker.execute {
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
                main.post {
                    val result = loaded.map { (tts, chosen) -> TalkSpeaker(tts, worker, chosen) }
                    if (result.isFailure) worker.shutdown()
                    done(result)
                }
            }
        }
    }
}
