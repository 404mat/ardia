package com.ardia.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageMediaBackgroundTest {
    private class Target(override val pageId: String, override val isPrivate: Boolean = false) : PageMediaAwayTarget {
        val calls = ArrayList<String>()
        override fun leave(departure: Int, keepsPlaying: Boolean): Boolean {
            calls += "leave:$departure:$keepsPlaying"
            return true
        }
        override fun returned() {
            calls += "returned"
        }
        override fun settingChanged(keepsPlaying: Boolean) {
            calls += "setting:$keepsPlaying"
        }
    }

    private class Bench(keepsPlaying: Boolean = true) {
        var now = 0L
        var settings = PageMediaSettings(keepsPlaying = keepsPlaying)
        val playing = HashSet<String>()
        val lapses = HashMap<String, Long>()
        var scheduled: Long? = null
        val targets = mutableListOf(Target("music"), Target("secret", isPrivate = true), Target("idle", isPrivate = true))
        val service = ArrayList<Boolean>()
        var startsAccepted = true
        var item: PageMediaSessionItem? = null
        var skip = 0
        val outcomes = ArrayList<Map<String, Any?>>()
        val background = PageMediaBackground(
            settings = { settings },
            targets = { targets.toList() },
            clock = { now },
            scheduleAt = { scheduled = it },
            service = { run -> service += run; if (run) startsAccepted else true },
            session = { next, seconds -> item = next; skip = seconds },
            playingPages = { playing.toSet() },
            lapsesAt = { id -> lapses[id] },
            outcome = { outcomes += it },
        )

        fun media(pageId: String, state: String, startedAt: Double = 1.0, isPrivate: Boolean = false) {
            if (state == "playing") {
                playing += pageId
                lapses[pageId] = now + PageMediaKeeper.CLAIM_LIFETIME_MS
            } else {
                playing -= pageId
                lapses -= pageId
            }
            background.took(mapOf("name" to "pages.media", "pageId" to pageId, "state" to state, "isPrivate" to isPrivate, "title" to "Song", "artist" to "Band", "startedAt" to startedAt, "at" to now.toDouble(), "position" to 3.0, "rate" to 1.0, "duration" to 200.0))
        }

        fun runScheduled() {
            now = scheduled ?: return
            background.fire()
        }
    }

    @Test
    fun theServiceStartsWhilePlayingInFrontAndKeepsRunningAway() {
        val bench = Bench()
        bench.media("music", "paused")
        assertEquals(emptyList<Boolean>(), bench.service)
        bench.media("music", "playing")
        assertEquals(listOf(true), bench.service)
        bench.background.serviceCreated()
        bench.background.left()
        bench.media("music", "paused")
        bench.media("music", "playing")
        assertEquals(listOf(true), bench.service)
        assertEquals("music", bench.item?.pageId)
    }

    @Test
    fun playbackThatStartsWhileAwayNeverStartsTheService() {
        val bench = Bench()
        bench.background.left()
        bench.media("music", "playing")
        assertEquals(emptyList<Boolean>(), bench.service)
        bench.background.cameBack()
        assertEquals(listOf(true), bench.service)
    }

    @Test
    fun aServiceStoppedFromRecentsIsStartedAgainWhenArdiaIsBackAndPlaying() {
        val bench = Bench()
        bench.media("music", "playing")
        bench.background.serviceCreated()
        bench.background.left()
        bench.background.serviceDestroyed()
        assertFalse(bench.background.runsService)
        assertEquals(listOf(true), bench.service)
        bench.background.cameBack()
        assertEquals(listOf(true, true), bench.service)
        bench.background.serviceCreated()
        assertTrue(bench.background.runsService)
    }

    @Test
    fun aRefusedStartOrForegroundIsTriedAgainOnlyWhileArdiaIsInFront() {
        val bench = Bench()
        bench.startsAccepted = false
        bench.media("music", "playing")
        assertEquals(listOf(true), bench.service)
        assertFalse(bench.background.runsService)
        bench.startsAccepted = true
        bench.media("music", "playing", startedAt = 2.0)
        assertEquals(listOf(true, true), bench.service)
        bench.background.serviceCreated()
        bench.background.left()
        bench.background.serviceRefused()
        assertFalse(bench.background.runsService)
        bench.media("music", "playing", startedAt = 3.0)
        assertEquals(listOf(true, true), bench.service)
        bench.background.cameBack()
        assertEquals(listOf(true, true, true), bench.service)
    }

    @Test
    fun withKeepPlayingOffNoServiceRunsAndTurningItOffStopsOneAtOnce() {
        val off = Bench(keepsPlaying = false)
        off.media("music", "playing")
        assertEquals(emptyList<Boolean>(), off.service)
        assertNull(off.item)
        val on = Bench()
        on.media("music", "playing")
        on.background.serviceCreated()
        on.settings = on.settings.copy(keepsPlaying = false)
        on.background.settingsChanged(keepsPlayingChanged = true)
        assertEquals(listOf(true, false), on.service)
        assertNull(on.item)
        assertEquals(listOf("setting:false"), on.targets[0].calls)
    }

    @Test
    fun theServiceStopsTenSecondsAfterNothingIsLeftToShowUnlessMediaComesBack() {
        val bench = Bench()
        bench.media("music", "playing")
        bench.background.serviceCreated()
        bench.background.left()
        bench.runScheduled()
        bench.media("music", "none")
        assertEquals(PageMediaBackground.KEPT_PLAYING_CHECK_MS + PageMediaBackground.STOP_AFTER_MS, bench.scheduled)
        bench.now = 8_000
        bench.media("music", "playing")
        bench.now = PageMediaBackground.KEPT_PLAYING_CHECK_MS + PageMediaBackground.STOP_AFTER_MS
        bench.background.fire()
        assertEquals(listOf(true), bench.service)
        bench.media("music", "none")
        bench.runScheduled()
        assertEquals(listOf(true, false), bench.service)
        bench.background.serviceDestroyed()
        assertFalse(bench.background.runsService)
    }

    @Test
    fun aPlayingItemThatStopsReportingLapsesWithItsClaimAndTheServiceLetsGo() {
        val bench = Bench()
        bench.media("music", "playing")
        bench.background.serviceCreated()
        bench.background.left()
        bench.runScheduled()
        assertEquals(PageMediaKeeper.CLAIM_LIFETIME_MS, bench.scheduled)
        bench.runScheduled()
        assertNull(bench.item)
        assertEquals(PageMediaKeeper.CLAIM_LIFETIME_MS + PageMediaBackground.STOP_AFTER_MS, bench.scheduled)
        bench.runScheduled()
        assertEquals(listOf(true, false), bench.service)
        bench.lapses["music"] = bench.now + PageMediaKeeper.CLAIM_LIFETIME_MS
        bench.background.fire()
        assertEquals("music", bench.item?.pageId)
    }

    @Test
    fun theControlsShowWhatIsPlayingWhenANewerPageIsPaused() {
        val bench = Bench()
        bench.media("music", "playing", startedAt = 1.0)
        bench.media("secret", "playing", startedAt = 2.0, isPrivate = true)
        bench.media("secret", "paused", startedAt = 2.0, isPrivate = true)
        assertEquals("music", bench.item?.pageId)
        assertTrue(bench.item!!.playing)
        bench.media("music", "paused", startedAt = 1.0)
        assertEquals("secret", bench.item?.pageId)
    }

    @Test
    fun leavingTellsEveryPageTheSettingAndReturningUndoes() {
        val bench = Bench()
        bench.background.left()
        bench.background.left()
        bench.background.cameBack()
        bench.background.cameBack()
        bench.settings = bench.settings.copy(keepsPlaying = false)
        bench.background.left()
        assertEquals(listOf("leave:1:true", "returned", "leave:2:false"), bench.targets[0].calls)
        assertEquals(2, bench.background.departures)
    }

    @Test
    fun mediaStillPlayingFiveSecondsAfterLeavingIsCountedOnceAndPrivateOnlyWhenAPrivatePagePlays() {
        val bench = Bench()
        bench.playing += "music"
        bench.background.left()
        assertEquals(PageMediaBackground.KEPT_PLAYING_CHECK_MS, bench.scheduled)
        bench.runScheduled()
        assertEquals(listOf("playingInBackground"), bench.outcomes.map { it["outcome"] })
        assertEquals(false, bench.outcomes.single()["isPrivate"])
        bench.background.fire()
        assertEquals(1, bench.outcomes.size)
        val secret = Bench()
        secret.playing += "secret"
        secret.background.left()
        secret.runScheduled()
        assertEquals(true, secret.outcomes.single()["isPrivate"])
    }

    @Test
    fun mediaThatStoppedOrAReturnBeforeTheCheckCountsNothing() {
        val stopped = Bench()
        stopped.playing += "music"
        stopped.background.left()
        stopped.playing.clear()
        stopped.runScheduled()
        val back = Bench()
        back.playing += "music"
        back.background.left()
        back.background.cameBack()
        back.now = PageMediaBackground.KEPT_PLAYING_CHECK_MS
        back.background.fire()
        val off = Bench(keepsPlaying = false)
        off.playing += "music"
        off.background.left()
        assertNull(off.scheduled)
        assertTrue(stopped.outcomes.isEmpty() && back.outcomes.isEmpty() && off.outcomes.isEmpty())
    }

    @Test
    fun theSessionShowsTheNewestStartedMediaAndAnIncognitoPageGenerically() {
        val bench = Bench()
        bench.media("music", "playing", startedAt = 1.0)
        bench.media("secret", "playing", startedAt = 2.0, isPrivate = true)
        assertEquals("secret", bench.item?.pageId)
        val view = PageMediaSessionView.of(bench.item!!, 30, { "example.com" }, { "Tab title" }, 0.0)
        assertEquals(PageMediaSessionView.INCOGNITO_TITLE, view.title)
        assertNull(view.artist)
        assertNull(view.artworkUrl)
        assertEquals(30_000L, view.skipMs)
        bench.media("secret", "none")
        assertEquals("music", bench.item?.pageId)
        assertEquals(PageMediaSettingsStore.STANDARD_SKIP, bench.skip)
    }

    @Test
    fun aPageWithoutMediaMetadataShowsItsTabTitleAndHostAsTheMiniPlayerDoes() {
        val bench = Bench()
        bench.lapses["music"] = PageMediaKeeper.CLAIM_LIFETIME_MS
        bench.background.took(mapOf("name" to "pages.media", "pageId" to "music", "state" to "playing", "isPrivate" to false, "title" to "", "artist" to "", "startedAt" to 1.0, "at" to 0.0, "position" to 3.0, "rate" to 1.0))
        val bare = PageMediaSessionView.of(bench.item!!, 15, { "example.com" }, { "Tab A video" }, 0.0)
        assertEquals("Tab A video", bare.title)
        assertEquals("example.com", bare.artist)
        val untitled = PageMediaSessionView.of(bench.item!!, 15, { "example.com" }, { "" }, 0.0)
        assertEquals("example.com", untitled.title)
        assertNull(untitled.artist)
        bench.media("music", "playing")
        val tagged = PageMediaSessionView.of(bench.item!!, 15, { "example.com" }, { "Tab A video" }, 0.0)
        assertEquals("Song", tagged.title)
        assertEquals("Band", tagged.artist)
    }

    @Test
    fun theSessionRunsAtThePagesSpeedAndStandsStillAtRateZero() {
        val bench = Bench()
        bench.media("music", "playing")
        val fast = PageMediaSessionView.of(bench.item!!.copy(rate = 1.5f), 15, { "" }, { "" }, 2_000.0)
        assertEquals(1.5f, fast.speed)
        assertTrue(fast.moving)
        assertEquals(3_000L + 3_000L, fast.positionMs)
        val stopped = PageMediaSessionView.of(bench.item!!.copy(rate = 0f), 15, { "" }, { "" }, 2_000.0)
        assertFalse(stopped.moving)
        assertEquals(1f, stopped.speed)
        assertEquals(3_000L, stopped.positionMs)
    }
}
