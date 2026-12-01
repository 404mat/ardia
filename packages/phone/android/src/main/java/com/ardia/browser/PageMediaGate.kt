package com.ardia.browser

class PageMediaGate<R : Any>(
    private val intervalMs: Long = INTERVAL_MS,
    private val senders: Int = PageMediaFrames.KNOWN_FRAMES,
    private val holdsMedia: (R) -> Boolean = { false },
) {
    data class Waiting<R>(val sender: R, val data: String, val at: Long)

    private val waiting = LinkedHashMap<R, Waiting<R>>()
    private var lastPass = Long.MIN_VALUE / 2

    val drainAt: Long? get() = if (waiting.isEmpty()) null else lastPass + intervalMs

    fun offer(sender: R, data: String, now: Long): Boolean {
        if (waiting.isEmpty() && now - lastPass >= intervalMs) {
            lastPass = now
            return true
        }
        val earlier = waiting[sender]
        if (earlier == null && waiting.size >= senders) {
            val idle = waiting.keys.firstOrNull { !holdsMedia(it) } ?: return false
            waiting.remove(idle)
        }
        waiting[sender] = Waiting(sender, data, earlier?.at ?: now)
        return false
    }

    fun drain(now: Long): List<Waiting<R>> {
        if (waiting.isEmpty() || now < lastPass + intervalMs) return emptyList()
        lastPass = now
        val due = waiting.values.sortedBy { it.at }
        waiting.clear()
        return due
    }

    fun clear() {
        waiting.clear()
    }

    companion object {
        const val INTERVAL_MS = 100L
    }
}
