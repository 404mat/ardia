package com.ardia.browser

class PageMediaIntake<R : Any>(private val gate: PageMediaGate<R> = PageMediaGate()) {
    data class Heard<R>(val publish: Boolean, val renewed: Boolean, val frame: PageMediaFrames.Frame<R>?)

    val frames = PageMediaFrames<R>()
    private var sent: Pair<PageMediaReport, Double>? = null

    val drainAt: Long? get() = gate.drainAt

    val settleAt: Long? get() = frames.nextSettle

    fun offer(sender: R, data: String, now: Long, wallMs: Double, answering: Boolean = false): Heard<R>? {
        if (!gate.offer(sender, data, now)) return null
        return take(listOf(sender to data), now, wallMs, answering)
    }

    fun drain(now: Long, wallMs: Double, answering: Boolean = false): Heard<R>? {
        val due = gate.drain(now)
        if (due.isEmpty()) return null
        return take(due, now, wallMs, answering)
    }

    fun settle(now: Long): Heard<R>? = if (frames.settle(now)) heard(renewed = false, answering = false) else null

    fun end(): Heard<R>? {
        gate.clear()
        frames.clear()
        return heard(renewed = false, answering = false)
    }

    private fun take(messages: List<Pair<R, String>>, now: Long, wallMs: Double, answering: Boolean): Heard<R> {
        var renewed = false
        for ((sender, data) in messages) {
            val message = PageMediaMessage.parse(data) ?: continue
            frames.heard(message, sender, now, wallMs)
            if (message is PageMediaMessage.Report && frames.best()?.reply == sender) renewed = true
        }
        return heard(renewed, answering)
    }

    private fun heard(renewed: Boolean, answering: Boolean): Heard<R> {
        val frame = frames.best()
        val next = frame?.let { it.report to it.startedWallMs }
        val publish = (next != sent && (next != null || sent != null)) || (answering && next != null)
        sent = next
        return Heard(publish, renewed && frame != null, frame)
    }
}
