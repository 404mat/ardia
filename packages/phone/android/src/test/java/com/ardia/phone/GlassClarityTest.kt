package com.ardia.phone

import androidx.compose.ui.graphics.toArgb
import com.ardia.design.FrostedStyle
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class GlassClarityTest {
    private val steps = (0..40).map { it / 40f }
    private val schemes = listOf(false, true)
    private val backdrops = listOf(0xFFFFFFFF.toInt(), 0xFF000000.toInt(), 0xFF808080.toInt(), 0xFF7A0010.toInt(), 0xFFFFE600.toInt(), 0xFF00C8FF.toInt(), 0xFFFF2D55.toInt())

    private fun plateAt(at: Float, dark: Boolean, page: Int): Int {
        val style = GlassClarity.style(FrostedStyle.glass, at, dark)
        val backdrop = GlassReadability.saturated(page, style.saturation)
        return GlassReadability.plate(style.tint.resolve(dark).toArgb(), backdrop, dark, GlassReadability.steady(dark), GlassClarity.look(at, dark).dim)
    }

    private fun lum(colour: Int): Double = GlassReadability.luminanceOf(colour)

    private fun grey(level: Double): Int {
        val value = (level * 255).roundToInt().coerceIn(0, 255)
        return (0xFF shl 24) or (value shl 16) or (value shl 8) or value
    }

    private fun blurredStripes(strokeDp: Float, blurDp: Float, density: Float): Pair<Double, Double> {
        val sigma = (0.57735 * blurDp * density + 0.5) / density
        val period = strokeDp * 2.0
        val step = 0.02
        val reach = (sigma * 4 / step).toInt()
        val weights = DoubleArray(reach * 2 + 1) { exp(-((it - reach) * step).pow(2) / (2 * sigma * sigma)) }
        val total = weights.sum()
        var darkest = 1.0
        var lightest = 0.0
        val samples = 40
        for (sample in 0 until samples) {
            val x = sample * period / samples
            var sum = 0.0
            for (index in weights.indices) {
                val at = ((x + (index - reach) * step) % period + period) % period
                if (at >= strokeDp) sum += weights[index]
            }
            val value = sum / total
            darkest = min(darkest, value)
            lightest = max(lightest, value)
        }
        return darkest to lightest
    }

    private fun hue(colour: Int): Float {
        val hsv = FloatArray(3)
        android.graphics.Color.colorToHSV(colour, hsv)
        return hsv[0]
    }

    private fun hueGap(one: Float, other: Float): Float {
        val gap = abs(one - other) % 360f
        return min(gap, 360f - gap)
    }

    private fun chroma(colour: Int): Float {
        val hsv = FloatArray(3)
        android.graphics.Color.colorToHSV(colour, hsv)
        return hsv[1]
    }

    private fun ink(dark: Boolean) = if (dark) GlassReadability.lightInk else GlassReadability.darkInk

    private fun assertReads(plate: Int, dark: Boolean, what: String) {
        val red = ((plate shr 16) and 0xFF) / 255.0
        val green = ((plate shr 8) and 0xFF) / 255.0
        val blue = (plate and 0xFF) / 255.0
        val contrast = GlassReadability.reads(ink(dark), red, green, blue)
        assertTrue("$what reads $contrast", contrast >= GlassReadability.READABLE_CONTRAST)
    }

    @Test
    fun theStandardClarityIsTodaysGlassExactly() {
        for (dark in schemes) {
            assertSame(FrostedStyle.glass, GlassClarity.style(FrostedStyle.glass, GlassClarity.STANDARD, dark))
            val look = GlassClarity.look(GlassClarity.STANDARD, dark)
            assertEquals(FrostedStyle.glass.blurRadius.value, look.blurDp, 0f)
            assertEquals(FrostedStyle.glass.tint.resolve(dark).alpha, look.veilAlpha, 0f)
            assertEquals(1f, look.dim, 0f)
        }
    }

    @Test
    fun aMissingOrBrokenValueIsTheStandardAndTheRestIsClamped() {
        assertEquals(GlassClarity.STANDARD, GlassClarity.of(null), 0f)
        assertEquals(GlassClarity.STANDARD, GlassClarity.of(Float.NaN), 0f)
        assertEquals(0f, GlassClarity.of(-3f), 0f)
        assertEquals(1f, GlassClarity.of(7f), 0f)
        assertEquals(0f, GlassClarity.of(Float.NEGATIVE_INFINITY), 0f)
        assertEquals(1f, GlassClarity.of(Float.POSITIVE_INFINITY), 0f)
        assertEquals(0.3f, GlassClarity.of(0.3f), 0f)
        for (dark in schemes) {
            assertEquals(GlassClarity.look(0f, dark), GlassClarity.look(-1f, dark))
            assertEquals(GlassClarity.look(1f, dark), GlassClarity.look(2f, dark))
            assertEquals(GlassClarity.look(0.5f, dark), GlassClarity.look(Float.NaN, dark))
        }
    }

    @Test
    fun theEndsAreTheRangesEnds() {
        for (dark in schemes) {
            val range = if (dark) GlassClarity.dark else GlassClarity.light
            val standard = GlassClarity.look(0.5f, dark)
            val frosted = GlassClarity.look(0f, dark)
            val clear = GlassClarity.look(1f, dark)
            assertEquals(range.frosted.blurDp, frosted.blurDp, 0f)
            assertEquals(maxOf(range.frosted.veilAlpha, standard.veilAlpha), frosted.veilAlpha, 0f)
            assertEquals(range.frosted.dim, frosted.dim, 0f)
            assertEquals(range.clear, clear)
        }
    }

    @Test
    fun clearerAlwaysMeansLessBlurLessVeilAndLessDimming() {
        for (dark in schemes) {
            var before = GlassClarity.look(0f, dark)
            for (at in steps.drop(1)) {
                val now = GlassClarity.look(at, dark)
                assertTrue("blur at $at dark $dark", now.blurDp <= before.blurDp)
                assertTrue("veil at $at dark $dark", now.veilAlpha <= before.veilAlpha + 1e-6f)
                assertTrue("dim at $at dark $dark", now.dim >= before.dim - 1e-6f)
                before = now
            }
            assertTrue(GlassClarity.look(0f, dark).blurDp > GlassClarity.look(0.5f, dark).blurDp)
            assertTrue(GlassClarity.look(1f, dark).blurDp < GlassClarity.look(0.5f, dark).blurDp)
            assertTrue(GlassClarity.look(1f, dark).veilAlpha < GlassClarity.look(0.5f, dark).veilAlpha)
        }
    }

    @Test
    fun theMappingHasNoJumps() {
        for (dark in schemes) for (index in 1 until steps.size) {
            val one = GlassClarity.look(steps[index - 1], dark)
            val other = GlassClarity.look(steps[index], dark)
            assertTrue("blur jumps at ${steps[index]} dark $dark", kotlin.math.abs(one.blurDp - other.blurDp) <= 1.5f)
            assertTrue("veil jumps at ${steps[index]} dark $dark", kotlin.math.abs(one.veilAlpha - other.veilAlpha) <= 0.04f)
            assertTrue("dim jumps at ${steps[index]} dark $dark", kotlin.math.abs(one.dim - other.dim) <= 0.04f)
        }
        for (dark in schemes) {
            val below = GlassClarity.look(0.4999f, dark)
            val above = GlassClarity.look(0.5001f, dark)
            val middle = GlassClarity.look(0.5f, dark)
            assertEquals(middle.blurDp, below.blurDp, GlassClarity.BLUR_STEP_DP)
            assertEquals(middle.blurDp, above.blurDp, GlassClarity.BLUR_STEP_DP)
            assertEquals(middle.veilAlpha, below.veilAlpha, 0.001f)
            assertEquals(middle.veilAlpha, above.veilAlpha, 0.001f)
        }
    }

    @Test
    fun blurMovesInHalfDpStepsSoADragReusesStrips() {
        for (dark in schemes) for (at in steps) {
            val blur = GlassClarity.look(at, dark).blurDp
            assertEquals("blur $blur at $at", 0f, blur % GlassClarity.BLUR_STEP_DP, 0f)
        }
    }

    @Test
    fun darkStopsSoonerAtClearThanLight() {
        val light = GlassClarity.look(1f, dark = false)
        val dark = GlassClarity.look(1f, dark = true)
        assertTrue(dark.blurDp > light.blurDp)
        val lightShare = light.blurDp / GlassClarity.look(0.5f, dark = false).blurDp
        val darkShare = dark.blurDp / GlassClarity.look(0.5f, dark = true).blurDp
        assertTrue("dark keeps $darkShare of its blur, light $lightShare", darkShare > lightShare)
    }

    @Test
    fun darkFrostedDimsInsteadOfAddingGrey() {
        val frosted = GlassClarity.look(0f, dark = true)
        val standard = GlassClarity.look(0.5f, dark = true)
        assertTrue(frosted.dim < 1f)
        assertTrue(frosted.veilAlpha <= standard.veilAlpha)
        for (at in steps) assertEquals(1f, GlassClarity.look(at, dark = false).dim, 0f)
        val limit = GlassReadability.steady(true)
        for (page in listOf(0xFFFFFFFF.toInt(), 0xFFFFE600.toInt(), 0xFF00C8FF.toInt())) {
            val frostedPlate = plateAt(0f, true, page)
            val standardPlate = plateAt(0.5f, true, page)
            assertTrue("frosted dims a bright page visibly: ${lum(frostedPlate)} vs ${lum(standardPlate)}", lum(frostedPlate) < lum(standardPlate) * 0.5)
            assertTrue(lum(standardPlate) <= limit.ceiling + 0.002)
        }
    }

    @Test
    fun darkKeepsTheHueOfSaturatedPagesAtEveryClarity() {
        val pages = listOf("red" to 0xFFE01E28.toInt(), "yellow" to 0xFFFADC14.toInt(), "green" to 0xFF28C846.toInt(), "pink" to 0xFFFF2D55.toInt(), "blue" to 0xFF1E5AF0.toInt())
        for ((name, page) in pages) for (at in steps) {
            val style = GlassClarity.style(FrostedStyle.glass, at, true)
            val wanted = hue(GlassReadability.saturated(page, style.saturation))
            val shown = plateAt(at, true, page)
            assertTrue("$name at $at keeps its hue: ${hue(shown)} vs $wanted (#${Integer.toHexString(shown)})", hueGap(hue(shown), wanted) <= 4f)
            assertTrue("$name at $at keeps its colour: ${chroma(shown)}", chroma(shown) >= 0.7f * chroma(GlassReadability.saturated(page, style.saturation)))
        }
    }

    @Test
    fun theDarkVeilWithoutAShaderDimsInsteadOfGreying() {
        for (at in steps) {
            val tint = GlassClarity.style(FrostedStyle.glass, at, true).tint.resolve(true).toArgb()
            val veil = GlassReadability.veil(tint, true)
            for (page in listOf(0xFFE01E28.toInt(), 0xFFFADC14.toInt(), 0xFF28C846.toInt())) {
                val shown = GlassReadability.over(veil, page)
                val today = GlassReadability.over(tint, page)
                assertTrue("veil at $at over #${Integer.toHexString(page)}: ${hue(shown)} vs ${hue(today)}", hueGap(hue(shown), hue(today)) <= 4f)
                assertTrue(GlassReadability.luminanceOf(GlassReadability.over(veil, 0xFFFFFFFF.toInt())) <= GlassReadability.ceiling + 0.002)
            }
        }
    }

    @Test
    fun lightFrostedIsDenserAndClearIsThinnerButStillFrosted() {
        val frosted = GlassClarity.look(0f, dark = false)
        val clear = GlassClarity.look(1f, dark = false)
        val standard = GlassClarity.look(0.5f, dark = false)
        assertTrue(frosted.blurDp > standard.blurDp && frosted.veilAlpha > standard.veilAlpha)
        assertTrue(clear.blurDp < standard.blurDp && clear.veilAlpha < standard.veilAlpha)
        assertTrue("clear keeps at least 8 dp of blur", clear.blurDp >= 8f)
        assertTrue("and a 0.26 veil", clear.veilAlpha >= 0.26f - 1e-6f)
        assertTrue("dark clear keeps at least 9 dp", GlassClarity.look(1f, dark = true).blurDp >= 9f)
        for (dark in schemes) for (at in steps) assertTrue(GlassClarity.look(at, dark).blurDp >= GlassClarity.look(1f, dark).blurDp)
    }

    @Test
    fun saturationIsTodaysUpToTheStandardThenFallsToClear() {
        for (dark in schemes) {
            for (at in steps.filter { it <= 0.5f }) assertEquals(FrostedStyle.glass.saturation, GlassClarity.look(at, dark).saturation, 0f)
            assertEquals(GlassClarity.CLEAR_SATURATION, GlassClarity.look(1f, dark).saturation, 1e-6f)
            assertEquals((FrostedStyle.glass.saturation + GlassClarity.CLEAR_SATURATION) / 2, GlassClarity.look(0.75f, dark).saturation, 1e-5f)
            var before = GlassClarity.look(0.5f, dark).saturation
            for (at in steps.filter { it > 0.5f }) {
                val now = GlassClarity.look(at, dark).saturation
                assertTrue(now < before)
                before = now
            }
            assertEquals(GlassClarity.look(0.9f, dark).saturation, GlassClarity.style(FrostedStyle.glass, 0.9f, dark).saturation, 0f)
        }
    }

    @Test
    fun theRimEdgeAndFallbackStayWhateverTheClarity() {
        for (dark in schemes) for (at in steps) {
            val style = GlassClarity.style(FrostedStyle.glass, at, dark)
            assertEquals(FrostedStyle.glass.edge, style.edge)
            assertEquals(FrostedStyle.glass.edgeWidth, style.edgeWidth)
            assertEquals(FrostedStyle.glass.fallback, style.fallback)
            assertEquals(FrostedStyle.glass.tint.resolve(!dark), style.tint.resolve(!dark))
        }
    }

    @Test
    fun theReadabilityFloorHoldsAtEveryClarity() {
        for (dark in schemes) for (at in steps) {
            val style = GlassClarity.style(FrostedStyle.glass, at, dark)
            val tint = style.tint.resolve(dark).toArgb()
            val dim = GlassClarity.look(at, dark).dim
            val limit = GlassReadability.steady(dark)
            val veil = GlassReadability.dimmed(GlassReadability.veil(tint, dark), dim)
            for (backdrop in backdrops) {
                val where = "clarity $at dark $dark over #${Integer.toHexString(backdrop)}"
                assertReads(plateAt(at, dark, backdrop), dark, "live plate $where")
                assertReads(GlassReadability.over(veil, backdrop), dark, "veil without a shader $where")
                assertReads(GlassReadability.dimmed(GlassReadability.plateFill(GlassReadability.lifted(tint, backdrop, dark, limit.ceiling), dark, limit), dim), dark, "held plate $where")
                assertReads(GlassReadability.dimmed(GlassReadability.readable(FrostTint.shaded(backdrop, style.saturation, tint, dark), limit), dim), dark, "tinted plate $where")
            }
        }
    }

    @Test
    fun pageTextUnderTheGlassStaysReadableAndBlurredAwayAtEveryClarity() {
        val density = 2.75f
        for (dark in schemes) for (at in steps) {
            val look = GlassClarity.look(at, dark)
            for (stroke in listOf(0.75f, 1f, 1.5f, 2f, 3f, 4f)) {
                val (darkest, lightest) = blurredStripes(stroke, look.blurDp, density)
                val where = "clarity $at dark $dark, ${stroke} dp text under ${look.blurDp} dp blur"
                val one = plateAt(at, dark, grey(darkest))
                val other = plateAt(at, dark, grey(lightest))
                assertReads(one, dark, "darkest stripe $where")
                assertReads(other, dark, "lightest stripe $where")
                val ghost = GlassReadability.contrast(lum(one), lum(other))
                assertTrue("the text shows through at $ghost: $where", ghost <= 1.05)
            }
        }
        val (darkest, lightest) = blurredStripes(3f, 3f, density)
        assertTrue("the stripe model sees a 3 dp headline through 3 dp of blur", lightest - darkest > 0.1)
    }

    @Test
    fun theVeilIsOnlyRaisedToTheFloorNeverPastIt() {
        for (dark in schemes) for (at in steps) {
            val tint = GlassClarity.style(FrostedStyle.glass, at, dark).tint.resolve(dark).toArgb()
            val veil = GlassReadability.veil(tint, dark)
            assertTrue(GlassReadability.veilFits(veil, dark))
            if (GlassReadability.veilFits(tint, dark)) assertEquals(tint, veil)
            else assertTrue((veil ushr 24) >= (tint ushr 24))
        }
    }

    @Test
    fun solidClassicAndPrivateGlassKeepTheStandard() {
        for (at in steps) {
            assertEquals(GlassClarity.STANDARD, GlassClarity.shown(at, solid = true, privately = false), 0f)
            assertEquals(GlassClarity.STANDARD, GlassClarity.shown(at, solid = false, privately = true), 0f)
            assertEquals(GlassClarity.of(at), GlassClarity.shown(at, solid = false, privately = false), 0f)
        }
    }

    @Test
    fun theStyleIsMadeOncePerChange() {
        val styles = ClarityStyles()
        val one = styles.of(FrostedStyle.glass, 0.2f, false)
        assertSame(one, styles.of(FrostedStyle.glass, 0.2f, false))
        val other = styles.of(FrostedStyle.glass, 0.8f, false)
        assertTrue(one != other)
        assertSame(FrostedStyle.glass, styles.of(FrostedStyle.glass, 0.5f, true))
    }
}
