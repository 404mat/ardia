package com.ardia.phone

import android.app.Activity
import android.view.View
import android.widget.FrameLayout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class FrostHoldTest {
    private val fill = 0xFF223344.toInt()

    @Test
    fun aHeldSourceDrawsItsFillUntilItsNamedCoverHidesAndNothingWithoutAFill() {
        assertNull(FrostHold.held(null, null))
        assertNull(FrostHold.held(null, true))
        assertEquals(fill, FrostHold.held(fill, null))
        assertEquals(fill, FrostHold.held(fill, true))
        assertNull(FrostHold.held(fill, false))
    }

    @Test
    fun aNamedCoverThatHasNotAppearedYetKeepsTheHoldForAWhileButOneThatHidOrNeverCameDoesNot() {
        assertTrue("shown", FrostHold.coverHolds(shown = true, seen = true, waitedMs = 5_000))
        assertTrue("not mounted yet", FrostHold.coverHolds(shown = false, seen = false, waitedMs = 90))
        assertFalse("seen, then hidden by the hand-over", FrostHold.coverHolds(shown = false, seen = true, waitedMs = 90))
        assertFalse("never came", FrostHold.coverHolds(shown = false, seen = false, waitedMs = FrostHold.COVER_WAIT_MS))
    }

    @Test
    fun aSourceStaysHeldFromTheMomentItsCoverIsNamedUntilThatCoverHasShownAndHidden() {
        val activity = Robolectric.buildActivity(Activity::class.java).setup().visible().get()
        val unsafe = Class.forName("sun.misc.Unsafe").getDeclaredField("theUnsafe").apply { isAccessible = true }.get(null)
        val app = unsafe.javaClass.getMethod("allocateInstance", Class::class.java).invoke(unsafe, expo.modules.kotlin.AppContext::class.java) as expo.modules.kotlin.AppContext
        com.facebook.react.internal.featureflags.ReactNativeFeatureFlagsForTests.setUp()
        val root = FrameLayout(activity)
        activity.setContentView(root)
        val source = FrostSourceView(activity, app)
        root.addView(source)
        var clock = 1_000L
        source.now = { clock }
        val cover = View(activity)
        source.findCover = { name -> cover.takeIf { name == "cover" && it.isAttachedToWindow } }
        source.heldFill = fill
        assertEquals("held before any cover is named", fill, source.heldNow())
        source.heldUntil = "cover"
        clock += 90
        assertEquals("the named cover isn't mounted yet: still held", fill, source.heldNow())
        root.addView(cover, 100, 100)
        assertEquals("the cover shows: held", fill, source.heldNow())
        cover.visibility = View.INVISIBLE
        assertNull("the cover hid: released", source.heldNow())
        source.heldUntil = "other"
        clock += FrostHold.COVER_WAIT_MS
        assertNull("a cover that never comes releases after the wait", source.heldNow())
    }

    @Test
    fun aCoverCountsAsShownOnlyWhileItIsAttachedAndVisible() {
        val activity = Robolectric.buildActivity(Activity::class.java).setup().visible().get()
        val cover = View(activity)
        assertFalse("no view", FrostHold.coverShown(null))
        assertFalse("not attached", FrostHold.coverShown(cover))
        activity.setContentView(FrameLayout(activity).apply { addView(cover, 100, 100) })
        assertTrue(FrostHold.coverShown(cover))
        cover.visibility = View.INVISIBLE
        assertFalse("the hand-over hid it", FrostHold.coverShown(cover))
    }
}
