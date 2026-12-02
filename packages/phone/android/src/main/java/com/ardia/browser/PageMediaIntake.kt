package com.ardia.browser

class PageMediaIntake<R : Any> {
    data class Heard<R>(val publish: Boolean, val renewed: Boolean, val frame: PageMediaFrames.Frame<R>?)

    val frames = PageMediaFrames<R>()
    private val budget = PageMediaBudget<R>(frames::holds)
    private val owed = LinkedHashSet<R>()
    private var sent: Pair<PageMediaReport, Double>? = null
    private var answeredUntil = Long.MIN_VALUE

    val settleAt: Long? get() = frames.nextSettle

    fun owedAt(now: Long): Long? = owed.minOfOrNull { budget.freeAt(it, now) }

    fun answerExpected(until: Long) {
        answeredUntil = until
    }

    fun offer(sender: R, data: String, now: Long, wallMs: Double): Heard<R>? {
        if (!budget.allows(sender, now)) {
            if (frames.holds(sender)) owed += sender
            return null
        }
        val message = PageMediaMessage.parse(data) ?: return null
        frames.settle(now)
        frames.heard(message, sender, now, wallMs)
        if (message is PageMediaMessage.Report) owed -= sender
        return heard(message is PageMediaMessage.Report && frames.best()?.reply == sender, now < answeredUntil)
    }

    fun settle(now: Long): Heard<R>? = if (frames.settle(now)) heard(renewed = false, answering = false) else null

    fun owedOrders(now: Long): List<PageMediaFrames.Order<R>> {
        val due = owed.filter { budget.freeAt(it, now) <= now }
        owed -= due.toSet()
        return due.mapNotNull { frames.refreshOrder(it) }
    }

    fun end(): Heard<R> {
        frames.clear()
        owed.clear()
        return heard(renewed = false, answering = false)
    }

    private fun heard(renewed: Boolean, answering: Boolean): Heard<R> {
        val frame = frames.best()
        val next = frame?.let { it.report to it.startedWallMs }
        val publish = (next != sent && (next != null || sent != null)) || (answering && next != null)
        sent = next
        return Heard(publish, renewed && frame != null, frame)
    }
}
