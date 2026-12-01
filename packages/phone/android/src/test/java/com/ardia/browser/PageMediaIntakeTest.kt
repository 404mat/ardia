package com.ardia.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageMediaIntakeTest {
    private fun report(state: String, plays: Int, position: Int = 5, token: String = "aaaaaaaa") =
        PageMediaScript.PREFIX + """{"type":"media","token":"$token","state":"$state","plays":$plays,"duration":900,"position":$position,"hasVideo":true}"""

    private fun hello(token: String) = PageMediaScript.PREFIX + """{"type":"hello","token":"$token"}"""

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
        assertNotNull(intake.catchUp(610, 610.0))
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
        assertEquals(30L, intake.frames.best()!!.startedAt)
        assertEquals(30.0, intake.frames.best()!!.startedWallMs, 0.0)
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
        }, { })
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
        val settler = PageMediaSettler(keeper, roster, { now }, { scheduled = it }, { }, { }, { })
        settler.settle()
        now = scheduled!!
        assertEquals(PageMediaKeeper.PAUSED_FOR_MS, now)
        settler.settle()
        assertFalse(pages[0].isLive)
        assertEquals(listOf("t1", "t2"), roster.liveIds)
    }

    @Test
    fun aPlayingReportThatArrivedInsideTheWindowIsTakenBeforeTheWindowEnds() {
        val intake = PageMediaIntake<String>()
        intake.offer("top", report("playing", 1), 10, 10.0)
        intake.frames.transferring(610)
        intake.offer("top", report("paused", 1), 550, 550.0)
        assertNull(intake.offer("top", report("playing", 2), 600, 600.0))
        assertEquals(650L, intake.drainAt)
        intake.catchUp(610, 610.0)
        assertEquals(PageMediaState.Playing, intake.frames.best()!!.report.state)
        assertEquals(10L, intake.frames.best()!!.startedAt)
        intake.drain(650, 650.0)
        assertEquals(PageMediaState.Playing, intake.frames.best()!!.report.state)
        assertEquals(10L, intake.frames.best()!!.startedAt)
        assertEquals(10.0, intake.frames.best()!!.startedWallMs, 0.0)
    }

    @Test
    fun aFrameThatStartsLastInABatchIsChosenAlthoughItReportedEarlier() {
        val intake = PageMediaIntake<String>()
        intake.offer("quiet", hello("qqqqqqqq"), 0, 0.0)
        intake.offer("a", report("paused", 0, token = "aaaaaaa1"), 10, 10.0)
        intake.offer("b", report("playing", 1, token = "bbbbbbb1"), 20, 20.0)
        intake.offer("a", report("playing", 1, token = "aaaaaaa1"), 30, 30.0)
        intake.drain(100, 100.0)
        assertEquals("a", intake.frames.best()?.reply)
        assertEquals(30L, intake.frames.best()!!.startedAt)
        assertEquals("a", intake.frames.order("pause", null)!!.reply)
    }

    @Test
    fun aReportThatArrivesAfterTheWindowStartsANewSession() {
        val intake = PageMediaIntake<String>()
        intake.offer("top", report("playing", 1), 10, 10.0)
        intake.frames.transferring(610)
        intake.offer("top", report("paused", 1), 550, 550.0)
        intake.offer("top", report("paused", 1), 600, 600.0)
        intake.catchUp(610, 610.0)
        assertEquals(PageMediaState.Paused, intake.frames.best()!!.report.state)
        assertNull(intake.offer("top", report("playing", 2), 640, 640.0))
        assertEquals(710L, intake.drainAt)
        intake.drain(710, 710.0)
        assertEquals(PageMediaState.Playing, intake.frames.best()!!.report.state)
        assertEquals(640L, intake.frames.best()!!.startedAt)
        assertEquals(640.0, intake.frames.best()!!.startedWallMs, 0.0)
    }

    @Test
    fun aReportThatArrivesAfterTheWindowStartsANewSessionWhenTheSettleRunsLate() {
        val intake = PageMediaIntake<String>()
        intake.offer("top", report("playing", 1), 10, 10.0)
        intake.frames.transferring(610)
        intake.offer("top", report("paused", 1), 550, 550.0)
        intake.offer("top", report("paused", 1), 600, 600.0)
        intake.offer("top", report("playing", 2), 640, 640.0)
        intake.drain(650, 650.0)
        assertEquals(PageMediaState.Playing, intake.frames.best()!!.report.state)
        assertEquals(640L, intake.frames.best()!!.startedAt)
    }

    @Test
    fun aRenewalThatArrivedBeforeAClaimLapsesIsTakenBeforeTheLapseIsJudged() {
        var now = 0L
        val keeper = PageMediaKeeper()
        val intake = PageMediaIntake<String>()
        val roster = LivePageRoster<Page>(6) { keeper.kept(now) }
        roster.register(Page("music"), "music")
        roster.activate("music")
        val caughtUp = ArrayList<Set<String>>()
        val settler = PageMediaSettler(keeper, roster, { now }, { }, { }, { }, { ids ->
            caughtUp += ids
            if ("music" in ids) intake.catchUp(now, now.toDouble())?.let { keeper.take("music", it, now) }
        })
        keeper.take("music", intake.offer("player", report("playing", 1), 0, 0.0)!!, 0)
        val lapse = PageMediaKeeper.CLAIM_LIFETIME_MS
        intake.offer("ad", hello("adadadad"), lapse - 50, (lapse - 50).toDouble())
        assertNull(intake.offer("player", report("playing", 1), lapse - 10, (lapse - 10).toDouble()))
        now = lapse
        settler.settle()
        assertEquals(setOf("music"), keeper.kept(now).firm)
        now = lapse + 5
        settler.settle()
        assertEquals(listOf(setOf("music")), caughtUp)
        assertTrue(keeper.parks("music", lapse + PageMediaKeeper.CLAIM_LIFETIME_MS - 11))
        assertFalse(keeper.parks("music", lapse + PageMediaKeeper.CLAIM_LIFETIME_MS - 10))
    }

    @Test
    fun aReplyThatArrivedInsideTheAnswerWindowIsPublishedWhenDrainedAfterIt() {
        val intake = PageMediaIntake<String>()
        assertTrue(intake.offer("top", report("playing", 1), 0, 0.0)!!.publish)
        intake.answerExpected(3_000)
        intake.offer("top", report("playing", 1), 2_950, 2_950.0)
        assertNull(intake.offer("top", report("playing", 1), 2_990, 2_990.0))
        assertTrue(intake.drain(3_050, 3_050.0)!!.publish)
        assertFalse(intake.offer("top", report("playing", 1), 3_200, 3_200.0)!!.publish)
    }

    @Test
    fun theReportedPositionIsStampedWithItsArrivalNotItsDelivery() {
        val intake = PageMediaIntake<String>()
        intake.offer("top", report("playing", 1, position = 5), 0, 1_000.0)
        intake.offer("top", report("playing", 1, position = 9), 40, 1_040.0)
        val heard = intake.drain(intake.drainAt!!, 1_100.0)!!
        assertTrue(heard.publish)
        val payload = PageMedia.payload("page", false, heard.frame)
        assertEquals(9.0, payload["position"])
        assertEquals(1_040.0, payload["at"])
    }

    private fun batchesPerSecond(times: List<Long>): Int = times.maxOfOrNull { start -> times.count { it in start until start + 1_000 } } ?: 0

    @Test
    fun twoPagesReportingOutOfStepEachStayWithinTenBatchesASecond() {
        var now = 0L
        val keeper = PageMediaKeeper()
        val roster = LivePageRoster<Page>(6) { keeper.kept(now) }
        val intakes = linkedMapOf("a" to PageMediaIntake<String>(), "b" to PageMediaIntake<String>())
        val batches = linkedMapOf("a" to ArrayList<Long>(), "b" to ArrayList<Long>())
        lateinit var settler: PageMediaSettler
        fun deliver(id: String, heard: PageMediaIntake.Heard<String>?) {
            heard ?: return
            batches.getValue(id) += now
            if (keeper.take(id, heard, now)) settler.settle()
        }
        settler = PageMediaSettler(keeper, roster, { now }, { }, { }, { }, { ids ->
            for (id in ids) deliver(id, intakes.getValue(id).catchUp(now, now.toDouble()))
        })
        while (now < 3_000) {
            for ((id, intake) in intakes) if (intake.drainAt?.let { now >= it } == true) deliver(id, intake.drain(now, now.toDouble()))
            if (now % 20 == 0L) deliver("a", intakes.getValue("a").offer("player", report("playing", 1, position = (now / 10).toInt()), now, now.toDouble()))
            if (now % 20 == 10L) deliver("b", intakes.getValue("b").offer("player", report("playing", 1, position = (now / 10).toInt()), now, now.toDouble()))
            now += 1
        }
        for ((id, times) in batches) assertTrue("$id: ${batchesPerSecond(times)} batches in a second", batchesPerSecond(times) <= 10)
    }

    @Test
    fun aPageThatEndsAMoveWindowEveryChanceStaysWithinTwelveBatchesInAnySecond() {
        var now = 0L
        val intake = PageMediaIntake<String>()
        val batches = ArrayList<Long>()
        var windowEnds = 0
        while (now < 5_000) {
            if (intake.settleAt?.let { now >= it } == true) intake.settleWindow(now, now.toDouble())?.let { batches += now; windowEnds += 1 }
            if (intake.drainAt?.let { now >= it } == true) intake.drain(now, now.toDouble())?.let { batches += now }
            if (now % PageMedia.TRANSFER_MS == 50L) intake.frames.transferring(now + PageMedia.TRANSFER_MS)
            val state = if (now % PageMedia.TRANSFER_MS in 300L..590L) "paused" else "playing"
            intake.offer("player", report(state, 1, position = (now / 10).toInt()), now, now.toDouble())?.let { batches += now }
            now += 10
        }
        assertTrue("$windowEnds window ends", windowEnds >= 7)
        assertTrue("${batchesPerSecond(batches)} batches in a second", batchesPerSecond(batches) <= PageMediaGate.TAKES_PER_SECOND + 2)
    }
}
