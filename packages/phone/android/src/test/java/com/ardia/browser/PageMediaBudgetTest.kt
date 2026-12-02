package com.ardia.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PageMediaBudgetTest {
    private fun perSecond(times: List<Long>): Int = times.maxOfOrNull { start -> times.count { it in start until start + 1_000 } } ?: 0

    @Test
    fun aMediaFrameIsTakenAtMostItsBudgetInAnySecondAndRecoversAsTheSecondPasses() {
        val budget = PageMediaBudget<String>({ it == "player" }, perMediaFrame = 3, sharedByIdleFrames = 2)
        assertTrue(budget.allows("player", 0))
        assertTrue(budget.allows("player", 10))
        assertTrue(budget.allows("player", 20))
        assertFalse(budget.allows("player", 30))
        assertEquals(1_000L, budget.freeAt("player", 30))
        assertFalse(budget.allows("player", 999))
        assertTrue(budget.allows("player", 1_000))
        assertFalse(budget.allows("player", 1_001))
        assertTrue(budget.allows("player", 1_010))
    }

    @Test
    fun idleFramesShareOneBudgetThatNeverTouchesAMediaFrames() {
        val budget = PageMediaBudget<String>({ it == "player" }, perMediaFrame = 3, sharedByIdleFrames = 2)
        assertTrue(budget.allows("ad1", 0))
        assertTrue(budget.allows("ad2", 0))
        assertFalse(budget.allows("ad3", 0))
        assertFalse(budget.allows("ad1", 1))
        assertTrue(budget.allows("player", 1))
        assertTrue(budget.allows("player", 2))
        assertTrue(budget.allows("player", 3))
    }

    @Test
    fun framesTakingAndLeavingMediaNeverRaiseTheWorstCase() {
        val holding = HashSet<String>()
        val budget = PageMediaBudget<String>({ it in holding })
        val taken = ArrayList<Long>()
        var next = 0
        for (now in 0L until 5_000L) {
            if (now % 50 == 0L) {
                holding.clear()
                repeat(PageMediaFrames.REPORTING_FRAMES) { holding += "frame${next++}" }
            }
            for (sender in holding.toList() + List(5) { "idle$it" }) if (budget.allows(sender, now)) taken += now
        }
        assertTrue("${perSecond(taken)} in a second", perSecond(taken) <= PageMediaBudget.MOST_PER_SECOND)
    }
}
