package com.ardia.talk

import java.io.File
import java.nio.file.Files

internal class TalkLabSessions(private val now: () -> Long, private val report: (String) -> Unit) {
    interface Speaker {
        fun record(file: File): Result<Unit>
        fun finishRecording(): Result<Unit>
        fun close()
    }

    class Outputs(val recording: File, val blockLog: File)

    inner class Session internal constructor(val id: Int, private val outputs: Outputs?) {
        private var speaker: Speaker? = null
        private var recording = false
        private var ended = false
        private var began = 0L
        private val blocks = StringBuilder()

        val isLive: Boolean get() = !ended && current === this

        fun attach(loaded: Speaker): Boolean {
            if (!isLive) {
                loaded.close()
                return false
            }
            speaker = loaded
            began = now()
            outputs?.let { out ->
                loaded.record(out.recording)
                    .onSuccess { recording = true }
                    .onFailure { report("recording failed: ${it.message}") }
            }
            return true
        }

        fun noteBlock(index: Int, text: String) {
            if (!ended) blocks.append("%.3f\t%d\t%s\n".format((now() - began) / 1000.0, index, text))
        }

        fun elapsed(): Long = now() - began

        fun end() {
            if (ended) return
            ended = true
            if (current === this) current = null
            val closing = speaker
            speaker = null
            val written = outputs
            if (recording && written != null) {
                closing?.finishRecording()?.onFailure { report("recording failed: ${it.message}") }
                runCatching { written.blockLog.writeText(blocks.toString()) }.onFailure { report("block log failed: ${it.message}") }
            }
            closing?.close()
        }
    }

    private var count = 0
    var current: Session? = null
        private set

    fun begin(outputs: Outputs?): Session {
        current?.let {
            report("lab: a newer launch replaces session ${it.id}")
            it.end()
        }
        return Session(++count, outputs).also { current = it }
    }

    companion object {
        fun outputs(path: String, roots: List<File>): Outputs? {
            val recording = inside(File(path), roots) ?: return null
            val blockLog = inside(File("$path.txt"), roots) ?: return null
            return Outputs(recording, blockLog).takeIf { !sameFile(recording, blockLog) }
        }

        private fun sameFile(one: File, other: File): Boolean =
            one == other || (one.exists() && other.exists() && runCatching { Files.isSameFile(one.toPath(), other.toPath()) }.getOrDefault(true))

        private fun inside(file: File, roots: List<File>): File? {
            if (runCatching { Files.isSymbolicLink(file.toPath()) }.getOrDefault(true)) return null
            val canonical = runCatching { file.canonicalFile }.getOrNull() ?: return null
            val allowed = roots.any { root -> runCatching { canonical.path.startsWith(root.canonicalPath + File.separator) }.getOrDefault(false) }
            return canonical.takeIf { allowed }
        }
    }
}
