package com.ardia.browser

import org.junit.Assert.assertEquals
import org.junit.Test

class ToneRouteTest {
    @Test
    fun aPageOnScreenIsReadFromTheWindowNeverDrawnAgain() {
        assertEquals(CaptureRoute.WindowCopy, ToneRoute.of(windowCopyTrustworthy = true))
    }

    @Test
    fun aPageTheWindowCannotShowIsDrawn() {
        assertEquals(CaptureRoute.ViewDraw, ToneRoute.of(windowCopyTrustworthy = false))
    }
}
