package com.ardia.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageMediaFloatTest {
    private class Bench(systemEntersByItself: Boolean = true) {
        var now = 0L
        var scheduled: Long? = null
        var supported = true
        var automatic = true
        var enters = true
        var presses = true
        val calls = ArrayList<String>()
        val outcomes = ArrayList<Pair<PageMediaFloat.Outcome, Boolean>>()
        val params = ArrayList<PageMediaFloatParams>()
        var answer: ((Boolean) -> Unit)? = null
        val float = PageMediaFloat(
            clock = { now },
            scheduleAt = { scheduled = it },
            supported = { supported },
            automatic = { automatic },
            systemEntersByItself = systemEntersByItself,
            io = object : PageMediaFloat.Io {
                override fun arm(pageId: String, answered: (Boolean) -> Unit): Boolean {
                    calls += "arm:$pageId"
                    answer = answered
                    return true
                }

                override fun press(pageId: String): Boolean {
                    calls += "press:$pageId"
                    return presses
                }

                override fun enter(params: PageMediaFloatParams): Boolean {
                    calls += "enter:${params.aspectWidth}:${params.aspectHeight}:${params.autoEnter}"
                    return enters
                }

                override fun params(params: PageMediaFloatParams) {
                    this@Bench.params += params
                }

                override fun exitFullscreen(pageId: String) {
                    calls += "exit:$pageId"
                }

                override fun pause(pageId: String) {
                    calls += "pause:$pageId"
                }

                override fun closeWindow() {
                    calls += "close"
                }

                override fun returnToTab(pageId: String) {
                    calls += "return:$pageId"
                }

                override fun outcome(outcome: PageMediaFloat.Outcome, isPrivate: Boolean) {
                    outcomes += outcome to isPrivate
                }

                override fun floatingChanged(pageIds: Set<String>) {
                    calls += "floating:${pageIds.joinToString()}"
                }
            },
        )

        fun video(pageId: String = "tab", playing: Boolean = true, aspect: Double = 16.0 / 9.0, isPrivate: Boolean = false) =
            float.media(pageId, PageMediaFloat.Video(playing, aspect, isPrivate))
    }

    @Test
    fun theButtonArmsThePagePressesTheKeyOnceArmedAndFloatsWhenItsVideoIsFullScreen() {
        val bench = Bench()
        bench.video()
        assertTrue(bench.float.request("tab"))
        assertEquals(listOf("arm:tab"), bench.calls)
        assertEquals(PageMediaFloat.ANSWER_WAIT_MS, bench.scheduled)
        bench.answer!!(true)
        assertEquals(listOf("arm:tab", "press:tab"), bench.calls)
        assertEquals(PageMediaFloat.FULLSCREEN_WAIT_MS, bench.scheduled)
        bench.now = 400
        bench.float.fullscreenShown("tab")
        assertEquals("enter:1778:1000:true", bench.calls.last())
        bench.float.modeChanged(inPictureInPicture = true, closed = false)
        assertEquals("tab", bench.float.floatingPage)
        assertEquals(listOf(PageMediaFloat.Outcome.Floated to false), bench.outcomes)
        assertEquals("floating:tab", bench.calls.last())
    }

    @Test
    fun aRefusedArmAnArmNeverAnsweredOrAFullScreenThatNeverComesDropsTheRequest() {
        val refused = Bench()
        refused.video()
        refused.float.request("tab")
        refused.answer!!(false)
        assertEquals(listOf("arm:tab"), refused.calls)
        val silent = Bench()
        silent.video()
        silent.float.request("tab")
        silent.now = PageMediaFloat.ANSWER_WAIT_MS
        silent.float.fire()
        silent.answer!!(true)
        assertEquals(listOf("arm:tab"), silent.calls)
        val stuck = Bench()
        stuck.video()
        stuck.float.request("tab")
        stuck.answer!!(true)
        stuck.now = PageMediaFloat.FULLSCREEN_WAIT_MS
        stuck.float.fire()
        assertNull(stuck.scheduled)
        stuck.float.fullscreenShown("tab")
        assertEquals(listOf("arm:tab", "press:tab"), stuck.calls)
        val keyless = Bench()
        keyless.presses = false
        keyless.video()
        keyless.float.request("tab")
        keyless.answer!!(true)
        keyless.float.fullscreenShown("tab")
        assertFalse(keyless.calls.any { it.startsWith("enter") })
    }

    @Test
    fun aVideoAlreadyFullScreenFloatsAtOnceAndAnotherPagesFullScreenFloatsNothing() {
        val bench = Bench()
        bench.video()
        bench.video("other")
        bench.float.fullscreenShown("other")
        bench.float.request("tab")
        assertEquals("arm:tab", bench.calls.last())
        bench.float.fullscreenShown("tab")
        assertFalse(bench.calls.any { it.startsWith("enter") })
        bench.float.request("tab")
        assertEquals("enter:1778:1000:true", bench.calls.last())
    }

    @Test
    fun withoutSystemSupportOrAVideoNothingFloats() {
        val bench = Bench()
        bench.supported = false
        bench.video()
        assertFalse(bench.float.canFloat("tab"))
        assertFalse(bench.float.request("tab"))
        bench.supported = true
        bench.float.media("tab", null)
        assertFalse(bench.float.canFloat("tab"))
        assertFalse(bench.float.request("song"))
        assertTrue(bench.calls.isEmpty())
    }

    @Test
    fun fromAndroid12AutomaticEntryIsOfferedOnlyForAPlayingFullScreenVideoWithTheSettingOn() {
        val bench = Bench(systemEntersByItself = true)
        bench.video()
        assertFalse(bench.params.last().autoEnter)
        bench.float.fullscreenShown("tab")
        assertTrue(bench.params.last().autoEnter)
        bench.video(playing = false)
        assertFalse(bench.params.last().autoEnter)
        bench.video(playing = true)
        assertTrue(bench.params.last().autoEnter)
        bench.automatic = false
        bench.video(aspect = 4.0 / 3.0)
        assertEquals(PageMediaFloatParams(1333, 1000, false), bench.params.last())
        bench.automatic = true
        bench.video()
        bench.float.modeChanged(inPictureInPicture = true, closed = false)
        assertEquals(listOf(PageMediaFloat.Outcome.Floated to false, PageMediaFloat.Outcome.Started to false), bench.outcomes)
        bench.float.leaving()
        assertEquals(2, bench.outcomes.size)
    }

    @Test
    fun belowAndroid12LeavingEntersByItselfAndARefusalIsCounted() {
        val bench = Bench(systemEntersByItself = false)
        bench.video(isPrivate = true)
        bench.float.leaving()
        assertTrue(bench.calls.isEmpty())
        bench.float.fullscreenShown("tab")
        bench.enters = false
        bench.float.leaving()
        assertEquals(listOf(PageMediaFloat.Outcome.Refused to true), bench.outcomes)
        bench.enters = true
        bench.float.leaving()
        bench.float.modeChanged(inPictureInPicture = true, closed = false)
        assertEquals(PageMediaFloat.Outcome.Started to true, bench.outcomes.last())
        assertTrue(bench.params.isEmpty())
    }

    @Test
    fun fromAndroid12LeavingWithAutomaticEntryOfferedButNotFloatingCountsARefusal() {
        val bench = Bench(systemEntersByItself = true)
        bench.video()
        bench.float.stoppedWithoutFloating()
        assertTrue(bench.outcomes.isEmpty())
        bench.float.fullscreenShown("tab")
        bench.float.stoppedWithoutFloating()
        assertEquals(listOf(PageMediaFloat.Outcome.Refused to false), bench.outcomes)
    }

    @Test
    fun closingTheWindowPausesTheVideoAndExpandingItReturnsToTheTabStillPlaying() {
        val closed = Bench()
        closed.video()
        closed.float.fullscreenShown("tab")
        closed.float.request("tab")
        closed.float.modeChanged(inPictureInPicture = true, closed = false)
        closed.float.modeChanged(inPictureInPicture = false, closed = true)
        assertEquals(listOf("floating:tab", "pause:tab", "exit:tab"), closed.calls.takeLast(3))
        assertNull(closed.float.floatingPage)
        assertEquals(listOf(PageMediaFloat.Outcome.Floated to false), closed.outcomes)
        val returned = Bench()
        returned.video()
        returned.float.fullscreenShown("tab")
        returned.float.request("tab")
        returned.float.modeChanged(inPictureInPicture = true, closed = false)
        returned.float.modeChanged(inPictureInPicture = false, closed = false)
        assertEquals(listOf("floating:tab", "exit:tab", "return:tab"), returned.calls.takeLast(3))
        assertEquals(PageMediaFloat.Outcome.Returned to false, returned.outcomes.last())
    }

    @Test
    fun theFloatingVideoLeavingFullScreenOrItsTabClosingClosesTheWindow() {
        val bench = Bench()
        bench.video()
        bench.video("second")
        bench.float.fullscreenShown("tab")
        bench.float.request("tab")
        bench.float.modeChanged(inPictureInPicture = true, closed = false)
        bench.float.fullscreenEnded("second")
        assertFalse("close" in bench.calls)
        bench.float.fullscreenEnded("tab")
        assertEquals("close", bench.calls.last())
        val closing = Bench()
        closing.video()
        closing.float.fullscreenShown("tab")
        closing.float.request("tab")
        closing.float.modeChanged(inPictureInPicture = true, closed = false)
        closing.float.forget("tab")
        assertEquals("close", closing.calls.last())
        assertTrue(closing.float.leave("tab"))
        assertFalse(Bench().float.leave("tab"))
    }

    @Test
    fun theAspectRatioStaysInsideAndroidsLimitsAndFallsBackToSixteenByNine() {
        assertEquals(419 to 1000, PageMediaFloat.aspect(0.1))
        assertEquals(2390 to 1000, PageMediaFloat.aspect(9.0))
        assertEquals(16 to 9, PageMediaFloat.aspect(Double.NaN))
        assertEquals(16 to 9, PageMediaFloat.aspect(0.0))
        assertEquals(16 to 9, PageMediaFloat.aspect(Double.POSITIVE_INFINITY))
        assertEquals(1778 to 1000, PageMediaFloat.aspect(16.0 / 9.0))
        assertTrue(419.0 / 1000 >= 1 / 2.39 && 2390.0 / 1000 <= 2.39)
    }
}
