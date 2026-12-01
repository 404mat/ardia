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
    private const val TAG = "TALKTOME"
    const val STORE = "talk-to-me"
    private const val SAMPLE = "Hello from Ardia. This is Talk to Me, reading on this phone."

    private var speaker: TalkSpeaker? = null
    private var switchTo: Pair<String, Double>? = null

    fun startIfAsked(activity: Activity) {
        val arguments = LaunchExtras.arguments(LaunchExtras.of(activity.intent))
        val models = (arguments[MODELS] as? String)?.takeIf { it.isNotBlank() } ?: return
        val roots = listOfNotNull(activity.filesDir, activity.getExternalFilesDir(null))
        val texts = ((arguments[SAY] as? String) ?: SAMPLE).split(BLOCK_SEPARATOR).filter { it.isNotBlank() }
        if (texts.isEmpty()) {
            Log.i(TAG, "TALKTOME failed: nothing to say")
            return
        }
        val record = (arguments[RECORD] as? String)?.let { File(it) }
        val warmUp = arguments[WARM_UP] != false && arguments[WARM_UP] != "false"
        val speed = (arguments[SPEED] as? Number)?.toFloat() ?: (arguments[SPEED] as? String)?.toFloatOrNull()
        val stopAfter = (arguments[STOP_AFTER] as? Number)?.toDouble() ?: (arguments[STOP_AFTER] as? String)?.toDoubleOrNull()
        val voice = arguments[VOICE] as? String
        val switchAfter = (arguments[SWITCH_AFTER] as? Number)?.toDouble() ?: (arguments[SWITCH_AFTER] as? String)?.toDoubleOrNull()
        switchTo = (arguments[SWITCH_VOICE] as? String)?.let { name -> name to (switchAfter ?: 0.0) }
        Log.i(TAG, "TALKTOME lab: engine ${Phonon.problem ?: "present"}")
        val store = File(activity.filesDir, STORE)
        Thread({
            val started = SystemClock.elapsedRealtime()
            val wasStaged = TalkVoiceFolder.staged(store) != null
            val folder = runCatching { TalkVoiceFolder.installFrom(File(models), roots, store) }
            Handler(Looper.getMainLooper()).post {
                folder.onFailure { Log.i(TAG, "TALKTOME failed: ${it.message}") }
                folder.onSuccess { staged ->
                    Log.i(TAG, "TALKTOME voice ${if (wasStaged) "already staged" else "copied and checked"} after ${SystemClock.elapsedRealtime() - started} ms")
                    runCatching { load(staged, voice, warmUp, texts, record?.takeIf { inside(it, roots) }, speed, stopAfter) }
                        .onFailure { Log.i(TAG, "TALKTOME failed: ${it.message}") }
                }
            }
        }, "talk-lab").start()
    }

    private fun load(models: File, voice: String?, warmUp: Boolean, texts: List<String>, record: File?, speed: Float?, stopAfter: Double?) {
        val started = SystemClock.elapsedRealtime()
        TalkSpeaker.load(models, voice, warmUp) { result ->
            result.onFailure { Log.i(TAG, "TALKTOME failed: ${it.message}") }
            result.onSuccess { loaded ->
                Log.i(TAG, "TALKTOME loaded after ${SystemClock.elapsedRealtime() - started} ms (warm-up ${if (warmUp) "on" else "off"}, voice ${loaded.voice}, voices ${loaded.voices.joinToString(",")})")
                speaker?.close()
                speaker = loaded
                speak(loaded, texts, record, speed, stopAfter)
            }
        }
    }

    private fun speak(loaded: TalkSpeaker, texts: List<String>, record: File?, speed: Float?, stopAfter: Double?) {
        val log = StringBuilder()
        val asked = SystemClock.elapsedRealtime()
        speed?.let { loaded.rate = it }
        record?.let { file -> loaded.record(file).onFailure { Log.i(TAG, "TALKTOME recording failed: ${it.message}") } }
        loaded.onFirstAudio = { waited -> Log.i(TAG, "TALKTOME first audio after $waited ms (speaker, rate ${loaded.rate})") }
        loaded.onUtterance = { index, text ->
            Log.i(TAG, "TALKTOME utterance: $index")
            log.append("%.3f\t%d\t%s\n".format((SystemClock.elapsedRealtime() - asked) / 1000.0, index, text))
        }
        loaded.onProgress = { fraction -> Log.i(TAG, "TALKTOME progress %.2f".format(fraction)) }
        loaded.onFailure = { message ->
            Log.i(TAG, "TALKTOME failed: $message")
            finish(loaded, record, log)
        }
        loaded.onStopped = { waited -> Log.i(TAG, "TALKTOME stopped, generation returned after $waited ms") }
        loaded.onFinished = {
            Log.i(TAG, "TALKTOME finished after ${SystemClock.elapsedRealtime() - asked} ms")
            finish(loaded, record, log)
        }
        loaded.play(texts)
        switchTo?.let { (name, seconds) ->
            Handler(Looper.getMainLooper()).postDelayed({
                val askedSwitch = SystemClock.elapsedRealtime()
                Log.i(TAG, "TALKTOME voice change to $name asked at block ${loaded.currentBlock}")
                loaded.setVoice(name) { result ->
                    Log.i(TAG, "TALKTOME voice change to $name ${if (result.isSuccess) "applied" else "failed: ${result.exceptionOrNull()?.message}"} after ${SystemClock.elapsedRealtime() - askedSwitch} ms")
                }
            }, (seconds * 1000).toLong())
        }
        stopAfter?.let { seconds ->
            Handler(Looper.getMainLooper()).postDelayed({
                if (loaded.isSpeaking) {
                    Log.i(TAG, "TALKTOME stopping after $seconds s")
                    loaded.stop()
                    finish(loaded, record, log)
                }
            }, (seconds * 1000).toLong())
        }
    }

    private fun finish(loaded: TalkSpeaker, record: File?, log: StringBuilder) {
        loaded.finishRecording().onFailure { Log.i(TAG, "TALKTOME recording failed: ${it.message}") }
        record?.let { runCatching { File(it.path + ".txt").writeText(log.toString()) } }
    }

    private fun inside(file: File, roots: List<File>): Boolean {
        val canonical = runCatching { file.canonicalFile }.getOrNull() ?: return false
        return roots.any { root -> runCatching { canonical.path.startsWith(root.canonicalPath + File.separator) }.getOrDefault(false) }
    }
}
