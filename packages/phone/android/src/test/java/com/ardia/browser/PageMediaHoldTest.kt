package com.ardia.browser

import android.view.View
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PageMediaHoldTest {
    private fun video(startedAt: Long) = PageMediaKeeper.Claim(playing = true, hasVideo = true, startedAt = startedAt, pausedAt = null)

    private fun pausedVideo(at: Long) = PageMediaKeeper.Claim(playing = false, hasVideo = true, startedAt = 0, pausedAt = at)

    @Test
    fun withoutAHoldEveryWindowChangeReachesTheWebViewAsBefore() {
        val passed = ArrayList<Int>()
        val window = PageMediaWindow { passed += it }
        window.changed(View.VISIBLE)
        window.changed(View.GONE)
        window.changed(View.VISIBLE)
        assertEquals(listOf(View.VISIBLE, View.GONE, View.VISIBLE), passed)
    }

    @Test
    fun aHeldWindowStaysVisibleWhileAwayAndTheRealStateArrivesWhenTheHoldEnds() {
        val passed = ArrayList<Int>()
        val window = PageMediaWindow { passed += it }
        window.changed(View.VISIBLE)
        window.hold(true)
        window.changed(View.GONE)
        window.changed(View.INVISIBLE)
        assertEquals(listOf(View.VISIBLE), passed)
        window.hold(false)
        assertEquals(listOf(View.VISIBLE, View.INVISIBLE), passed)
        window.hold(true)
        assertEquals(listOf(View.VISIBLE, View.INVISIBLE, View.VISIBLE), passed)
        window.changed(View.VISIBLE)
        window.hold(false)
        assertEquals(listOf(View.VISIBLE, View.INVISIBLE, View.VISIBLE), passed)
    }

    @Test
    fun onlyTheNewestPlayingVideoIsHeldAndNothingWithKeepPlayingOff() {
        val keeper = PageMediaKeeper()
        keeper.claim("older", video(startedAt = 10), now = 10)
        keeper.claim("newer", video(startedAt = 20), now = 20)
        keeper.claim("music", PageMediaKeeper.Claim(playing = true, hasVideo = false, startedAt = 30, pausedAt = null), now = 30)
        assertEquals("newer", keeper.visibleHold(40, keepsPlaying = true))
        assertNull(keeper.visibleHold(40, keepsPlaying = false))
    }

    @Test
    fun aPausedVideoStaysHeldTenMinutesAndTheCheckIsScheduledThen() {
        val keeper = PageMediaKeeper()
        keeper.claim("video", pausedVideo(at = 100), now = 100)
        assertEquals("video", keeper.visibleHold(100 + PageMediaKeeper.PAUSED_FOR_MS - 1, keepsPlaying = true))
        assertEquals(100 + PageMediaKeeper.PAUSED_FOR_MS, keeper.nextCheckAt(200))
        assertNull(keeper.visibleHold(100 + PageMediaKeeper.PAUSED_FOR_MS, keepsPlaying = true))
    }

    @Test
    fun aVideoThatEndedOrWentAwayIsReleasedOneSecondLater() {
        val keeper = PageMediaKeeper()
        keeper.claim("video", video(startedAt = 0), now = 0)
        keeper.claim("video", null, now = 500)
        assertEquals("video", keeper.visibleHold(500 + PageMediaKeeper.LINGER_MS - 1, keepsPlaying = true))
        assertEquals(500 + PageMediaKeeper.LINGER_MS, keeper.nextCheckAt(600))
        assertNull(keeper.visibleHold(500 + PageMediaKeeper.LINGER_MS, keepsPlaying = true))
        keeper.claim("video", video(startedAt = 2_000), now = 2_000)
        keeper.forget("video")
        assertNull(keeper.visibleHold(2_000, keepsPlaying = true))
    }

    @Test
    fun theHeldViewIsNotPausedOnLeavingAndIsPausedWhenItsHoldEndsWhileAway() {
        val held = mutableSetOf("video")
        val events = mutableListOf<String>()
        val lifecycle = WebViewLifecyclePause(
            live = { listOf("video", "text") },
            pauseView = { events += "pause:$it" },
            resumeView = { events += "resume:$it" },
            pauseTimers = { events += "pauseTimers" },
            resumeTimers = { events += "resumeTimers" },
            keepsRunning = { it in held },
        )
        lifecycle.leaveFront()
        assertEquals(listOf("pause:text", "pauseTimers"), events)
        events.clear()
        held.clear()
        lifecycle.keepsRunningChanged()
        assertEquals(listOf("pause:video"), events)
        events.clear()
        held += "video"
        lifecycle.keepsRunningChanged()
        assertEquals(listOf("resume:video"), events)
        events.clear()
        lifecycle.enterFront()
        assertEquals(listOf("resumeTimers", "resume:video", "resume:text"), events)
        events.clear()
        lifecycle.keepsRunningChanged()
        assertEquals(emptyList<String>(), events)
    }
}
