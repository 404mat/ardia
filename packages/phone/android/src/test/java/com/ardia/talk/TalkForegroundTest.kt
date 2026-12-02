package com.ardia.talk

import org.junit.Assert.assertEquals
import org.junit.Test

class TalkForegroundTest {
    private val events = mutableListOf<String>()
    private val foreground = TalkForeground(left = { events += "left" }, came = { events += "came" })

    @Test
    fun theAppLeavesOnlyWhenItsLastActivityStops() {
        foreground.started()
        foreground.started()
        foreground.stopped()
        assertEquals(listOf("came"), events)
        foreground.stopped()
        assertEquals(listOf("came", "left"), events)
    }

    @Test
    fun anActivityThatStartedBeforeTheCountBeganStillCountsWhenItStops() {
        foreground.stopped()
        assertEquals(listOf("left"), events)
        foreground.started()
        assertEquals(listOf("left", "came"), events)
    }

    @Test
    fun aRotationThatStartsTheNewActivityBeforeStoppingTheOldOneNeverLeaves() {
        foreground.started()
        foreground.started()
        foreground.stopped()
        foreground.started()
        foreground.stopped()
        assertEquals(listOf("came"), events)
    }
}
