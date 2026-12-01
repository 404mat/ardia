package com.ardia.browser

class PageMediaGate<R : Any>(
    private val intervalMs: Long = INTERVAL_MS,
    private val senders: Int = PageMediaFrames.KNOWN_FRAMES,
    private val holdsMedia: (R) -> Boolean = { false },
) {
    data class Arrival<R>(val sender: R, val data: String, val at: Long)

    private val waiting = LinkedHashMap<R, Arrival<R>>()
    private var lastPass = Long.MIN_VALUE / 2

    val drainAt: Long? get() = if (waiting.isEmpty()) null else lastPass + intervalMs

    fun offer(sender: R, data: String, now: Long): Boolean {
        if (waiting.isEmpty() && now - lastPass >= intervalMs) {
            lastPass = now
            return true
        }
        if (waiting.remove(sender) == null && waiting.size >= senders) {
            val idle = waiting.keys.firstOrNull { !holdsMedia(it) } ?: return false
            waiting.remove(idle)
        }
        waiting[sender] = Arrival(sender, data, now)
        return false
    }

    fun drain(now: Long): List<Arrival<R>> {
        if (now < lastPass + intervalMs) return emptyList()
        return takeAll(now)
    }

    fun takeAll(now: Long): List<Arrival<R>> {
        if (waiting.isEmpty()) return emptyList()
        lastPass = now
        val arrived = waiting.values.toList()
        waiting.clear()
        return arrived
    }

    fun clear() {
        waiting.clear()
    }

    companion object {
        const val INTERVAL_MS = 100L
        const val TAKES_PER_SECOND = (1_000 / INTERVAL_MS).toInt()
    }
}
