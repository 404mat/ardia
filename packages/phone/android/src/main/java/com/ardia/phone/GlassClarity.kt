package com.ardia.phone

import androidx.compose.ui.unit.dp
import com.ardia.design.FrostedStyle
import kotlin.math.roundToInt

internal object GlassClarity {
    const val STANDARD = 0.5f
    const val BLUR_STEP_DP = 0.5f
    const val CLEAR_SATURATION = 1.1f

    data class Look(val blurDp: Float, val veilAlpha: Float, val dim: Float, val saturation: Float)

    data class Range(val frosted: Look, val clear: Look)

    val light = Range(
        frosted = Look(blurDp = 22f, veilAlpha = 0.62f, dim = 1f, saturation = FrostedStyle.glass.saturation),
        clear = Look(blurDp = 8f, veilAlpha = 0.26f, dim = 1f, saturation = CLEAR_SATURATION),
    )
    val dark = Range(
        frosted = Look(blurDp = 20f, veilAlpha = 0.1f, dim = 0.62f, saturation = FrostedStyle.glass.saturation),
        clear = Look(blurDp = 9f, veilAlpha = 0.05f, dim = 1f, saturation = CLEAR_SATURATION),
    )

    fun of(raw: Float?): Float = if (raw == null || raw.isNaN()) STANDARD else raw.coerceIn(0f, 1f)

    fun standard(base: FrostedStyle, dark: Boolean): Look = Look(base.blurRadius.value, base.tint.resolve(dark).alpha, 1f, base.saturation)

    fun look(clarity: Float, dark: Boolean, base: FrostedStyle = FrostedStyle.glass): Look {
        val at = of(clarity)
        val middle = standard(base, dark)
        val range = if (dark) this.dark else light
        val frosted = Look(maxOf(range.frosted.blurDp, middle.blurDp), maxOf(range.frosted.veilAlpha, middle.veilAlpha), minOf(range.frosted.dim, middle.dim), middle.saturation)
        val clear = Look(minOf(range.clear.blurDp, middle.blurDp), minOf(range.clear.veilAlpha, middle.veilAlpha), maxOf(range.clear.dim, middle.dim), minOf(range.clear.saturation, middle.saturation))
        val from = if (at < STANDARD) frosted else middle
        val to = if (at < STANDARD) middle else clear
        val share = if (at < STANDARD) at / STANDARD else (at - STANDARD) / (1f - STANDARD)
        return Look(
            blurDp = stepped(mix(from.blurDp, to.blurDp, share)),
            veilAlpha = mix(from.veilAlpha, to.veilAlpha, share),
            dim = mix(from.dim, to.dim, share),
            saturation = mix(from.saturation, to.saturation, share),
        )
    }

    fun style(base: FrostedStyle, clarity: Float, dark: Boolean): FrostedStyle {
        if (of(clarity) == STANDARD) return base
        val shown = look(clarity, dark, base)
        val tint = base.tint.resolve(dark).copy(alpha = shown.veilAlpha)
        return base.copy(
            blurRadius = shown.blurDp.dp,
            saturation = shown.saturation,
            tint = if (dark) base.tint.copy(dark = tint) else base.tint.copy(light = tint),
        )
    }

    fun shown(clarity: Float, solid: Boolean, privately: Boolean): Float = if (solid || privately) STANDARD else of(clarity)

    private fun mix(from: Float, to: Float, share: Float): Float = if (share <= 0f) from else if (share >= 1f) to else from + (to - from) * share

    private fun stepped(blurDp: Float): Float = (blurDp / BLUR_STEP_DP).roundToInt() * BLUR_STEP_DP
}

internal class ClarityStyles {
    private var base: FrostedStyle? = null
    private var clarity = GlassClarity.STANDARD
    private var dark = false
    private var made: FrostedStyle? = null

    fun of(base: FrostedStyle, clarity: Float, dark: Boolean): FrostedStyle {
        val held = made
        if (held != null && base === this.base && clarity == this.clarity && dark == this.dark) return held
        this.base = base
        this.clarity = clarity
        this.dark = dark
        return GlassClarity.style(base, clarity, dark).also { made = it }
    }
}
