package com.ardia.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageMediaBackgroundTest {
    private class Target(override val pageId: String, override val isPrivate: Boolean = false) : PageMediaAwayTarget {
        val calls = ArrayList<String>()
        override fun leave(departure: Int, keepsPlaying: Boolean, sparesFullscreen: Boolean): Boolean {
            calls += if (sparesFullscreen) "leave:$departure:$keepsPlaying:spared" else "leave:$departure:$keepsPlaying"
            return true
        }
        override fun returned() {
            calls += "returned"
        }
        override fun settingChanged(keepsPlaying: Boolean) {
            calls += "setting:$keepsPlaying"
        }
    }

    private class Android(private val bench: Bench) {
        var exists = false
        var foreground = false
        var startsArrive = true
        var promotionsAllowedInFront = true
        private var creating = false
        private var destroying = false
        private var told = false
        val orders = ArrayList<PageMediaServiceOrder>()

        fun order(order: PageMediaServiceOrder) {
            orders += order
            when (order) {
                PageMediaServiceOrder.Start -> if (!exists && startsArrive) creating = true
                PageMediaServiceOrder.Promote -> if (exists) {
                    foreground = bench.inFront && promotionsAllowedInFront
                    told = true
                }
                PageMediaServiceOrder.Stop -> if (exists || creating) destroying = true
            }
        }

        fun state() = PageMediaServiceState(exists, exists && foreground)

        fun runMainThread() {
            if (creating) {
                creating = false
                exists = true
                foreground = bench.inFront && bench.playing.isNotEmpty()
                bench.background.serviceChanged()
            }
            if (destroying) {
                destroying = false
                exists = false
                foreground = false
                bench.background.serviceChanged()
            }
            if (told) {
                told = false
                bench.background.serviceChanged()
            }
        }

        fun refuseForeground() {
            foreground = false
            bench.background.serviceChanged()
        }

        fun destroyedBySystem() {
            exists = false
            foreground = false
            creating = false
            bench.background.serviceChanged()
        }
    }

    private class Bench(keepsPlaying: Boolean = true) {
        var now = 0L
        var inFront = true
        var settings = PageMediaSettings(keepsPlaying = keepsPlaying)
        val playing = HashSet<String>()
        val lapses = HashMap<String, Long>()
        var scheduled: Long? = null
        val targets = mutableListOf(Target("music"), Target("secret", isPrivate = true), Target("idle", isPrivate = true))
        val android = Android(this)
        val service get() = android.orders
        var item: PageMediaSessionItem? = null
        var skip = 0
        val outcomes = ArrayList<Map<String, Any?>>()
        val background = PageMediaBackground(
            settings = { settings },
            targets = { targets.toList() },
            clock = { now },
            scheduleAt = { scheduled = it },
            service = { android.order(it) },
            serviceState = { android.state() },
            session = { next, seconds -> item = next; skip = seconds },
            playingPages = { playing.toSet() },
            lapsesAt = { id -> lapses[id] },
            outcome = { outcomes += it },
        )

        fun leave() {
            inFront = false
            background.left()
        }

        fun back() {
            inFront = true
            background.cameBack()
        }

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

    private val start = PageMediaServiceOrder.Start
    private val promote = PageMediaServiceOrder.Promote
    private val stop = PageMediaServiceOrder.Stop

    @Test
    fun theServiceStartsWhilePlayingInFrontAndKeepsRunningAway() {
        val bench = Bench()
        bench.media("music", "paused")
        assertEquals(emptyList<PageMediaServiceOrder>(), bench.service)
        bench.media("music", "playing")
        assertEquals(listOf(start), bench.service)
        bench.android.runMainThread()
        assertTrue(bench.android.foreground)
        bench.leave()
        bench.media("music", "paused")
        bench.media("music", "playing")
        assertEquals(listOf(start), bench.service)
        assertEquals("music", bench.item?.pageId)
    }

    @Test
    fun playbackThatStartsWhileAwayNeverStartsTheService() {
        val bench = Bench()
        bench.leave()
        bench.media("music", "playing")
        assertEquals(emptyList<PageMediaServiceOrder>(), bench.service)
        bench.back()
        assertEquals(listOf(start), bench.service)
    }

    @Test
    fun aServiceStoppedFromRecentsIsStartedAgainWhenArdiaIsBackAndPlaying() {
        val bench = Bench()
        bench.media("music", "playing")
        bench.android.runMainThread()
        bench.leave()
        bench.android.destroyedBySystem()
        assertEquals(listOf(start), bench.service)
        bench.now = 3_000
        bench.back()
        assertEquals(listOf(start, start), bench.service)
        bench.android.runMainThread()
        assertTrue(bench.android.exists && bench.android.foreground)
    }

    @Test
    fun aRefusedPromotionLeavesTheInstanceAliveAndReturningAsksThatInstanceToPromoteItself() {
        val bench = Bench()
        bench.media("music", "playing")
        bench.android.runMainThread()
        bench.leave()
        bench.android.refuseForeground()
        assertTrue(bench.android.exists)
        assertEquals(listOf(start), bench.service)
        bench.media("music", "playing", startedAt = 2.0)
        assertEquals(listOf(start), bench.service)
        bench.now = 3_000
        bench.back()
        assertEquals(listOf(start, promote), bench.service)
        bench.android.runMainThread()
        assertTrue(bench.android.foreground)
        assertEquals(listOf(start, promote), bench.service)
    }

    @Test
    fun turningKeepPlayingOffStopsTheServiceInEveryStateItCanBeIn() {
        val refused = Bench()
        refused.media("music", "playing")
        refused.android.runMainThread()
        refused.leave()
        refused.android.refuseForeground()
        refused.settings = refused.settings.copy(keepsPlaying = false)
        refused.background.settingsChanged(keepsPlayingChanged = true)
        refused.android.runMainThread()
        assertEquals(listOf(start, stop), refused.service)
        assertFalse(refused.android.exists)
        val starting = Bench()
        starting.media("music", "playing")
        starting.settings = starting.settings.copy(keepsPlaying = false)
        starting.background.settingsChanged(keepsPlayingChanged = true)
        assertEquals(listOf(start), starting.service)
        starting.android.runMainThread()
        assertEquals(listOf(start, stop), starting.service)
        starting.android.runMainThread()
        assertFalse(starting.android.exists)
        val idle = Bench()
        idle.media("music", "playing")
        idle.android.runMainThread()
        idle.media("music", "paused")
        idle.settings = idle.settings.copy(keepsPlaying = false)
        idle.background.settingsChanged(keepsPlayingChanged = true)
        idle.android.runMainThread()
        assertEquals(listOf(start, stop), idle.service)
        assertFalse(idle.android.exists)
    }

    @Test
    fun aStartAndroidNeverActsOnIsCheckedTwoSecondsLaterFromASingleReportAndAskedAgainOnlyWhileInFront() {
        val bench = Bench()
        bench.android.startsArrive = false
        bench.media("music", "playing")
        assertEquals(listOf(start), bench.service)
        assertEquals(PageMediaBackground.ORDER_SPACING_MS, bench.scheduled)
        bench.runScheduled()
        assertEquals(listOf(start, start), bench.service)
        assertEquals(2 * PageMediaBackground.ORDER_SPACING_MS, bench.scheduled)
        bench.leave()
        bench.runScheduled()
        assertEquals(listOf(start, start), bench.service)
        bench.media("music", "playing", startedAt = 2.0)
        assertEquals(listOf(start, start), bench.service)
    }

    @Test
    fun aStartAndroidActsOnIsCheckedOnceAndAskedForNothingMore() {
        val bench = Bench()
        bench.media("music", "playing")
        bench.android.runMainThread()
        bench.runScheduled()
        assertEquals(listOf(start), bench.service)
        assertTrue(bench.android.exists && bench.android.foreground)
    }

    @Test
    fun aPromotionTheInstanceKeepsRefusingInFrontIsAskedAgainEveryTwoSecondsAndNoSooner() {
        val stubborn = Bench()
        stubborn.android.promotionsAllowedInFront = false
        stubborn.media("music", "playing")
        stubborn.android.runMainThread()
        stubborn.android.refuseForeground()
        assertEquals(listOf(start, promote), stubborn.service)
        stubborn.android.runMainThread()
        stubborn.android.runMainThread()
        assertEquals(listOf(start, promote), stubborn.service)
        assertEquals(PageMediaBackground.ORDER_SPACING_MS, stubborn.scheduled)
        stubborn.runScheduled()
        assertEquals(listOf(start, promote, promote), stubborn.service)
    }

    @Test
    fun withKeepPlayingOffNoServiceRunsAndTurningItOffStopsOneAtOnce() {
        val off = Bench(keepsPlaying = false)
        off.media("music", "playing")
        assertEquals(emptyList<PageMediaServiceOrder>(), off.service)
        assertNull(off.item)
        val on = Bench()
        on.media("music", "playing")
        on.android.runMainThread()
        on.settings = on.settings.copy(keepsPlaying = false)
        on.background.settingsChanged(keepsPlayingChanged = true)
        assertEquals(listOf(start, stop), on.service)
        on.android.runMainThread()
        assertFalse(on.android.exists)
        assertNull(on.item)
        assertEquals(listOf("setting:false"), on.targets[0].calls)
    }

    @Test
    fun theServiceStopsTenSecondsAfterNothingIsLeftToShowUnlessMediaComesBack() {
        val bench = Bench()
        bench.media("music", "playing")
        bench.android.runMainThread()
        bench.leave()
        bench.runScheduled()
        bench.media("music", "none")
        assertEquals(PageMediaBackground.KEPT_PLAYING_CHECK_MS + PageMediaBackground.STOP_AFTER_MS, bench.scheduled)
        bench.now = 8_000
        bench.media("music", "playing")
        bench.now = PageMediaBackground.KEPT_PLAYING_CHECK_MS + PageMediaBackground.STOP_AFTER_MS
        bench.background.fire()
        assertEquals(listOf(start), bench.service)
        bench.media("music", "none")
        assertEquals(bench.now + PageMediaBackground.STOP_AFTER_MS, bench.scheduled)
        bench.runScheduled()
        assertEquals(listOf(start, stop), bench.service)
        bench.android.runMainThread()
        assertFalse(bench.android.exists)
    }

    @Test
    fun aPlayingItemThatStopsReportingLapsesWithItsClaimAndTheServiceLetsGo() {
        val bench = Bench()
        bench.media("music", "playing")
        bench.android.runMainThread()
        bench.leave()
        bench.runScheduled()
        assertEquals(PageMediaKeeper.CLAIM_LIFETIME_MS, bench.scheduled)
        bench.runScheduled()
        assertNull(bench.item)
        assertEquals(PageMediaKeeper.CLAIM_LIFETIME_MS + PageMediaBackground.STOP_AFTER_MS, bench.scheduled)
        bench.runScheduled()
        assertEquals(listOf(start, stop), bench.service)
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
        bench.leave()
        bench.leave()
        bench.back()
        bench.back()
        bench.settings = bench.settings.copy(keepsPlaying = false)
        bench.leave()
        assertEquals(listOf("leave:1:true", "returned", "leave:2:false"), bench.targets[0].calls)
        assertEquals(2, bench.background.departures)
    }

    @Test
    fun floatingIntoPictureInPictureLeavesEveryOtherPageAndSparesTheFloatingOnesFullscreenVideo() {
        val bench = Bench(keepsPlaying = false)
        bench.inFront = false
        bench.background.left(sparing = "secret")
        assertEquals(listOf("leave:1:false"), bench.targets[0].calls)
        assertEquals(listOf("leave:1:false:spared"), bench.targets[1].calls)
        bench.back()
        bench.leave()
        assertEquals(listOf("leave:1:false", "returned", "leave:2:false"), bench.targets[0].calls)
        assertEquals(listOf("leave:1:false:spared", "returned", "leave:2:false"), bench.targets[1].calls)
    }

    @Test
    fun mediaStillPlayingFiveSecondsAfterLeavingIsCountedOnceAndPrivateOnlyWhenAPrivatePagePlays() {
        val bench = Bench()
        bench.playing += "music"
        bench.leave()
        assertEquals(PageMediaBackground.KEPT_PLAYING_CHECK_MS, bench.scheduled)
        bench.runScheduled()
        assertEquals(listOf("playingInBackground"), bench.outcomes.map { it["outcome"] })
        assertEquals(false, bench.outcomes.single()["isPrivate"])
        bench.background.fire()
        assertEquals(1, bench.outcomes.size)
        val secret = Bench()
        secret.playing += "secret"
        secret.leave()
        secret.runScheduled()
        assertEquals(true, secret.outcomes.single()["isPrivate"])
    }

    @Test
    fun mediaThatStoppedOrAReturnBeforeTheCheckCountsNothing() {
        val stopped = Bench()
        stopped.playing += "music"
        stopped.leave()
        stopped.playing.clear()
        stopped.runScheduled()
        val back = Bench()
        back.playing += "music"
        back.leave()
        back.back()
        back.now = PageMediaBackground.KEPT_PLAYING_CHECK_MS
        back.background.fire()
        val off = Bench(keepsPlaying = false)
        off.playing += "music"
        off.leave()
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
