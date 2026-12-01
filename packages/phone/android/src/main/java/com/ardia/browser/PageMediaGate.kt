package com.ardia.browser

class PageMediaGate<R : Any>(
    private val intervalMs: Long = INTERVAL_MS,
    private val senders: Int = PageMediaFrames.KNOWN_FRAMES,
    private val turnsPerSender: Int = TURNS_PER_SENDER,
) {
    private val waiting = LinkedHashMap<R, ArrayDeque<String>>()
    private var lastPass = Long.MIN_VALUE / 2

    val drainAt: Long? get() = if (waiting.isEmpty()) null else lastPass + intervalMs

    fun offer(sender: R, data: String, now: Long): Boolean {
        if (waiting.isEmpty() && now - lastPass >= intervalMs) {
            lastPass = now
            return true
        }
        val queue = waiting[sender] ?: if (waiting.size >= senders) return false else ArrayDeque<String>().also { waiting[sender] = it }
        val last = queue.lastOrNull()
        if (last != null && stateOf(last) == stateOf(data)) queue.removeLast()
        else if (queue.size >= turnsPerSender) queue.removeFirst()
        queue.addLast(data)
        return false
    }

    fun drain(now: Long): List<Pair<R, String>> {
        if (waiting.isEmpty() || now < lastPass + intervalMs) return emptyList()
        lastPass = now
        val due = waiting.flatMap { (sender, queue) -> queue.map { sender to it } }
        waiting.clear()
        return due
    }

    fun clear() {
        waiting.clear()
    }

    companion object {
        const val INTERVAL_MS = 100L
        const val TURNS_PER_SENDER = 4
        private val STATE = Regex("\"(?:state|type)\":\"([a-z]{1,16})\"")

        fun stateOf(data: String): String = STATE.findAll(data).joinToString(" ") { it.groupValues[1] }
    }
}
