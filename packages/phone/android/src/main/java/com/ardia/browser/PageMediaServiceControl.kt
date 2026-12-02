package com.ardia.browser

import android.content.Context
import android.content.Intent
import android.util.Log

internal object PageMediaServiceControl {
    private const val TAG = "ArdiaMedia"

    fun run(context: Context, on: Boolean): Boolean {
        val intent = Intent(context, PageMediaSessionService::class.java)
        val result = runCatching { if (on) context.startService(intent) != null else context.stopService(intent) }
        result.exceptionOrNull()?.let { Log.w(TAG, "media service ${if (on) "start" else "stop"} refused: ${it.javaClass.simpleName}") }
        return result.getOrDefault(false)
    }
}
