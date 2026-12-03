package com.ardia.browser

import android.os.Handler
import android.os.SystemClock
import androidx.webkit.JavaScriptReplyProxy

internal class PageMedia(
    override val pageId: String,
    override val isPrivate: Boolean,
    private val handler: Handler,
    heardBy: (pageId: String, heard: PageMediaIntake.Heard<*>) -> Unit,
    emit: (Map<String, Any?>) -> Unit,
    keepsPlaying: () -> Boolean,
) : PageMediaAwayTarget {
    private val runs: Map<PageMediaPublisher.Timer, Runnable> = PageMediaPublisher.Timer.values().associateWith { timer -> Runnable { publisher.fire(timer) } }

    private val publisher: PageMediaPublisher<JavaScriptReplyProxy> = PageMediaPublisher(
        pageId = pageId,
        isPrivate = isPrivate,
        clock = SystemClock::uptimeMillis,
        wallClock = { System.currentTimeMillis().toDouble() },
        timers = { timer, at ->
            val run = runs.getValue(timer)
            handler.removeCallbacks(run)
            if (at != null) handler.postAtTime(run, at)
        },
        post = { reply, message -> runCatching { reply.postMessage(message) }.isSuccess },
        heardBy = heardBy,
        emit = emit,
        keepsPlaying = keepsPlaying,
    )

    val generation: Int get() = publisher.currentGeneration

    fun heard(data: String?, reply: JavaScriptReplyProxy, from: Int): Boolean = publisher.heard(data, reply, from)

    fun transferring() = publisher.transferring()

    fun command(name: String, seconds: Double?, playback: Int? = null): Boolean = publisher.command(name, seconds, playback)

    fun playChecked(playback: Int, answered: (Boolean) -> Unit): Boolean = publisher.playChecked(playback, answered)

    fun standDown() = publisher.standDown()

    fun refresh(): Boolean = publisher.refresh()

    fun ended() = publisher.ended()

    fun documentChanged() = publisher.documentChanged()

    override fun leave(departure: Int, keepsPlaying: Boolean): Boolean = publisher.leave(departure, keepsPlaying)

    override fun returned() = publisher.returned()

    override fun settingChanged(keepsPlaying: Boolean) = publisher.settingChanged(keepsPlaying)
}
