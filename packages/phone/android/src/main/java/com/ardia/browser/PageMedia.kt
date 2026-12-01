package com.ardia.browser

import android.os.Handler
import android.os.SystemClock
import androidx.webkit.JavaScriptReplyProxy

internal class PageMedia(
    private val pageId: String,
    private val isPrivate: Boolean,
    private val handler: Handler,
    private val deliverTo: (pageId: String, heard: PageMediaIntake.Heard<*>, payload: Map<String, Any?>?) -> Unit,
) {
    private val intake = PageMediaIntake<JavaScriptReplyProxy>()
    private val drain = Runnable { drainIntake() }
    private val settle = Runnable { deliver(intake.settleWindow(SystemClock.uptimeMillis(), System.currentTimeMillis().toDouble())) }

    fun heard(data: String?, reply: JavaScriptReplyProxy): Boolean {
        if (data == null || !data.startsWith(PageMediaScript.PREFIX)) return false
        if (data.length > PageMediaMessage.LONGEST_MESSAGE + PageMediaScript.PREFIX.length) return true
        val now = SystemClock.uptimeMillis()
        deliver(intake.offer(reply, data, now, System.currentTimeMillis().toDouble()))
        return true
    }

    private fun drainIntake() {
        deliver(intake.drain(SystemClock.uptimeMillis(), System.currentTimeMillis().toDouble()))
    }

    fun catchUp() {
        deliver(intake.catchUp(SystemClock.uptimeMillis(), System.currentTimeMillis().toDouble()))
    }

    private fun deliver(result: PageMediaIntake.Heard<JavaScriptReplyProxy>?) {
        handler.removeCallbacks(drain)
        intake.drainAt?.let { handler.postAtTime(drain, it) }
        handler.removeCallbacks(settle)
        intake.settleAt?.let { handler.postAtTime(settle, it) }
        result ?: return
        if (!result.publish && !result.renewed) return
        deliverTo(pageId, result, if (result.publish) payload(pageId, isPrivate, result.frame) else null)
    }

    fun transferring() {
        intake.frames.transferring(SystemClock.uptimeMillis() + TRANSFER_MS)
    }

    fun command(name: String, seconds: Double?): Boolean {
        val order = intake.frames.order(name, seconds) ?: return false
        intake.answerExpected(SystemClock.uptimeMillis() + ANSWER_WINDOW_MS)
        return runCatching { order.reply.postMessage(order.message) }.isSuccess
    }

    fun refresh(): Boolean {
        val order = intake.frames.refreshOrder() ?: return false
        return runCatching { order.reply.postMessage(order.message) }.isSuccess
    }

    fun ended() {
        handler.removeCallbacks(drain)
        handler.removeCallbacks(settle)
        deliver(intake.end())
    }

    companion object {
        const val EVENT = "pages.media"
        const val ANSWER_WINDOW_MS = 3_000L
        const val TRANSFER_MS = 600L

        fun payload(pageId: String, isPrivate: Boolean, frame: PageMediaFrames.Frame<*>?): Map<String, Any?> {
            val report = frame?.report ?: return mapOf("name" to EVENT, "pageId" to pageId, "state" to PageMediaState.None.wire, "isPrivate" to isPrivate)
            return mapOf(
                "name" to EVENT,
                "pageId" to pageId,
                "state" to report.state.wire,
                "isPrivate" to isPrivate,
                "hasVideo" to report.hasVideo,
                "title" to report.title,
                "artist" to report.artist,
                "artworkUrl" to report.artworkUrl,
                "duration" to report.duration,
                "position" to report.position,
                "rate" to report.rate,
                "at" to frame.updatedWallMs,
                "startedAt" to frame.startedWallMs,
                "canPrevious" to report.canPrevious,
                "canNext" to report.canNext,
                "canPictureInPicture" to false,
                "inPictureInPicture" to false,
            )
        }
    }
}
