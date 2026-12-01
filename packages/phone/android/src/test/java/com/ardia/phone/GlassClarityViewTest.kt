package com.ardia.phone

import android.app.Activity
import android.graphics.Color
import android.graphics.Rect
import android.graphics.RenderNode
import android.view.View
import android.widget.FrameLayout
import com.ardia.design.FrostedStyle
import expo.modules.kotlin.AppContext
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class GlassClarityViewTest {
    private val activity: Activity = Robolectric.buildActivity(Activity::class.java).setup().get()

    private val appContext: AppContext = run {
        val unsafe = Class.forName("sun.misc.Unsafe").getDeclaredField("theUnsafe").apply { isAccessible = true }.get(null)
        unsafe.javaClass.getMethod("allocateInstance", Class::class.java).invoke(unsafe, AppContext::class.java) as AppContext
    }

    @Before
    fun shadersStandIn() {
        com.facebook.react.internal.featureflags.ReactNativeFeatureFlagsForTests.setUp()
        GlassShaders.reset()
        GlassShaders.makeRim = { throw IllegalArgumentException("no rim in this test") }
        GlassShaders.makeLens = { android.graphics.RenderEffect.createOffsetEffect(0f, 0f) }
    }

    @After
    fun restore() {
        GlassShaders.reset()
        LookSwitch.forgetForTests()
    }

    private fun <T : View> T.at(left: Int, top: Int, width: Int, height: Int): T = apply { layout(left, top, left + width, top + height) }

    private fun onHardware(view: View) {
        val node = RenderNode("test")
        node.setPosition(0, 0, view.width.coerceAtLeast(1), view.height.coerceAtLeast(1))
        val canvas = node.beginRecording()
        try {
            view.draw(canvas)
        } finally {
            node.endRecording()
        }
    }

    private class Scene(val source: FrostSourceView, val glass: GlassView)

    private fun scene(): Scene {
        val root = FrameLayout(activity)
        activity.setContentView(root)
        val source = FrostSourceView(activity, appContext).apply { sourceId = "clarity-test" }
        source.addView(View(activity).apply { setBackgroundColor(Color.rgb(30, 120, 200)) })
        root.addView(source)
        val glass = GlassView(activity, appContext).apply { this.source = "clarity-test"; shape = "capsule" }
        root.addView(glass)
        root.measure(View.MeasureSpec.makeMeasureSpec(320, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(470, View.MeasureSpec.EXACTLY))
        root.at(0, 0, 320, 470)
        source.at(0, 0, 320, 470)
        source.getChildAt(0).at(0, 0, 320, 470)
        glass.at(20, 400, 280, 44)
        return Scene(source, glass)
    }

    private fun live(scene: Scene) {
        onHardware(scene.glass)
        onHardware(scene.source)
        onHardware(scene.glass)
        assertEquals(FrostPage.Path.Live, scene.glass.lastChoice?.path)
    }

    @Test
    fun theStandardClarityDrawsTodaysGlassStrip() {
        val scene = scene()
        live(scene)
        assertSame(FrostedStyle.glass, scene.glass.frostStyle(false))
        val key = scene.source.stripsHeld.single().key
        assertEquals(FrostedStyle.glass.blurRadius.value * scene.glass.resources.displayMetrics.density, key.blurPx, 0f)
    }

    @Test
    fun aClarityChangeMovesTheStripToTheNewBlurOnceAndAStillGlassDoesNotRecordAgain() {
        val scene = scene()
        live(scene)
        val density = scene.glass.resources.displayMetrics.density
        scene.glass.clarity = 0f
        live(scene)
        val frosted = scene.source.stripsHeld.single()
        assertEquals(GlassClarity.look(0f, false).blurDp * density, frosted.key.blurPx, 0f)
        val wanted = Rect()
        scene.glass.stripNeed(scene.source, wanted)
        val margin = LiquidGlassRules.marginPx(frosted.key.blurPx, scene.glass.lensReach())
        assertTrue("the frosted blur asks for its wider margin", wanted.width() >= 280 + 2 * margin.toInt() && wanted.height() >= 44 + 2 * margin.toInt())
        assertTrue("and the strip covers it", frosted.covers(FrostStrip.place(wanted, scene.source.width, scene.source.height, frosted.key.scale)))
        val records = frosted.records
        for (frame in 1..4) onHardware(scene.glass)
        assertEquals(records, frosted.records)
        scene.glass.clarity = 1f
        live(scene)
        assertEquals(GlassClarity.look(1f, false).blurDp * density, scene.source.stripsHeld.single().key.blurPx, 0f)
    }

    @Test
    fun classicReduceTransparencyAndPrivateGlassIgnoreTheClarity() {
        val glass = scene().glass
        glass.clarity = 0f
        assertTrue(glass.frostStyle(false) != FrostedStyle.glass)
        glass.privately = true
        assertSame(FrostedStyle.glass, glass.frostStyle(false))
        glass.privately = false
        glass.color = LookRules.INCOGNITO
        assertSame(FrostedStyle.glass, glass.frostStyle(true))
        glass.color = null
        glass.reduceTransparency = true
        assertSame(FrostedStyle.glass, glass.frostStyle(false))
        glass.reduceTransparency = false
        glass.surface = "classic"
        assertSame(FrostedStyle.glass, glass.frostStyle(false))
        glass.surface = "glass"
        assertTrue(glass.frostStyle(true) != FrostedStyle.glass)
    }
}
