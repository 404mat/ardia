package com.ardia.browser

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageMediaControlTest {
    private class Bench {
        var now = 10L
        var frame = frame()
        val posted = ArrayList<JSONObject>()
        val answers = ArrayList<Boolean>()
        val control = PageMediaControl<String>({ now }, { now.toDouble() }, { _, data -> posted += JSONObject(data.removePrefix(PageMediaScript.PREFIX)); true })

        fun start(play: Boolean = false) = control.start(frame, play, answers::add)

        fun report(state: PageMediaState, request: Int = 0, playback: Int = frame.report.playback, token: String = frame.report.token, ended: Boolean = false) {
            frame = frame(state, request, playback, token, ended)
            control.heard(frame.reply, PageMediaMessage.Report(frame.report), frame)
        }

        fun answer(request: Int, accepted: Boolean = true, reply: String = frame.reply, playback: Int = frame.report.playback) {
            control.heard(reply, PageMediaMessage.ControlAnswer(frame.report.token, request, playback, accepted), frame)
        }

        fun pause() {
            assertTrue(start())
            report(PageMediaState.Paused, 1)
            answer(1)
            assertTrue(control.until(frame) != null)
        }
    }

    @Test
    fun onlyTheIssuedPauseAndItsObservedTransitionCreateAnOffer() {
        val bench = Bench()
        bench.report(PageMediaState.Paused, 1)
        bench.answer(1)
        assertNull(bench.control.until(bench.frame))
        bench.report(PageMediaState.Playing)
        assertTrue(bench.start())
        bench.answer(1)
        assertNull(bench.control.until(bench.frame))
        assertEquals(listOf(false), bench.answers)
        val actual = Bench()
        actual.pause()
        assertEquals(listOf(true), actual.answers)
        assertEquals(10L + PageMediaControl.PAUSE_MILLIS, actual.control.until(actual.frame))
    }

    @Test
    fun aPauseUndoneBeforeItsAnswerCannotOfferPlay() {
        val bench = Bench()
        bench.start()
        bench.report(PageMediaState.Paused, 1)
        bench.report(PageMediaState.Playing)
        bench.answer(1)
        assertEquals(listOf(false), bench.answers)
        assertNull(bench.control.until(bench.frame))
    }

    @Test
    fun wrongFrameOrPlaybackAndLateAnswersCannotCompleteACommand() {
        val bench = Bench()
        bench.start()
        bench.report(PageMediaState.Paused, 1)
        bench.answer(1, reply = "other")
        bench.answer(1, playback = 2)
        assertTrue(bench.answers.isEmpty())
        bench.now += PageMediaControl.COMMAND_MILLIS
        bench.control.expire()
        bench.answer(1)
        assertEquals(listOf(false), bench.answers)
        assertEquals("cancelSystem", bench.posted.last().getString("name"))
    }

    @Test
    fun everyInvalidationWithdrawsTheOfferAndLaterMetadataCannotRestoreIt() {
        for (change in listOf<(Bench) -> Unit>(
            { it.report(PageMediaState.Paused) },
            { it.report(PageMediaState.Paused, 1, playback = 2) },
            { it.report(PageMediaState.Paused, 1, token = "anotherframe") },
            { it.report(PageMediaState.Paused, 1, ended = true) },
            { it.control.forget("reply") },
            { it.control.clear() },
        )) {
            val bench = Bench()
            bench.pause()
            change(bench)
            bench.report(PageMediaState.Paused, 1)
            assertNull(bench.control.until(bench.frame))
            assertFalse(bench.start(play = true))
        }
    }

    @Test
    fun aDuplicatePauseCannotReuseOrExtendTheOffer() {
        val bench = Bench()
        bench.pause()
        assertFalse(bench.start())
        assertNull(bench.control.until(bench.frame))
    }

    @Test
    fun anAcknowledgedPlayWaitsForPlayingAndARefusalCannotBeRetried() {
        val bench = Bench()
        bench.pause()
        assertTrue(bench.start(play = true))
        assertNull(bench.control.until(bench.frame))
        assertTrue(bench.control.playingPending)
        assertEquals("systemPlay", bench.posted.last().getString("name"))
        bench.answer(2, accepted = false)
        assertFalse(bench.control.playingPending)
        assertFalse(bench.start(play = true))
        val played = Bench()
        played.pause()
        played.start(play = true)
        played.report(PageMediaState.Playing)
        played.answer(2)
        assertEquals(listOf(true, true), played.answers)
        assertFalse(played.control.playingPending)
    }

    @Test
    fun deadlineCancelsOnlyItsOwnOperationAndDocumentTeardownReleasesTheWait() {
        val bench = Bench()
        bench.pause()
        bench.start(play = true)
        bench.now += PageMediaControl.COMMAND_MILLIS
        bench.control.expire()
        assertEquals(listOf(true, false), bench.answers)
        assertEquals(2, bench.posted.last().getInt("request"))
        bench.answer(2)
        assertEquals(listOf(true, false), bench.answers)
        val navigated = Bench()
        navigated.start()
        navigated.control.clear()
        assertEquals(listOf(false), navigated.answers)
    }

    @Test
    fun sleepCountsAgainstTheFixedPauseAndCommandDeadlines() {
        var awake = 10L
        var elapsed = 100L
        val frames = PageMediaFrames<String>()
        frames.heard(PageMediaMessage.Report(PageMediaReport("frame123", PageMediaState.Playing, playback = 1)), "reply", awake, 0.0)
        val results = ArrayList<Boolean>()
        val control = PageMediaControl<String>({ awake }, { 10.0 }, { _, _ -> true }, { elapsed })
        control.start(frames.best(), false, results::add)
        elapsed += PageMediaControl.COMMAND_MILLIS
        control.expire()
        assertEquals(listOf(false), results)
        awake += 1
        assertNull(control.dueAt)
    }

    @Test
    fun theTenMinuteDeadlineDoesNotMoveWhenMetadataReportsArrive() {
        val bench = Bench()
        bench.pause()
        bench.now += PageMediaControl.PAUSE_MILLIS - 1
        bench.report(PageMediaState.Paused, 1)
        assertEquals(10L + PageMediaControl.PAUSE_MILLIS, bench.control.until(bench.frame))
        bench.now++
        bench.control.expire()
        bench.report(PageMediaState.Paused, 1)
        assertNull(bench.control.until(bench.frame))
    }

    companion object {
        private fun frame(state: PageMediaState = PageMediaState.Playing, request: Int = 0, playback: Int = 1, token: String = "frame123", ended: Boolean = false) =
            PageMediaFrames.Frame(PageMediaReport(token, state, playback = playback, systemPause = request, ended = ended), "reply", 0, 0.0, 0, 0.0, if (state == PageMediaState.Paused) 0 else null)
    }
}
