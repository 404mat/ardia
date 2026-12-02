package com.ardia.browser

import androidx.media3.common.Player
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PageMediaPlayerCommandsTest {
    private fun view(canPrevious: Boolean = false, canNext: Boolean = false) =
        PageMediaSessionView("Song", null, null, 200_000, 3_000, true, 15_000, canPrevious, canNext)

    @Test
    fun thePlayerOffersReleaseWithAndWithoutSomethingToShowSoMedia3RunsItsRelease() {
        assertEquals(setOf(Player.COMMAND_RELEASE), PageMediaPlayerCommands.of(null))
        assertTrue(Player.COMMAND_RELEASE in PageMediaPlayerCommands.of(view()))
        assertTrue(Player.COMMAND_RELEASE in PageMediaPlayerCommands.of(view(canPrevious = true, canNext = true)))
    }

    @Test
    fun trackButtonsAreOfferedOnlyWhenThePageOffersThem() {
        val plain = PageMediaPlayerCommands.of(view())
        assertFalse(Player.COMMAND_SEEK_TO_NEXT in plain || Player.COMMAND_SEEK_TO_PREVIOUS in plain)
        val tracks = PageMediaPlayerCommands.of(view(canPrevious = true, canNext = true))
        assertTrue(Player.COMMAND_SEEK_TO_NEXT in tracks && Player.COMMAND_SEEK_TO_PREVIOUS in tracks)
        assertTrue(listOf(Player.COMMAND_PLAY_PAUSE, Player.COMMAND_SEEK_BACK, Player.COMMAND_SEEK_FORWARD, Player.COMMAND_STOP).all { it in plain })
    }

    @Test
    fun theHubDropsAWatcherOnceItIsUnwatchedSoOnlyTheDeviceLogShowsMedia3CallsRelease() {
        val before = PageMediaSessionHub.watching
        repeat(50) {
            val watcher: () -> Unit = { }
            PageMediaSessionHub.watch(watcher)
            PageMediaSessionHub.unwatch(watcher)
        }
        assertEquals(before, PageMediaSessionHub.watching)
    }
}
