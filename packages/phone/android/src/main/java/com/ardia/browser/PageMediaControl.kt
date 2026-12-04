package com.ardia.browser

import org.json.JSONObject

internal class PageMediaControl<R : Any>(
    private val clock: () -> Long,
    private val wallClock: () -> Double,
    private val post: (R, String) -> Boolean,
    private val elapsed: () -> Long = clock,
) {
    private data class Target<R>(val reply: R, val token: String, val playback: Int)
    private class Run<R>(val target: Target<R>, val request: Int, val play: Boolean, val due: Long, val completed: (Boolean) -> Unit) {
        var pauseSeen = false
    }
    private class Offer<R>(val target: Target<R>, val request: Int, val until: Long)

    private var sequence = 0
    private var run: Run<R>? = null
    private var offer: Offer<R>? = null
    private var warm: Offer<R>? = null

    val dueAt: Long? get() = listOfNotNull(run?.due, offer?.until, warm?.until).minOrNull()?.let { clock() + (it - elapsed()).coerceAtLeast(0) }

    val playingPending: Boolean get() = run?.play == true

    fun holdUntil(frame: PageMediaFrames.Frame<R>?): Long? = listOfNotNull(offer?.takeIf { it.target == frame?.target() }?.until, run?.takeIf { it.play && it.target == frame?.target() }?.due, warm?.takeIf { it.target == frame?.target() }?.until).maxOrNull()?.takeIf { elapsed() < it }?.let { clock() + it - elapsed() }

    fun until(frame: PageMediaFrames.Frame<R>?): Long? = offer?.takeIf { it.target == frame?.target() && elapsed() < it.until }?.let { clock() + it.until - elapsed() }

    fun start(frame: PageMediaFrames.Frame<R>?, play: Boolean, completed: (Boolean) -> Unit): Boolean {
        expire()
        val target = frame?.target()
        val previous = offer
        if (frame == null || target == null || target.playback == 0 || (!play && frame.report.state != PageMediaState.Playing) || (play && previous?.target != target)) {
            clear()
            completed(false)
            return false
        }
        if (play) offer = null
        clear()
        sequence = if (sequence >= Int.MAX_VALUE - 1) 1 else sequence + 1
        val next = Run(target, sequence, play, elapsed() + COMMAND_MILLIS, completed)
        run = next
        val order = JSONObject().put("token", target.token).put("name", if (play) "systemPlay" else "systemPause")
            .put("stamp", target.playback).put("request", next.request).put("deadline", wallClock().toLong() + COMMAND_MILLIS)
        if (!post(target.reply, PageMediaScript.PREFIX + order)) {
            clear()
            return false
        }
        return true
    }

    fun heard(reply: R, message: PageMediaMessage, best: PageMediaFrames.Frame<R>?) {
        expire()
        when (message) {
            is PageMediaMessage.Report -> {
                val report = message.report
                val active = run
                if (active != null && active.target.reply == reply) {
                    if (report.token != active.target.token || report.playback != active.target.playback || report.ended || report.state == PageMediaState.None) clear()
                    else if (!active.play && report.state == PageMediaState.Paused && report.systemPause == active.request) active.pauseSeen = true
                }
                val held = offer
                if (held != null && (held.target != best?.target() || (held.target.reply == reply && (report.token != held.target.token || report.playback != held.target.playback || report.state != PageMediaState.Paused || report.ended || report.systemPause != held.request)))) clear()
            }
            is PageMediaMessage.ControlAnswer -> {
                val active = run ?: return
                if (active.target.reply != reply || active.target.token != message.token || active.target.playback != message.playback || active.request != message.request) return
                run = null
                val accepted = message.accepted && best != null && best.target() == active.target && (if (active.play) best.report.state == PageMediaState.Playing else active.pauseSeen && best.report.state == PageMediaState.Paused && best.report.systemPause == active.request && !best.report.ended)
                if (accepted && active.play) {
                    val body = JSONObject().put("token", active.target.token).put("name", "confirmSystem").put("request", active.request).put("stamp", active.target.playback)
                    post(active.target.reply, PageMediaScript.PREFIX + body)
                    warm = Offer(active.target, active.request, active.due)
                }
                if (accepted && !active.play) offer = Offer(active.target, active.request, active.due - COMMAND_MILLIS + PAUSE_MILLIS)
                if (!accepted) cancel(active.target, active.request)
                active.completed(accepted)
            }
            is PageMediaMessage.Gone -> if (offer?.target?.reply == reply || run?.target?.reply == reply) clear()
            else -> Unit
        }
        if (offer?.let { it.target != best?.target() } == true) clear()
    }

    fun reconcile(best: PageMediaFrames.Frame<R>?) {
        if (run?.let { it.target != best?.target() } == true || offer?.let { it.target != best?.target() } == true) clear()
        if (warm?.let { it.target != best?.target() } == true) warm = null
    }

    fun forget(reply: R) {
        if (offer?.target?.reply == reply || run?.target?.reply == reply) clear()
    }

    fun expire() {
        if (warm?.let { elapsed() >= it.until } == true) warm = null
        if (run?.let { elapsed() >= it.due } == true || offer?.let { elapsed() >= it.until } == true) clear()
    }

    fun clearFor(token: String, playback: Int) {
        val targets = listOfNotNull(run?.target, offer?.target, warm?.target)
        if (targets.any { it.token == token && it.playback == playback }) clear()
    }

    fun clear() {
        val pending = run
        val held = offer
        run = null
        offer = null
        warm = null
        pending?.let { cancel(it.target, it.request); it.completed(false) }
        held?.let { cancel(it.target, it.request) }
    }

    private fun cancel(target: Target<R>, request: Int) {
        val body = JSONObject().put("token", target.token).put("name", "cancelSystem").put("request", request).put("stamp", target.playback)
        post(target.reply, PageMediaScript.PREFIX + body)
    }

    private fun PageMediaFrames.Frame<R>.target() = Target(reply, report.token, report.playback)

    companion object {
        const val COMMAND_MILLIS = 3_000L
        const val PAUSE_MILLIS = 600_000L
    }
}
