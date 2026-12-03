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

        fun published(item: PageMediaSessionItem?) {
            if (!exists) return
            if (item == null) foreground = false else if (item.playing && !foreground && bench.inFront && promotionsAllowedInFront) foreground = true
        }

        fun runMainThread() {
            if (creating) {
                creating = false
                exists = true
                foreground = bench.inFront && bench.sound == SoundHold.State.Heard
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
        var wall = 1_000_000.0
        var inFront = true
        var settings = PageMediaSettings(keepsPlaying = keepsPlaying)
        var sound = SoundHold.State.Down
        val sounding = ArrayList<PageMediaSoundingPage>()
        var scheduled: Long? = null
        val targets = mutableListOf(Target("music"), Target("secret", isPrivate = true), Target("idle", isPrivate = true))
        val android = Android(this)
        val service get() = android.orders
        var item: PageMediaSessionItem? = null
        var skip = 0
        val background = PageMediaBackground(
            settings = { settings },
            targets = { targets.toList() },
            clock = { now },
            wallClock = { wall },
            scheduleAt = { scheduled = it },
            service = { android.order(it) },
            serviceState = { android.state() },
            session = { next, seconds -> item = next; skip = seconds; android.published(next) },
            sound = { sound },
            soundingPages = { sounding.toList() },
        )

        fun leave() {
            inFront = false
            background.left()
        }

        fun back() {
            inFront = true
            background.cameBack()
        }

        fun heard(vararg pages: String, isPrivate: Boolean = false) {
            sounding.clear()
            for (page in pages) sounding += PageMediaSoundingPage(page, isPrivate)
            sound = if (pages.isEmpty()) SoundHold.State.Down else SoundHold.State.Heard
            background.soundChanged()
        }

        fun lingering() {
            sounding.clear()
            sound = SoundHold.State.Lingering
            background.soundChanged()
        }

        fun media(pageId: String, state: String, startedAt: Double = 1.0, isPrivate: Boolean = false, ended: Boolean = false, playback: Int = 7, title: String = "Song") {
            background.took(mapOf("name" to "pages.media", "pageId" to pageId, "state" to state, "isPrivate" to isPrivate, "title" to title, "artist" to "Band", "startedAt" to startedAt, "at" to wall, "position" to 3.0, "rate" to 1.0, "duration" to 200.0, "ended" to ended, "playback" to playback))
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
    fun theServiceStartsOnlyWhenAPagesSoundIsHeardWithArdiaInFrontAndKeepsRunningAway() {
        val bench = Bench()
        bench.media("music", "playing")
        assertEquals(emptyList<PageMediaServiceOrder>(), bench.service)
        bench.heard("music")
        assertEquals(listOf(start), bench.service)
        bench.android.runMainThread()
        assertTrue(bench.android.foreground)
        bench.leave()
        bench.media("music", "playing", startedAt = 2.0)
        assertEquals(listOf(start), bench.service)
        assertEquals("music", bench.item?.pageId)
    }

    @Test
    fun aPagesClaimAloneNeverStartsTheServiceWhileAndroidListsNoPlayer() {
        val bench = Bench()
        bench.media("music", "playing")
        bench.sounding += PageMediaSoundingPage("music", false)
        bench.sound = SoundHold.State.Down
        bench.background.soundChanged()
        assertEquals(emptyList<PageMediaServiceOrder>(), bench.service)
        assertNull(bench.item)
        val lingering = Bench()
        lingering.heard("music")
        lingering.android.runMainThread()
        lingering.android.destroyedBySystem()
        lingering.now = 3_000
        lingering.sounding += PageMediaSoundingPage("music", false)
        lingering.sound = SoundHold.State.Lingering
        lingering.background.soundChanged()
        assertEquals(listOf(start), lingering.service)
        val hold = SoundHold { 0L }
        assertEquals(SoundHold.State.Down, hold.update(pagesReport = true, deviceListsPlayer = false))
        assertEquals(SoundHold.State.Down, hold.update(pagesReport = false, deviceListsPlayer = true))
    }

    @Test
    fun soundHeardWhileAwayNeverStartsTheServiceAndReturningDoes() {
        val bench = Bench()
        bench.leave()
        bench.heard("music")
        assertEquals(emptyList<PageMediaServiceOrder>(), bench.service)
        bench.back()
        assertEquals(listOf(start), bench.service)
    }

    @Test
    fun aServiceStoppedFromRecentsIsStartedAgainWhenArdiaIsBackAndHeard() {
        val bench = Bench()
        bench.heard("music")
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
        bench.heard("music")
        bench.android.runMainThread()
        bench.leave()
        bench.android.refuseForeground()
        assertTrue(bench.android.exists)
        assertEquals(listOf(start), bench.service)
        bench.now = 3_000
        bench.back()
        assertEquals(listOf(start, promote), bench.service)
        bench.android.runMainThread()
        assertTrue(bench.android.foreground)
    }

    @Test
    fun turningKeepPlayingOffStopsTheServiceInEveryStateItCanBeIn() {
        for (setUp in listOf<(Bench) -> Unit>(
            { it.android.runMainThread(); it.leave(); it.android.refuseForeground() },
            { },
            { it.android.runMainThread(); it.lingering() },
        )) {
            val bench = Bench()
            bench.heard("music")
            setUp(bench)
            bench.settings = bench.settings.copy(keepsPlaying = false)
            bench.background.settingsChanged(keepsPlayingChanged = true)
            bench.android.runMainThread()
            bench.android.runMainThread()
            assertEquals(stop, bench.service.last())
            assertFalse(bench.android.exists)
            assertNull(bench.item)
        }
    }

    @Test
    fun withKeepPlayingOffSoundNeverStartsAService() {
        val bench = Bench(keepsPlaying = false)
        bench.media("music", "playing")
        bench.heard("music")
        assertEquals(emptyList<PageMediaServiceOrder>(), bench.service)
        assertNull(bench.item)
    }

    @Test
    fun theServiceRunsThroughTheThirtySecondGraceAndStopsWhenTheHoldIsDown() {
        val bench = Bench()
        bench.heard("music")
        bench.android.runMainThread()
        bench.leave()
        bench.lingering()
        assertEquals(listOf(start), bench.service)
        bench.heard()
        assertEquals(listOf(start, stop), bench.service)
        bench.android.runMainThread()
        assertFalse(bench.android.exists)
    }

    @Test
    fun aStartAndroidNeverActsOnIsCheckedTwoSecondsLaterAndAskedAgainOnlyWhileInFront() {
        val bench = Bench()
        bench.android.startsArrive = false
        bench.heard("music")
        assertEquals(listOf(start), bench.service)
        assertEquals(PageMediaBackground.ORDER_SPACING_MS, bench.scheduled)
        bench.runScheduled()
        assertEquals(listOf(start, start), bench.service)
        bench.leave()
        bench.runScheduled()
        assertEquals(listOf(start, start), bench.service)
    }

    @Test
    fun aPromotionTheInstanceKeepsRefusingInFrontIsAskedAgainEveryTwoSecondsAndNoSooner() {
        val bench = Bench()
        bench.android.promotionsAllowedInFront = false
        bench.heard("music")
        bench.android.runMainThread()
        bench.android.refuseForeground()
        assertEquals(listOf(start, promote), bench.service)
        bench.android.runMainThread()
        assertEquals(listOf(start, promote), bench.service)
        bench.runScheduled()
        assertEquals(listOf(start, promote, promote), bench.service)
    }

    @Test
    fun whileHeardTheControlsShowAPlayingPageWhoseSoundIsHeardAndNeverAPausedOne() {
        val bench = Bench()
        bench.media("music", "playing", startedAt = 1.0)
        bench.media("video", "paused", startedAt = 2.0)
        bench.media("muted", "playing", startedAt = 3.0)
        bench.heard("music")
        assertEquals("music", bench.item?.pageId)
        assertTrue(bench.item!!.playing)
    }

    @Test
    fun soundFromAPageWithNoPlayingRecordStillShowsAPlayingItemSoMedia3KeepsTheForeground() {
        val bench = Bench()
        bench.media("detached", "paused")
        bench.heard("detached", isPrivate = true)
        val item = bench.item!!
        assertEquals("detached", item.pageId)
        assertTrue(item.playing && item.isPrivate)
        assertEquals(PageMediaSessionView.INCOGNITO_TITLE, PageMediaSessionView.of(item, 15, { "a.example" }, { "Tab" }, bench.wall).title)
        val view = PageMediaSessionView.of(item.copy(isPrivate = false), 15, { "a.example" }, { "Tab" }, bench.wall)
        assertEquals("Tab", view.title)
        assertFalse(view.moving)
    }

    @Test
    fun playIsOfferedOnlyForTheShownPlayingRecordOnceThatSamePlaybackPauses() {
        val bench = Bench()
        bench.media("music", "playing", playback = 3)
        bench.heard("music")
        bench.media("music", "paused", playback = 3)
        bench.lingering()
        assertEquals("music", bench.item?.pageId)
        assertTrue(bench.item!!.resumable && !bench.item!!.playing)
        bench.media("music", "paused", playback = 3, title = "Next title")
        assertTrue(bench.item!!.resumable)
        bench.media("music", "paused", playback = 4)
        assertFalse(bench.item!!.resumable)
    }

    @Test
    fun playStartingATrackTheUserNeverPausedIsNotOfferedEvenForARecentPauseElsewhere() {
        val bench = Bench()
        bench.media("b", "paused", startedAt = 2.0, playback = 9)
        bench.media("a", "playing", startedAt = 1.0, playback = 3)
        bench.heard("a")
        assertEquals("a", bench.item?.pageId)
        bench.media("a", "paused", startedAt = 1.0, playback = 3, ended = true)
        bench.lingering()
        assertEquals("a", bench.item?.pageId)
        assertFalse(bench.item!!.resumable)
        bench.media("b", "paused", startedAt = 2.0, playback = 9, title = "Updated")
        assertEquals("a", bench.item?.pageId)
        assertFalse(bench.item!!.resumable)
    }

    @Test
    fun aTrackThatEndedJustBeforePauseIsNeverOffered() {
        val bench = Bench()
        bench.media("music", "playing", playback = 3)
        bench.heard("music")
        bench.media("music", "paused", playback = 3, ended = true)
        bench.lingering()
        assertFalse(bench.item!!.resumable)
    }

    @Test
    fun aQueuedQuietReportCannotEraseAPauseBecauseNoPauseIsRecordedButTheShownPlayback() {
        val bench = Bench()
        bench.media("music", "playing", playback = 3)
        bench.heard("music")
        bench.media("music", "paused", playback = 3)
        bench.lingering()
        bench.background.soundChanged()
        assertTrue(bench.item!!.resumable)
        bench.heard()
        assertNull(bench.item)
    }

    @Test
    fun aRefusedPlayWithdrawsPlayAtOnce() {
        val bench = Bench()
        bench.media("music", "playing", playback = 3)
        bench.heard("music")
        bench.media("music", "paused", playback = 3)
        bench.lingering()
        assertTrue(bench.item!!.resumable)
        bench.background.playRefused("music", 3)
        assertEquals("music", bench.item?.pageId)
        assertFalse(bench.item!!.resumable)
    }

    @Test
    fun aRefusalWithdrawsPlayOnlyForThePlaybackItWasFor() {
        val bench = Bench()
        bench.media("b", "playing", playback = 5)
        bench.heard("b")
        bench.media("b", "paused", playback = 5)
        bench.lingering()
        assertTrue(bench.item!!.resumable)
        bench.background.playRefused("a", 3)
        bench.background.playRefused("b", 4)
        assertTrue(bench.item!!.resumable)
        bench.background.playRefused("b", null)
        assertFalse(bench.item!!.resumable)
    }

    @Test
    fun anotherPlaybackShownAfterAPauseReplacesItsProvenance() {
        val bench = Bench()
        bench.media("a", "playing", playback = 3)
        bench.heard("a")
        bench.media("a", "paused", playback = 3)
        bench.heard("b")
        assertEquals("b", bench.item?.pageId)
        bench.lingering()
        assertEquals("b", bench.item?.pageId)
        assertFalse(bench.item!!.resumable)
    }

    @Test
    fun everyEventThatEndsAPlaybackClearsItsProvenanceAndItsShownSnapshot() {
        val pageGone = setOf("page closed", "page navigated or its renderer gone", "setting off", "sound Down")
        val events = linkedMapOf<String, (Bench) -> Unit>(
            "page closed" to { it.background.forgot("a") },
            "page navigated or its renderer gone" to { it.media("a", "none") },
            "Play refused or timed out" to { it.background.playRefused("a", 3) },
            "in-app Play refused" to { it.background.playRefused("a", null) },
            "another item shown" to { it.heard("b") },
            "setting off" to {
                it.settings = it.settings.copy(keepsPlaying = false)
                it.background.settingsChanged(keepsPlayingChanged = true)
                it.settings = it.settings.copy(keepsPlaying = true)
                it.background.settingsChanged(keepsPlayingChanged = true)
            },
            "sound Down" to { it.heard() },
        )
        for ((event, happen) in events) {
            val bench = Bench()
            bench.media("a", "playing", playback = 3)
            bench.heard("a")
            bench.media("a", "paused", playback = 3)
            bench.lingering()
            assertTrue(event, bench.item!!.resumable)
            happen(bench)
            bench.lingering()
            val shown = bench.item
            assertFalse(event, shown != null && shown.pageId == "a" && shown.resumable)
            if (event in pageGone) assertFalse(event, shown?.pageId == "a")
        }
    }

    @Test
    fun theGraceKeepsANonEmptyPlaylistSoMedia3KeepsTheForegroundAndDownEmptiesIt() {
        val bench = Bench()
        bench.heard("clip")
        bench.android.runMainThread()
        assertTrue(bench.android.foreground)
        bench.leave()
        bench.lingering()
        assertEquals("clip", bench.item?.pageId)
        assertTrue(bench.item!!.bare && !bench.item!!.resumable && !bench.item!!.playing)
        assertTrue(bench.android.foreground)
        bench.heard("clip")
        assertTrue(bench.android.foreground)
        bench.heard()
        assertNull(bench.item)
        assertEquals(stop, bench.service.last())
    }

    @Test
    fun media3PromotesOnAPublishedPlayingItemOnlyWhereAndroidAllowsItAndThatIsBoundToSound() {
        val bench = Bench()
        bench.heard("music")
        bench.android.runMainThread()
        bench.leave()
        bench.lingering()
        bench.android.refuseForeground()
        bench.heard("music")
        assertFalse(bench.android.foreground)
        assertEquals(listOf(start), bench.service)
        bench.back()
        assertTrue(bench.android.foreground)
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
    fun theSessionShowsAnIncognitoPageGenericallyAndUsesTheSkipLength() {
        val bench = Bench()
        bench.settings = bench.settings.copy(skipSeconds = 30)
        bench.media("secret", "playing", isPrivate = true)
        bench.heard("secret", isPrivate = true)
        val view = PageMediaSessionView.of(bench.item!!, bench.skip, { "example.com" }, { "Tab title" }, 0.0)
        assertEquals(PageMediaSessionView.INCOGNITO_TITLE, view.title)
        assertNull(view.artist)
        assertNull(view.artworkUrl)
        assertEquals(30_000L, view.skipMs)
    }

    @Test
    fun aPageWithoutMediaMetadataShowsItsTabTitleAndHostAsTheMiniPlayerDoes() {
        val bench = Bench()
        bench.background.took(mapOf("name" to "pages.media", "pageId" to "music", "state" to "playing", "isPrivate" to false, "title" to "", "artist" to "", "startedAt" to 1.0, "at" to 0.0, "position" to 3.0, "rate" to 1.0))
        bench.heard("music")
        val bare = PageMediaSessionView.of(bench.item!!, 15, { "example.com" }, { "Tab A video" }, 0.0)
        assertEquals("Tab A video", bare.title)
        assertEquals("example.com", bare.artist)
        val untitled = PageMediaSessionView.of(bench.item!!, 15, { "example.com" }, { "" }, 0.0)
        assertEquals("example.com", untitled.title)
        assertNull(untitled.artist)
    }

    @Test
    fun theSessionRunsAtThePagesSpeedAndStandsStillAtRateZero() {
        val bench = Bench()
        bench.media("music", "playing")
        bench.heard("music")
        val item = bench.item!!.copy(sampledAtWallMs = 0.0)
        val fast = PageMediaSessionView.of(item.copy(rate = 1.5f), 15, { "" }, { "" }, 2_000.0)
        assertEquals(1.5f, fast.speed)
        assertTrue(fast.moving)
        assertEquals(3_000L + 3_000L, fast.positionMs)
        val stopped = PageMediaSessionView.of(item.copy(rate = 0f), 15, { "" }, { "" }, 2_000.0)
        assertFalse(stopped.moving)
        assertEquals(1f, stopped.speed)
        assertEquals(3_000L, stopped.positionMs)
    }
}
