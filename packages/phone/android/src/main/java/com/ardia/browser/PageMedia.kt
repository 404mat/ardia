package com.ardia.browser

import android.os.Handler
import android.os.SystemClock
import androidx.webkit.JavaScriptReplyProxy

internal class PageMedia(
    pageId: String,
    isPrivate: Boolean,
    private val handler: Handler,
    heardBy: (pageId: String, heard: PageMediaIntake.Heard<*>) -> Unit,
    emit: (Map<String, Any?>) -> Unit,
) {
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
    )

    val generation: Int get() = publisher.currentGeneration

    fun heard(data: String?, reply: JavaScriptReplyProxy, from: Int, fromTop: Boolean): Boolean = publisher.heard(data, reply, from, fromTop)

    fun transferring() = publisher.transferring()

    fun command(name: String, seconds: Double?): Boolean = publisher.command(name, seconds)

    fun refresh(): Boolean = publisher.refresh()

    fun ended() = publisher.ended()
}
