package com.ardia.browser

class PageMediaAway<R : Any>(private val frames: PageMediaFrames<R>) {
    enum class Outcome(val wire: String) {
        PlayingInBackground("playingInBackground"),
        ResumeRefused("resumeRefused"),
        PausedOnLeaving("pausedOnLeaving"),
        AnswerLate("answerLate"),
        DepartureUndone("departureUndone"),
        DepartureUndoRefused("departureUndoRefused"),
    }

    data class Step<R>(val orders: List<PageMediaFrames.Order<R>> = emptyList(), val outcomes: List<Outcome> = emptyList())

    private class Asked(val owner: Any, val token: String)

    private var away = false
    private var departure = 0
    private val asked = LinkedHashMap<Int, Asked>()
    private val unconfirmed = LinkedHashSet<Pair<R, String>>()
    private var answersDueAt: Long? = null
    private var pausedCounted = 0
    private var lateCounted = 0
    private var undoneCounted = 0
    private var undoRefusedCounted = 0
    private var nextAsk = 0

    val dueAt: Long? get() = answersDueAt

    val isAway: Boolean get() = away

    fun leave(generation: Int, keepsPlaying: Boolean, spares: (R) -> Int, now: Long, clock: Long): Step<R> {
        away = true
        departure = generation
        asked.clear()
        unconfirmed.clear()
        answersDueAt = null
        if (keepsPlaying) return Step(frames.playingFrames.map { (owner, token) -> frames.leaveOrder(owner, token, clock) })
        val orders = frames.knownFrames.map { (owner, token) ->
            nextAsk = if (nextAsk >= Int.MAX_VALUE - 1) 1 else nextAsk + 1
            asked[nextAsk] = Asked(owner, token)
            unconfirmed += owner to token
            frames.departOrder(owner, token, generation, spares(owner), nextAsk, clock)
        }
        if (orders.isNotEmpty()) answersDueAt = now + ANSWER_LIMIT_MS
        return Step(orders)
    }

    fun answered(owner: R, answer: PageMediaMessage.Answer): Step<R> {
        val pending = asked[answer.asked] ?: return Step()
        if (pending.owner != owner || pending.token != answer.token) return Step()
        asked.remove(answer.asked)
        if (!away) return Step()
        unconfirmed -= owner to answer.token
        if (asked.isEmpty()) answersDueAt = null
        if (answer.value <= 0 || pausedCounted == departure) return Step()
        pausedCounted = departure
        return Step(outcomes = listOf(Outcome.PausedOnLeaving))
    }

    fun answersDue(now: Long): Step<R> {
        val due = answersDueAt ?: return Step()
        if (now < due) return Step()
        answersDueAt = null
        val overdue = asked.isNotEmpty()
        asked.clear()
        if (!away || !overdue || lateCounted == departure) return Step()
        lateCounted = departure
        return Step(outcomes = listOf(Outcome.AnswerLate))
    }

    fun returned(clock: Long): Step<R> {
        if (!away) return Step()
        away = false
        asked.clear()
        answersDueAt = null
        val undo = unconfirmed.toList()
        unconfirmed.clear()
        val reporting = frames.knownFrames.filter { it !in undo }
        val orders = reporting.map { (owner, token) -> frames.returnedOrder(owner, token, 0, clock) } +
            undo.map { (owner, token) -> frames.returnedOrder(owner, token, departure, clock) }
        return Step(orders)
    }

    fun heard(owner: R, message: PageMediaMessage, keepsPlaying: Boolean, clock: Long): Step<R> = when (message) {
        is PageMediaMessage.Left -> Step(outcomes = if (message.outcome == PageMediaLeaveOutcome.Refused) listOf(Outcome.ResumeRefused) else emptyList())
        is PageMediaMessage.Undone -> undone(message)
        is PageMediaMessage.Hello -> Step(listOf(frames.syncOrder(owner, message.token, clock)) + catchUp(owner, message.token, message.keepsPlaying, keepsPlaying, clock))
        is PageMediaMessage.Report -> Step(catchUp(owner, message.token, message.keepsPlaying, keepsPlaying, clock))
        else -> Step()
    }

    fun settingChanged(keepsPlaying: Boolean, clock: Long): Step<R> =
        Step(frames.knownFrames.map { (owner, token) -> frames.keepPlayingOrder(owner, token, keepsPlaying, clock) })

    private fun catchUp(owner: R, token: String, reported: Boolean?, keepsPlaying: Boolean, clock: Long): List<PageMediaFrames.Order<R>> =
        if (reported == null || reported == keepsPlaying) emptyList() else listOf(frames.keepPlayingOrder(owner, token, keepsPlaying, clock))

    private fun undone(message: PageMediaMessage.Undone): Step<R> {
        val outcomes = ArrayList<Outcome>()
        if (message.resumed > 0 && message.generation > undoneCounted) {
            undoneCounted = message.generation
            outcomes += Outcome.DepartureUndone
        }
        if (message.refused > 0 && message.generation > undoRefusedCounted) {
            undoRefusedCounted = message.generation
            outcomes += Outcome.DepartureUndoRefused
        }
        return Step(outcomes = outcomes)
    }

    fun forget() {
        away = false
        asked.clear()
        unconfirmed.clear()
        answersDueAt = null
    }

    companion object {
        const val ANSWER_LIMIT_MS = 500L
    }
}
