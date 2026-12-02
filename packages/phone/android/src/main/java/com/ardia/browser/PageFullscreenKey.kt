package com.ardia.browser

import android.os.SystemClock
import android.view.KeyEvent
import android.view.View

internal object PageFullscreenKey {
    fun press(view: View): Boolean {
        if (!view.isAttachedToWindow) return false
        view.requestFocus()
        val down = SystemClock.uptimeMillis()
        view.dispatchKeyEvent(KeyEvent(down, down, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_F24, 0))
        view.dispatchKeyEvent(KeyEvent(down, SystemClock.uptimeMillis(), KeyEvent.ACTION_UP, KeyEvent.KEYCODE_F24, 0))
        return true
    }
}
