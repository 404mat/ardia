package com.ardia.phone

import android.content.Context
import android.view.View
import expo.modules.kotlin.AppContext
import expo.modules.kotlin.views.ExpoView

internal object ParkedAway {
    fun isAway(left: Float, top: Float, width: Int, height: Int, translationX: Float, translationY: Float, parentWidth: Int, parentHeight: Int): Boolean {
        if (parentWidth <= 0 || parentHeight <= 0 || width <= 0 || height <= 0) return false
        val x = left + translationX
        val y = top + translationY
        return x >= parentWidth || x + width <= 0f || y >= parentHeight || y + height <= 0f
    }
}

class DeckParkView(context: Context, appContext: AppContext) : ExpoView(context, appContext) {
    override fun setTranslationX(translationX: Float) {
        super.setTranslationX(translationX)
        followPlace()
    }

    override fun setTranslationY(translationY: Float) {
        super.setTranslationY(translationY)
        followPlace()
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        super.onLayout(changed, l, t, r, b)
        followPlace()
    }

    private fun followPlace() {
        val host = parent as? View ?: return
        val away = ParkedAway.isAway(left.toFloat(), top.toFloat(), width, height, translationX, translationY, host.width, host.height)
        val next = if (away) View.INVISIBLE else View.VISIBLE
        if (visibility != next) visibility = next
    }
}
