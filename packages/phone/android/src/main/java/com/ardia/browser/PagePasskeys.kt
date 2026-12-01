package com.ardia.browser

import android.annotation.SuppressLint
import android.content.Context
import android.webkit.WebSettings
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewFeature

object PagePasskeys {
    private const val PREFERENCES = "ardia-page-passkeys"
    private const val ENTITLED = "entitled"

    fun featureSupported(): Boolean = runCatching { WebViewFeature.isFeatureSupported(WebViewFeature.WEB_AUTHENTICATION) }.getOrDefault(false)

    @SuppressLint("RequiresFeature")
    fun allowForAnySite(settings: WebSettings, supported: Boolean): Boolean {
        if (!supported) return false
        return runCatching {
            WebSettingsCompat.setWebAuthenticationSupport(settings, WebSettingsCompat.WEB_AUTHENTICATION_SUPPORT_FOR_BROWSER)
            WebSettingsCompat.getWebAuthenticationSupport(settings) == WebSettingsCompat.WEB_AUTHENTICATION_SUPPORT_FOR_BROWSER
        }.getOrDefault(false)
    }

    private fun preferences(context: Context) = (context.applicationContext ?: context).getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)

    fun noteEntitled(context: Context, entitled: Boolean) {
        val stored = preferences(context)
        if (stored.contains(ENTITLED) && stored.getBoolean(ENTITLED, false) == entitled) return
        stored.edit().putBoolean(ENTITLED, entitled).apply()
    }

    fun entitled(context: Context): Boolean? {
        val stored = preferences(context)
        return if (stored.contains(ENTITLED)) stored.getBoolean(ENTITLED, false) else null
    }
}
