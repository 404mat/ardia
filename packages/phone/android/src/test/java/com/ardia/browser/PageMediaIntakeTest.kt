package com.ardia.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageMediaIntakeTest {
    private fun report(state: String, plays: Int, position: Int = 5) =
        PageMediaScript.PREFIX + """{"type":"media","token":"aaaaaaaa","state":"$state","plays":$plays,"duration":900,"position":$position,"hasVideo":true}"""

    private class Page(val id: String) : DiscardablePage {
        override var isLive = false
        override fun makeLive() {
            isLive = true
        }
        override fun discard() {
            isLive = false
        }
    }

    @Test
    fun aPauseAndResumeCoalescedWhileTheWebViewMovesKeepTheSession() {
        val intake = PageMediaIntake<String>()
        assertTrue(intake.offer("top", report("playing", 1), 10, 10.0)!!.publish)
        intake.frames.transferring(610)
        assertEquals(null, intake.offer("top", report("paused", 1), 20, 20.0))
        assertEquals(null, intake.offer("top", report("playing", 2), 30, 30.0))
        val drained = intake.drain(intake.drainAt!!, 110.0)
        assertNotNull(drained)
        assertEquals(PageMediaState.Playing, intake.frames.best()!!.report.state)
        assertEquals(10L, intake.frames.best()!!.startedAt)
        assertEquals(10.0, intake.frames.best()!!.startedWallMs, 0.0)
    }

    @Test
    fun manyTurnsQueuedDuringAMoveKeepTheSession() {
        val intake = PageMediaIntake<String>()
        intake.offer("top", report("playing", 1), 10, 10.0)
        intake.frames.transferring(610)
        listOf("paused" to 1, "playing" to 2, "paused" to 2, "playing" to 3, "paused" to 3).forEachIndexed { index, (state, plays) ->
            intake.offer("top", report(state, plays), 20L + index * 10, 20.0 + index * 10)
        }
        intake.drain(intake.drainAt!!, 110.0)
        assertEquals(10L, intake.frames.best()!!.startedAt)
        intake.offer("top", report("playing", 4), 300, 300.0)
        assertEquals(PageMediaState.Playing, intake.frames.best()!!.report.state)
        assertEquals(10L, intake.frames.best()!!.startedAt)
        assertEquals(10.0, intake.frames.best()!!.startedWallMs, 0.0)
    }

    @Test
    fun spacedKeysQueuedDuringAMoveKeepTheSession() {
        val intake = PageMediaIntake<String>()
        intake.offer("top", report("playing", 1), 10, 10.0)
        intake.frames.transferring(610)
        intake.offer("top", PageMediaScript.PREFIX + """{"type":"media","token":"aaaaaaaa","state": "paused","plays":1,"duration":900,"position":5,"hasVideo":true}""", 20, 20.0)
        intake.offer("top", PageMediaScript.PREFIX + """{"type":"media","token":"aaaaaaaa","state": "playing","plays":2,"duration":900,"position":5,"hasVideo":true}""", 30, 30.0)
        intake.drain(intake.drainAt!!, 110.0)
        assertEquals(PageMediaState.Playing, intake.frames.best()!!.report.state)
        assertEquals(10L, intake.frames.best()!!.startedAt)
    }

    @Test
    fun aPauseThatOutlastsTheMoveEndsTheSessionThroughTheGate() {
        val intake = PageMediaIntake<String>()
        intake.offer("top", report("playing", 1), 10, 10.0)
        intake.frames.transferring(610)
        intake.offer("top", report("paused", 1), 20, 20.0)
        intake.drain(intake.drainAt!!, 110.0)
        assertEquals(PageMediaState.Playing, intake.frames.best()!!.report.state)
        assertNotNull(intake.settle(610))
        assertEquals(PageMediaState.Paused, intake.frames.best()!!.report.state)
        intake.offer("top", report("playing", 2), 700, 700.0)
        assertEquals(700L, intake.frames.best()!!.startedAt)
    }

    @Test
    fun aPauseOutsideAMoveStillEndsTheSessionThroughTheGate() {
        val intake = PageMediaIntake<String>()
        intake.offer("top", report("playing", 1), 10, 10.0)
        intake.offer("top", report("paused", 1), 20, 20.0)
        intake.offer("top", report("playing", 2), 30, 30.0)
        intake.drain(intake.drainAt!!, 110.0)
        assertEquals(20L, intake.frames.best()!!.startedAt)
    }

    @Test
    fun idleFramesAnnouncingThemselvesNeverPushOutThePlayer() {
        val intake = PageMediaIntake<String>()
        intake.offer("player", report("playing", 1), 10, 10.0)
        for (index in 0 until 20) intake.offer("ad$index", PageMediaScript.PREFIX + """{"type":"hello","token":"ad${index.toString().padStart(6, '0')}"}""", 20L + index, 20.0 + index)
        intake.drain(intake.drainAt!!, 110.0)
        for (index in 20 until 40) intake.offer("ad$index", PageMediaScript.PREFIX + """{"type":"hello","token":"ad${index.toString().padStart(6, '0')}"}""", 120L + index, 120.0 + index)
        intake.drain(intake.drainAt!!, 210.0)
        assertEquals("player", intake.frames.best()?.reply)
    }

    @Test
    fun aFirstReportIsTakenEvenWhenIdleFramesFillTheGate() {
        val intake = PageMediaIntake<String>()
        intake.offer("first", PageMediaScript.PREFIX + """{"type":"hello","token":"ffffffff"}""", 0, 0.0)
        for (index in 0 until 20) intake.offer("ad$index", PageMediaScript.PREFIX + """{"type":"hello","token":"ad${index.toString().padStart(6, '0')}"}""", 10L + index, 10.0 + index)
        intake.offer("player", report("playing", 1), 50, 50.0)
        intake.drain(intake.drainAt!!, 100.0)
        assertEquals("player", intake.frames.best()?.reply)
    }

    @Test
    fun twoFramesStartingInOneBatchKeepTheirOrder() {
        val intake = PageMediaIntake<String>()
        intake.offer("quiet", PageMediaScript.PREFIX + """{"type":"hello","token":"qqqqqqqq"}""", 0, 0.0)
        intake.offer("a", PageMediaScript.PREFIX + """{"type":"media","token":"aaaaaaa1","state":"playing","plays":1,"duration":900,"position":1}""", 10, 10.0)
        intake.offer("b", PageMediaScript.PREFIX + """{"type":"media","token":"bbbbbbb1","state":"playing","plays":1,"duration":900,"position":1}""", 20, 20.0)
        intake.drain(intake.drainAt!!, 100.0)
        assertEquals("b", intake.frames.best()?.reply)
        assertEquals("pause", org.json.JSONObject(intake.frames.order("pause", null)!!.message.removePrefix(PageMediaScript.PREFIX)).getString("name"))
        assertEquals("b", intake.frames.order("pause", null)!!.reply)
    }

    @Test
    fun aRenewedClaimThatHadLapsedAsksForTheSettleThatParksIt() {
        val keeper = PageMediaKeeper()
        val intake = PageMediaIntake<String>()
        assertTrue(keeper.take("video", intake.offer("player", report("playing", 1), 0, 0.0)!!, 0))
        val lapsed = PageMediaKeeper.CLAIM_LIFETIME_MS + 1
        assertFalse(keeper.parks("video", lapsed))
        val renewal = intake.offer("player", report("playing", 1), lapsed, lapsed.toDouble())!!
        assertFalse(renewal.publish)
        assertTrue(keeper.take("video", renewal, lapsed))
        assertTrue(keeper.parks("video", lapsed))
    }

    @Test
    fun anUnchangedAnswerToARefreshRenewsTheClaimThroughTheSettler() {
        var now = 0L
        var scheduled: Long? = null
        val keeper = PageMediaKeeper()
        val intake = PageMediaIntake<String>()
        val roster = LivePageRoster<Page>(6) { keeper.kept(now) }
        roster.register(Page("music"), "music")
        roster.activate("music")
        val refreshed = ArrayList<String>()
        val settler = PageMediaSettler(keeper, roster, { now }, { scheduled = it }, { }, { id ->
            refreshed += id
            intake.offer("player", report("playing", 1), now, now.toDouble())?.let { keeper.take(id, it, now) }
        })
        keeper.take("music", intake.offer("player", report("playing", 1), now, now.toDouble())!!, now)
        settler.settle()
        repeat(4) {
            now = scheduled!!
            settler.settle()
        }
        assertEquals(listOf("music", "music", "music", "music"), refreshed)
        assertTrue(now >= PageMediaKeeper.CLAIM_LIFETIME_MS)
        assertEquals(setOf("music"), keeper.kept(now).firm)
    }

    @Test
    fun aPausedPageKeptPastTheLimitLeavesAtTheScheduledCheckWithoutATabChange() {
        var now = 0L
        var scheduled: Long? = null
        val keeper = PageMediaKeeper()
        val roster = LivePageRoster<Page>(2) { keeper.kept(now) }
        val pages = List(3) { Page("t$it").also { page -> roster.register(page, page.id) } }
        keeper.claim("t0", PageMediaKeeper.Claim(playing = false, hasVideo = true, startedAt = 0, pausedAt = 0), now)
        keeper.claim("t1", PageMediaKeeper.Claim(playing = false, hasVideo = true, startedAt = 0, pausedAt = 10), now)
        for (page in pages) roster.activate(page.id)
        assertEquals(3, roster.liveIds.size)
        val settler = PageMediaSettler(keeper, roster, { now }, { scheduled = it }, { }, { })
        settler.settle()
        now = scheduled!!
        assertEquals(PageMediaKeeper.PAUSED_FOR_MS, now)
        settler.settle()
        assertFalse(pages[0].isLive)
        assertEquals(listOf("t1", "t2"), roster.liveIds)
    }
}
