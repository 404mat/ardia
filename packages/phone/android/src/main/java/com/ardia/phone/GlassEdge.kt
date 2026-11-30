package com.ardia.phone

internal object GlassEdge {
    fun inset(strokeWidth: Float): Float = strokeWidth / 2f

    fun radius(cornerRadius: Float, strokeWidth: Float): Float = (cornerRadius - inset(strokeWidth)).coerceAtLeast(0f)
}
