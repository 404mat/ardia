package com.ardia.phone

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GlassEdgeTest {
    @Test
    fun theEdgeStrokeSitsWhollyInsideTheViewSoItsBoundsNeverCutItsOuterHalf() {
        for (width in listOf(0.5f, 1f, 1.5f, 2.75f)) {
            val outerEdge = GlassEdge.inset(width) - width / 2f
            assertTrue("a $width px stroke starts inside the view", outerEdge >= 0f)
            assertEquals("and touches its bounds, so the plate keeps its full size", 0f, outerEdge, 0f)
        }
    }

    @Test
    fun theInsetCornerFollowsTheOutlineAndASquareCornerStaysSquare() {
        assertEquals(64f, GlassEdge.radius(64.75f, 1.5f), 0f)
        assertEquals(0f, GlassEdge.radius(0f, 2f), 0f)
    }
}
