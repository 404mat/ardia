package com.ardia.browser

class PageMediaBudget<R : Any>(
    private val holdsMedia: (R) -> Boolean,
    private val perMediaFrame: Int = PER_MEDIA_FRAME,
    sharedByIdleFrames: Int = SHARED_BY_IDLE_FRAMES,
    private val mediaSlots: Int = PageMediaFrames.REPORTING_FRAMES,
) {
    private class Window(val limit: Int) {
        val times = ArrayDeque<Long>()

        fun allows(now: Long): Boolean {
            while (times.isNotEmpty() && now - times.first() >= WINDOW_MS) times.removeFirst()
            if (times.size >= limit) return false
            times.addLast(now)
            return true
        }

        fun quietSince(now: Long): Boolean = times.isEmpty() || now - times.last() >= WINDOW_MS

        fun freeAt(now: Long): Long = if (times.size < limit) now else maxOf(now, times.first() + WINDOW_MS)
    }

    private val slots = LinkedHashMap<R, Window>()
    private val shared = Window(sharedByIdleFrames)

    fun allows(sender: R, now: Long): Boolean = window(sender, now).allows(now)

    fun freeAt(sender: R, now: Long): Long = window(sender, now).freeAt(now)

    private fun window(sender: R, now: Long): Window {
        if (!holdsMedia(sender)) return shared
        slots[sender]?.let { return it }
        if (slots.size >= mediaSlots) {
            val cold = slots.entries.firstOrNull { !holdsMedia(it.key) && it.value.quietSince(now) }
                ?: slots.entries.firstOrNull { it.value.quietSince(now) }
                ?: return shared
            slots.remove(cold.key)
        }
        return Window(perMediaFrame).also { slots[sender] = it }
    }

    companion object {
        const val WINDOW_MS = 1_000L
        const val PER_MEDIA_FRAME = 20
        const val SHARED_BY_IDLE_FRAMES = 20
        const val MOST_PER_SECOND = PER_MEDIA_FRAME * PageMediaFrames.REPORTING_FRAMES + SHARED_BY_IDLE_FRAMES
    }
}
