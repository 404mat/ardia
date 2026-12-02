package com.ardia.phone

import android.app.Activity
import android.app.AppOpsManager
import android.app.PictureInPictureParams
import android.content.pm.PackageManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.Process
import android.os.SystemClock
import android.util.Log
import android.util.Rational
import com.ardia.browser.DevelopmentWebViewEngine
import com.ardia.browser.PageMediaFloat
import com.ardia.browser.PageMediaFloatParams
import com.ardia.browser.PageMediaPublisher

object PictureInPicture {
    private const val TAG = "ArdiaFloat"
    private val main = Handler(Looper.getMainLooper())
    private val due: Runnable = Runnable { rule.fire() }
    private var engine: () -> DevelopmentWebViewEngine? = { null }
    private var activity: () -> Activity? = { null }
    private var sink: (Map<String, Any?>) -> Unit = { }
    private var fullscreen: FullscreenHost? = null
    private val payloads = HashMap<String, Map<String, Any?>>()

    private val io = object : PageMediaFloat.Io {
        override fun arm(pageId: String, answered: (Boolean) -> Unit): Boolean =
            engine()?.armFullscreen(pageId) { armed -> main.post { answered(armed) } } == true

        override fun press(pageId: String): Boolean = engine()?.pressFullscreenKey(pageId) == true

        override fun enter(params: PageMediaFloatParams): Boolean {
            val shown = activity() ?: return false
            return runCatching { shown.enterPictureInPictureMode(build(params)) }
                .onFailure { Log.w(TAG, "entering Picture in Picture refused: ${it.javaClass.simpleName}") }
                .getOrDefault(false)
        }

        override fun params(params: PageMediaFloatParams) {
            val shown = activity() ?: return
            runCatching { shown.setPictureInPictureParams(build(params)) }
                .onFailure { Log.w(TAG, "Picture in Picture params refused: ${it.javaClass.simpleName}") }
        }

        override fun exitFullscreen(pageId: String) {
            engine()?.mediaCommand(pageId, "leavePictureInPicture", null)
        }

        override fun pause(pageId: String) {
            engine()?.mediaCommand(pageId, "pause", null)
        }

        override fun closeWindow() {
            val shown = activity() ?: return
            if (shown.isInPictureInPictureMode) shown.moveTaskToBack(false)
        }

        override fun returnToTab(pageId: String) {
            sink(mapOf("name" to "pages.mediaReturn", "pageId" to pageId))
        }

        override fun outcome(outcome: PageMediaFloat.Outcome, isPrivate: Boolean) {
            sink(mapOf("name" to PageMediaPublisher.WEB_VIDEO_EVENT, "outcome" to outcome.wire, "isPrivate" to isPrivate))
        }

        override fun floatingChanged(pageIds: Set<String>) {
            for (pageId in pageIds) payloads[pageId]?.let { sink(marked(it)) }
        }
    }

    private val rule: PageMediaFloat = PageMediaFloat(
        clock = SystemClock::uptimeMillis,
        scheduleAt = { at ->
            main.removeCallbacks(due)
            if (at != null) main.postAtTime(due, at)
        },
        supported = { supported() },
        automatic = { engine()?.mediaAutomaticPictureInPicture() ?: true },
        systemEntersByItself = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S,
        io = io,
    )

    internal fun bind(engine: () -> DevelopmentWebViewEngine?, activity: () -> Activity?, sink: (Map<String, Any?>) -> Unit, fullscreen: FullscreenHost) {
        this.engine = engine
        this.activity = activity
        this.sink = sink
        this.fullscreen = fullscreen
    }

    internal fun media(payload: Map<String, Any?>): Map<String, Any?> {
        if (payload["name"] != PageMediaPublisher.EVENT) return payload
        val pageId = payload["pageId"] as? String ?: return payload
        val state = payload["state"]
        val video = payload["hasVideo"] == true && (state == "playing" || state == "paused")
        val aspect = (payload["aspect"] as? Number)?.toDouble() ?: 0.0
        if (video) {
            payloads[pageId] = payload
            rule.media(pageId, PageMediaFloat.Video(state == "playing", aspect, payload["isPrivate"] != false))
        } else {
            payloads.remove(pageId)
            rule.media(pageId, null)
        }
        return marked(payload)
    }

    internal fun command(pageId: String, command: String): Boolean? = when (command) {
        "pictureInPicture" -> rule.request(pageId)
        "leavePictureInPicture" -> if (rule.leave(pageId)) true else null
        else -> null
    }

    internal fun fullscreenChanged(pageId: String, shown: Boolean) {
        if (shown) rule.fullscreenShown(pageId) else rule.fullscreenEnded(pageId)
    }

    internal fun forget(pageId: String) {
        payloads.remove(pageId)
        rule.forget(pageId)
    }

    fun userLeaving() = rule.leaving()

    fun stopped(inPictureInPicture: Boolean) {
        if (!inPictureInPicture) rule.stoppedWithoutFloating()
    }

    fun modeChanged(inPictureInPicture: Boolean, closed: Boolean) {
        val before = rule.floatingPage
        rule.modeChanged(inPictureInPicture, closed)
        val after = rule.floatingPage
        if (after != null && before == null) engine()?.floatStarted(after)
        if (after == null && before != null && !closed) engine()?.floatReturned()
    }

    private fun marked(payload: Map<String, Any?>): Map<String, Any?> {
        val pageId = payload["pageId"] as? String ?: return payload
        return payload + mapOf("canPictureInPicture" to rule.canFloat(pageId), "inPictureInPicture" to (rule.floatingPage == pageId))
    }

    private fun supported(): Boolean {
        val shown = activity() ?: return false
        if (!shown.packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)) return false
        val appOps = shown.getSystemService(AppOpsManager::class.java) ?: return false
        return runCatching { appOps.unsafeCheckOpNoThrow(AppOpsManager.OPSTR_PICTURE_IN_PICTURE, Process.myUid(), shown.packageName) == AppOpsManager.MODE_ALLOWED }.getOrDefault(false)
    }

    private fun build(params: PageMediaFloatParams): PictureInPictureParams {
        val builder = PictureInPictureParams.Builder().setAspectRatio(Rational(params.aspectWidth, params.aspectHeight))
        fullscreen?.contentRect(params.aspectWidth.toDouble() / params.aspectHeight)?.let(builder::setSourceRectHint)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) builder.setAutoEnterEnabled(params.autoEnter).setSeamlessResizeEnabled(false)
        return builder.build()
    }
}
