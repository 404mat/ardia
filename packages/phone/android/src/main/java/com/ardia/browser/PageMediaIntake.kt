package com.ardia.browser

class PageMediaIntake<R : Any> {
    data class Heard<R>(val publish: Boolean, val renewed: Boolean, val frame: PageMediaFrames.Frame<R>?)

    val frames = PageMediaFrames<R>()
    private val gate = PageMediaGate<R>(holdsMedia = frames::holds)
    private var sent: Pair<PageMediaReport, Double>? = null
    private var answeredUntil = Long.MIN_VALUE

    val drainAt: Long? get() = gate.drainAt

    val settleAt: Long? get() = frames.nextSettle

    fun answerExpected(until: Long) {
        answeredUntil = until
    }

    fun offer(sender: R, data: String, now: Long, wallMs: Double): Heard<R>? {
        if (!gate.offer(sender, data, now)) return null
        return take(listOf(PageMediaGate.Arrival(sender, data, now)), now, wallMs)
    }

    fun drain(now: Long, wallMs: Double): Heard<R>? {
        val due = gate.drain(now)
        if (due.isEmpty()) return null
        return take(due, now, wallMs)
    }

    fun settleWindow(now: Long, wallMs: Double): Heard<R>? {
        val end = frames.nextSettle ?: return null
        return if (now < end) null else catchUp(now, wallMs)
    }

    fun catchUp(now: Long, wallMs: Double): Heard<R>? {
        val arrived = gate.takeAll(now)
        if (arrived.isNotEmpty()) return take(arrived, now, wallMs)
        return if (frames.settle(now)) heard(renewed = false, answering = false) else null
    }

    fun end(): Heard<R>? {
        gate.clear()
        frames.clear()
        return heard(renewed = false, answering = false)
    }

    private fun take(arrivals: List<PageMediaGate.Arrival<R>>, now: Long, wallMs: Double): Heard<R> {
        val reported = HashSet<R>()
        for (arrival in arrivals) {
            val message = PageMediaMessage.parse(arrival.data) ?: continue
            frames.heard(message, arrival.sender, arrival.at, wallMs - (now - arrival.at))
            if (message is PageMediaMessage.Report) reported += arrival.sender
        }
        frames.settle(now)
        return heard(frames.best()?.reply in reported, arrivals.any { it.at < answeredUntil })
    }

    private fun heard(renewed: Boolean, answering: Boolean): Heard<R> {
        val frame = frames.best()
        val next = frame?.let { it.report to it.startedWallMs }
        val publish = (next != sent && (next != null || sent != null)) || (answering && next != null)
        sent = next
        return Heard(publish, renewed && frame != null, frame)
    }
}
