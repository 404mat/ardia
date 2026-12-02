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
    fun aBareSoundingPageGetsPauseAndStopOnlyAndAPausedRecordWithoutProvenanceGetsNoPlay() {
        val bare = PageMediaPlayerCommands.of(view().copy(bare = true))
        assertTrue(Player.COMMAND_PLAY_PAUSE in bare && Player.COMMAND_STOP in bare)
        assertFalse(listOf(Player.COMMAND_SEEK_BACK, Player.COMMAND_SEEK_FORWARD, Player.COMMAND_SEEK_TO_NEXT, Player.COMMAND_SEEK_TO_PREVIOUS).any { it in bare })
        val stranger = PageMediaPlayerCommands.of(view(canPrevious = true, canNext = true).copy(playing = false))
        assertFalse(Player.COMMAND_PLAY_PAUSE in stranger || Player.COMMAND_SEEK_FORWARD in stranger || Player.COMMAND_SEEK_TO_NEXT in stranger)
        assertTrue(Player.COMMAND_STOP in stranger)
        val resumable = PageMediaPlayerCommands.of(view(canNext = true).copy(playing = false, canPlay = true))
        assertTrue(Player.COMMAND_PLAY_PAUSE in resumable && Player.COMMAND_SEEK_FORWARD in resumable && Player.COMMAND_SEEK_TO_NEXT in resumable)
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
