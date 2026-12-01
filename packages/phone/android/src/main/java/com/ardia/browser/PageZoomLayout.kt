package com.ardia.browser

import kotlin.math.roundToInt

data class PageZoomLayout(val usesWideViewPort: Boolean, val initialScalePercent: Int, val textZoomPercent: Int) {
    companion object {
        fun of(zoom: Double, desktopSite: Boolean, density: Float): PageZoomLayout {
            val level = PageZoom.clamp(zoom)
            if (level == 1.0 || desktopSite || !(density > 0f) || !density.isFinite()) return PageZoomLayout(true, 0, (level * 100).roundToInt())
            return PageZoomLayout(false, (level * density * 100).roundToInt(), 100)
        }
    }
}
