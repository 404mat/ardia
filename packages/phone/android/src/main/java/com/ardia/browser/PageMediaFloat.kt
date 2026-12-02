package com.ardia.browser

import kotlin.math.roundToInt

data class PageMediaFloatParams(val aspectWidth: Int, val aspectHeight: Int, val autoEnter: Boolean)

class PageMediaFloat(
    private val clock: () -> Long,
    private val scheduleAt: (Long?) -> Unit,
    private val supported: () -> Boolean,
    private val automatic: () -> Boolean,
    private val systemEntersByItself: Boolean,
    private val io: Io,
) {
    interface Io {
        fun arm(pageId: String, answered: (Boolean) -> Unit): Boolean

        fun press(pageId: String): Boolean

        fun enter(params: PageMediaFloatParams): Boolean

        fun params(params: PageMediaFloatParams)

        fun exitFullscreen(pageId: String)

        fun pause(pageId: String)

        fun closeWindow()

        fun returnToTab(pageId: String)

        fun outcome(outcome: Outcome, isPrivate: Boolean)

        fun floatingChanged(pageIds: Set<String>)
    }

    enum class Outcome(val wire: String) {
        Floated("floated"),
        Started("pictureInPictureStarted"),
        Refused("pictureInPictureRefused"),
        Returned("returnedToTab"),
    }

    data class Video(val playing: Boolean, val aspect: Double, val isPrivate: Boolean)

    private class Ask(val pageId: String, val token: Int, val pressed: Boolean, val until: Long)

    private val videos = HashMap<String, Video>()
    private var fullscreenPage: String? = null
    private var ask: Ask? = null
    private var asks = 0
    private var manualEntry: String? = null
    private var floating: String? = null
    private var lastParams: PageMediaFloatParams? = null

    val floatingPage: String? get() = floating

    fun canFloat(pageId: String): Boolean = videos.containsKey(pageId) && supported()

    fun media(pageId: String, video: Video?) {
        if (video == null) videos.remove(pageId) else videos[pageId] = video
        settleParams()
    }

    fun forget(pageId: String) {
        videos.remove(pageId)
        if (ask?.pageId == pageId) ask = null
        if (fullscreenPage == pageId) fullscreenPage = null
        if (floating == pageId) io.closeWindow()
        settleParams()
        schedule()
    }

    fun request(pageId: String): Boolean {
        if (!supported() || !videos.containsKey(pageId)) return false
        if (floating == pageId) return true
        if (fullscreenPage == pageId) return enter(pageId, manual = true)
        val token = if (asks >= Int.MAX_VALUE - 1) 1 else asks + 1
        asks = token
        ask = Ask(pageId, token, pressed = false, until = clock() + ANSWER_WAIT_MS)
        if (!io.arm(pageId) { armed -> answered(token, armed) }) {
            ask = null
            schedule()
            return false
        }
        schedule()
        return true
    }

    fun leave(pageId: String): Boolean {
        if (floating != pageId) return false
        io.exitFullscreen(pageId)
        return true
    }

    private fun answered(token: Int, armed: Boolean) {
        val current = ask ?: return
        if (current.token != token || current.pressed) return
        if (!armed || !io.press(current.pageId)) {
            ask = null
            schedule()
            return
        }
        ask = Ask(current.pageId, token, pressed = true, until = clock() + FULLSCREEN_WAIT_MS)
        schedule()
    }

    fun fullscreenShown(pageId: String) {
        fullscreenPage = pageId
        val current = ask
        if (current != null && current.pageId == pageId && current.pressed) {
            ask = null
            enter(pageId, manual = true)
        }
        settleParams()
        schedule()
    }

    fun fullscreenEnded(pageId: String) {
        if (fullscreenPage != pageId) return
        fullscreenPage = null
        if (floating == pageId) io.closeWindow()
        settleParams()
    }

    fun leaving() {
        if (systemEntersByItself) return
        val pageId = autoCandidate() ?: return
        if (!enter(pageId, manual = false)) io.outcome(Outcome.Refused, privacyOf(pageId))
    }

    fun stoppedWithoutFloating() {
        if (!systemEntersByItself || floating != null) return
        if (lastParams?.autoEnter != true) return
        val pageId = autoCandidate() ?: return
        io.outcome(Outcome.Refused, privacyOf(pageId))
    }

    fun modeChanged(inPictureInPicture: Boolean, closed: Boolean) {
        if (inPictureInPicture) {
            val pageId = fullscreenPage ?: return
            val manual = manualEntry == pageId
            manualEntry = null
            floating = pageId
            io.outcome(Outcome.Floated, privacyOf(pageId))
            if (!manual) io.outcome(Outcome.Started, privacyOf(pageId))
            io.floatingChanged(setOf(pageId))
            settleParams()
            return
        }
        manualEntry = null
        val pageId = floating ?: return
        floating = null
        io.floatingChanged(setOf(pageId))
        if (closed) {
            io.pause(pageId)
            io.exitFullscreen(pageId)
        } else {
            io.exitFullscreen(pageId)
            io.returnToTab(pageId)
            io.outcome(Outcome.Returned, privacyOf(pageId))
        }
        settleParams()
    }

    fun fire() {
        val current = ask ?: return schedule()
        if (clock() >= current.until) ask = null
        schedule()
    }

    private fun enter(pageId: String, manual: Boolean): Boolean {
        manualEntry = if (manual) pageId else null
        val entered = io.enter(params(pageId, autoEnter = autoCandidate() != null))
        if (!entered) manualEntry = null
        return entered
    }

    private fun autoCandidate(): String? {
        if (!automatic() || !supported() || floating != null) return null
        val pageId = fullscreenPage ?: return null
        return pageId.takeIf { videos[it]?.playing == true }
    }

    private fun settleParams() {
        if (!systemEntersByItself || !supported()) return
        val pageId = fullscreenPage ?: videos.entries.firstOrNull { it.value.playing }?.key
        val next = params(pageId, autoEnter = autoCandidate() != null)
        if (next == lastParams) return
        lastParams = next
        io.params(next)
    }

    private fun params(pageId: String?, autoEnter: Boolean): PageMediaFloatParams {
        val (width, height) = aspect(pageId?.let { videos[it]?.aspect } ?: 0.0)
        return PageMediaFloatParams(width, height, autoEnter)
    }

    private fun privacyOf(pageId: String): Boolean = videos[pageId]?.isPrivate ?: true

    private fun schedule() {
        scheduleAt(ask?.until)
    }

    companion object {
        const val ANSWER_WAIT_MS = 500L
        const val FULLSCREEN_WAIT_MS = 1_500L
        const val NARROWEST = 419
        const val WIDEST = 2_390
        const val ASPECT_BASE = 1_000

        fun aspect(ratio: Double): Pair<Int, Int> {
            if (!ratio.isFinite() || ratio <= 0.0) return 16 to 9
            val width = (ratio * ASPECT_BASE).coerceIn(NARROWEST.toDouble(), WIDEST.toDouble()).roundToInt()
            return width to ASPECT_BASE
        }
    }
}
