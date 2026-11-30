package com.ardia.phone

import android.app.Activity
import android.os.Looper
import expo.modules.kotlin.AppContext
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class CompletingFieldParkingTest {
    private val activity: Activity = Robolectric.buildActivity(Activity::class.java).setup().get()

    private val appContext: AppContext = run {
        val unsafe = Class.forName("sun.misc.Unsafe").getDeclaredField("theUnsafe").apply { isAccessible = true }.get(null)
        unsafe.javaClass.getMethod("allocateInstance", Class::class.java).invoke(unsafe, AppContext::class.java) as AppContext
    }

    private fun shownField(): CompletingFieldView {
        val view = CompletingFieldView(activity, appContext)
        activity.setContentView(view)
        return view
    }

    private fun CompletingFieldView.update(parked: Boolean, reveal: Int) {
        parkedProp = parked
        revealFocusProp = reveal
        propsUpdated()
        shadowOf(Looper.getMainLooper()).idle()
    }

    private val CompletingFieldView.editorAttached: Boolean get() = childCount == 1 && getChildAt(0).isAttachedToWindow

    @Test
    fun aParkedFieldHoldsNoEditorOnTheWindowUntilItsRevealAndParksAgainWhenTheRevealIsWithdrawn() {
        val view = shownField()
        assertEquals(true, view.editorAttached)
        view.update(parked = true, reveal = 0)
        assertEquals(false, view.editorAttached)
        view.update(parked = true, reveal = 1)
        assertEquals(true, view.editorAttached)
        view.update(parked = true, reveal = 0)
        assertEquals(false, view.editorAttached)
        view.update(parked = false, reveal = 0)
        assertEquals(true, view.editorAttached)
    }

    @Test
    fun aFocusCallAttachesAParkedFieldAndLosingFocusParksItAgain() {
        val view = shownField()
        view.update(parked = true, reveal = 0)
        view.focusField()
        assertEquals(true, view.editorAttached)
        view.blurField()
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(false, view.editorAttached)
    }
}
