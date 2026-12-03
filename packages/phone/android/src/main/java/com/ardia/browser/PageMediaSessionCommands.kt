package com.ardia.browser

import android.os.Handler

internal class PageMediaSessionCommands(
    private val handler: Handler,
    private val pages: () -> Collection<WebViewPage>,
    private val page: (String) -> WebViewPage?,
    private val pauseSound: () -> Unit,
    private val prepareToPlay: (WebViewPage) -> Unit,
    private val refused: (pageId: String, playback: Int?) -> Unit,
) {
    fun command(pageId: String, name: String, seconds: Double?, playback: Int): Boolean {
        if (name == "pause") {
            pauseEverything()
            page(pageId)?.media?.command("pause", null)
            return true
        }
        return page(pageId)?.media?.command(name, seconds, playback) == true
    }

    fun pauseEverything() {
        for (each in pages()) each.media.standDown()
        pauseSound()
    }

    fun play(pageId: String, playback: Int, done: (Boolean) -> Unit) {
        var settled = false
        val finish: (Boolean) -> Unit = { accepted ->
            if (!settled) {
                settled = true
                if (!accepted) refused(pageId, playback)
                done(accepted)
            }
        }
        val waiting = Runnable { finish(false) }
        val shown = page(pageId) ?: return finish(false)
        prepareToPlay(shown)
        if (!shown.media.playChecked(playback) { accepted -> handler.post { handler.removeCallbacks(waiting); finish(accepted) } }) return finish(false)
        handler.postDelayed(waiting, PLAY_WAIT_MS)
    }

    companion object {
        const val PLAY_WAIT_MS = 3_000L
    }
}
