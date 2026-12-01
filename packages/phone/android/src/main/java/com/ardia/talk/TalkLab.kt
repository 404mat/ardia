package com.ardia.talk

import android.app.Activity
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import com.ardia.phone.LaunchExtras
import java.io.File

object TalkLab {
    const val MODELS = "ArdiaTalkToMeModels"
    const val SAY = "ArdiaTalkToMeSay"
    const val RECORD = "ArdiaTalkToMeRecord"
    const val VOICE = "ArdiaTalkToMeVoice"
    const val SPEED = "ArdiaTalkToMeSpeed"
    const val WARM_UP = "ArdiaTalkToMeWarmUp"
    const val STOP_AFTER = "ArdiaTalkToMeStopAfter"
    const val SWITCH_VOICE = "ArdiaTalkToMeSwitchVoice"
    const val SWITCH_AFTER = "ArdiaTalkToMeSwitchAfter"
    const val BLOCK_SEPARATOR = " | "
    const val STORE = "talk-to-me"
    private const val TAG = "TALKTOME"
    private const val SAMPLE = "Hello from Ardia. This is Talk to Me, reading on this phone."

    private class Launch(
        val models: File,
        val roots: List<File>,
        val store: File,
        val texts: List<String>,
        val recording: File?,
        val blockLog: File?,
        val voice: String?,
        val warmUp: Boolean,
        val speed: Float?,
        val stopAfter: Double?,
        val switchTo: Pair<String, Double>?,
    )

    private class Session(val id: Int, val launch: Launch) {
        var speaker: TalkSpeaker? = null
        private val blocks = StringBuilder()
        private var asked = 0L
        private var finished = false

        fun noteBlock(index: Int, text: String) {
            blocks.append("%.3f\t%d\t%s\n".format((SystemClock.elapsedRealtime() - asked) / 1000.0, index, text))
        }

        fun began() {
            asked = SystemClock.elapsedRealtime()
        }

        fun elapsed(): Long = SystemClock.elapsedRealtime() - asked

        fun finish() {
            if (finished) return
            finished = true
            speaker?.finishRecording()?.onFailure { Log.i(TAG, "TALKTOME recording failed: ${it.message}") }
            launch.blockLog?.let { file -> runCatching { file.writeText(blocks.toString()) }.onFailure { Log.i(TAG, "TALKTOME block log failed: ${it.message}") } }
        }

        fun end() {
            finish()
            speaker?.close()
            speaker = null
        }
    }

    private val main = Handler(Looper.getMainLooper())
    private var sessions = 0
    private var current: Session? = null

    fun startIfAsked(activity: Activity) {
        val launch = launchOf(activity) ?: return
        Log.i(TAG, "TALKTOME lab: engine ${Phonon.problem ?: "present"}")
        current?.let {
            Log.i(TAG, "TALKTOME lab: a newer launch replaces session ${it.id}")
            it.end()
        }
        val session = Session(++sessions, launch)
        current = session
        Thread({
            val started = SystemClock.elapsedRealtime()
            val wasStaged = TalkVoiceFolder.staged(launch.store) != null
            val folder = runCatching { TalkVoiceFolder.installFrom(launch.models, launch.roots, launch.store) }
            main.post {
                folder.onFailure { if (current === session) Log.i(TAG, "TALKTOME failed: ${it.message}") }
                folder.onSuccess { lease ->
                    if (current !== session) {
                        lease.close()
                        return@post
                    }
                    Log.i(TAG, "TALKTOME voice ${if (wasStaged) "already staged" else "copied and checked"} after ${SystemClock.elapsedRealtime() - started} ms")
                    runCatching { load(session, lease) }.onFailure {
                        lease.close()
                        Log.i(TAG, "TALKTOME failed: ${it.message}")
                    }
                }
            }
        }, "talk-lab-${session.id}").start()
    }

    private fun launchOf(activity: Activity): Launch? {
        val arguments = LaunchExtras.arguments(LaunchExtras.of(activity.intent))
        val models = (arguments[MODELS] as? String)?.takeIf { it.isNotBlank() } ?: return null
        val roots = listOfNotNull(activity.filesDir, activity.getExternalFilesDir(null))
        val texts = ((arguments[SAY] as? String) ?: SAMPLE).split(BLOCK_SEPARATOR).filter { it.isNotBlank() }
        if (texts.isEmpty()) {
            Log.i(TAG, "TALKTOME failed: nothing to say")
            return null
        }
        val recordPath = (arguments[RECORD] as? String)?.takeIf { it.isNotBlank() }
        val recording = recordPath?.let { inside(File(it), roots) }
        val blockLog = recordPath?.let { inside(File("$it.txt"), roots) }
        if (recordPath != null && (recording == null || blockLog == null)) Log.i(TAG, "TALKTOME recording refused: it and its .txt must be inside the app's own storage")
        val switchAfter = number(arguments[SWITCH_AFTER])
        return Launch(
            models = File(models),
            roots = roots,
            store = File(activity.filesDir, STORE),
            texts = texts,
            recording = recording?.takeIf { blockLog != null },
            blockLog = blockLog?.takeIf { recording != null },
            voice = arguments[VOICE] as? String,
            warmUp = arguments[WARM_UP] != false && arguments[WARM_UP] != "false",
            speed = number(arguments[SPEED])?.toFloat(),
            stopAfter = number(arguments[STOP_AFTER]),
            switchTo = (arguments[SWITCH_VOICE] as? String)?.let { name -> name to (switchAfter ?: 0.0) },
        )
    }

    private fun load(session: Session, lease: TalkVoiceFolder.Lease) {
        val started = SystemClock.elapsedRealtime()
        val launch = session.launch
        TalkSpeaker.load(lease.folder, launch.voice, launch.warmUp) { result ->
            lease.close()
            result.onFailure { if (current === session) Log.i(TAG, "TALKTOME failed: ${it.message}") }
            result.onSuccess { loaded ->
                if (current !== session) {
                    loaded.close()
                    Log.i(TAG, "TALKTOME lab: session ${session.id} loaded after a newer launch, dropped")
                    return@onSuccess
                }
                Log.i(TAG, "TALKTOME loaded after ${SystemClock.elapsedRealtime() - started} ms (warm-up ${if (launch.warmUp) "on" else "off"}, voice ${loaded.voice}, voices ${loaded.voices.joinToString(",")})")
                session.speaker = loaded
                speak(session, loaded)
            }
        }
    }

    private fun speak(session: Session, loaded: TalkSpeaker) {
        val launch = session.launch
        session.began()
        launch.speed?.let { loaded.rate = it }
        loaded.onRecordingFailed = { Log.i(TAG, "TALKTOME recording failed: ${it.message}") }
        launch.recording?.let { file -> loaded.record(file).onFailure { Log.i(TAG, "TALKTOME recording failed: ${it.message}") } }
        loaded.onFirstAudio = { waited -> Log.i(TAG, "TALKTOME first audio after $waited ms (speaker, rate ${loaded.rate})") }
        loaded.onUtterance = { index, text ->
            Log.i(TAG, "TALKTOME utterance: $index")
            session.noteBlock(index, text)
        }
        loaded.onProgress = { fraction -> Log.i(TAG, "TALKTOME progress %.2f".format(fraction)) }
        loaded.onFailure = { message ->
            Log.i(TAG, "TALKTOME failed: $message")
            session.finish()
        }
        loaded.onStopped = { waited -> Log.i(TAG, "TALKTOME stopped, generation returned after $waited ms") }
        loaded.onFinished = {
            Log.i(TAG, "TALKTOME finished after ${session.elapsed()} ms")
            session.finish()
        }
        loaded.play(launch.texts)
        launch.switchTo?.let { (name, seconds) ->
            main.postDelayed({
                if (current !== session) return@postDelayed
                val askedSwitch = SystemClock.elapsedRealtime()
                Log.i(TAG, "TALKTOME voice change to $name asked at block ${loaded.currentBlock}")
                loaded.setVoice(name) { result ->
                    Log.i(TAG, "TALKTOME voice change to $name ${if (result.isSuccess) "applied" else "failed: ${result.exceptionOrNull()?.message}"} after ${SystemClock.elapsedRealtime() - askedSwitch} ms")
                }
            }, (seconds * 1000).toLong())
        }
        launch.stopAfter?.let { seconds ->
            main.postDelayed({
                if (current !== session || !loaded.isSpeaking) return@postDelayed
                Log.i(TAG, "TALKTOME stopping after $seconds s")
                loaded.stop()
                session.finish()
            }, (seconds * 1000).toLong())
        }
    }

    private fun number(value: Any?): Double? = (value as? Number)?.toDouble() ?: (value as? String)?.toDoubleOrNull()

    private fun inside(file: File, roots: List<File>): File? {
        val canonical = runCatching { file.canonicalFile }.getOrNull() ?: return null
        val allowed = roots.any { root -> runCatching { canonical.path.startsWith(root.canonicalPath + File.separator) }.getOrDefault(false) }
        return canonical.takeIf { allowed }
    }
}
