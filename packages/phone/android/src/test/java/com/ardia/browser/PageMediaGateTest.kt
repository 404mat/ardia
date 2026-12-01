package com.ardia.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageMediaGateTest {
    @Test
    fun aFloodingSenderIsTakenAtMostTenTimesASecondAndItsLastMessageIsKept() {
        val gate = PageMediaGate<String>()
        var taken = 0
        var last = ""
        var now = 0L
        repeat(1_000) { index ->
            now = index.toLong()
            if (gate.offer("frame", "message $index", now)) {
                taken += 1
                last = "message $index"
            }
            gate.drainAt?.let { at -> if (now >= at) gate.drain(now).forEach { taken += 1; last = it.data } }
        }
        gate.drainAt?.let { at -> gate.drain(at).forEach { taken += 1; last = it.data } }
        assertTrue("$taken passes in a second", taken <= 11)
        assertEquals("message 999", last)
    }

    @Test
    fun aQuietSenderIsTakenAtOnceAndWaitingSendersAreBounded() {
        val gate = PageMediaGate<String>(intervalMs = 100, senders = 3, holdsMedia = { it == "a" })
        assertTrue(gate.offer("a", "first", 0))
        assertNull(gate.drainAt)
        assertFalse(gate.offer("a", "second", 10))
        assertEquals(100L, gate.drainAt)
        for (sender in listOf("b", "c", "d", "e")) gate.offer(sender, sender, 20)
        assertEquals(emptyList<PageMediaGate.Arrival<String>>(), gate.drain(99))
        assertEquals(listOf("a" to "second", "d" to "d", "e" to "e"), gate.drain(100).map { it.sender to it.data })
        assertTrue(gate.offer("a", "later", 300))
    }

    @Test
    fun aForcedTakeSpendsTheIntervalLikeAnyOther() {
        val gate = PageMediaGate<String>(intervalMs = 100)
        assertTrue(gate.offer("a", "first", 0))
        assertFalse(gate.offer("a", "second", 50))
        assertEquals(listOf("second"), gate.takeAll(60).map { it.data })
        assertFalse(gate.offer("a", "third", 110))
        assertEquals(160L, gate.drainAt)
        assertEquals(emptyList<String>(), gate.drain(159).map { it.data })
        assertEquals(listOf("third"), gate.drain(160).map { it.data })
    }
}
