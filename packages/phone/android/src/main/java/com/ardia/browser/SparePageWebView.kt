package com.ardia.browser

import android.content.Context
import android.content.MutableContextWrapper
import android.content.res.Configuration
import android.os.Handler
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebView
import android.webkit.WebViewClient

internal class SparePageWebView(
    private val handler: Handler,
    private val context: () -> Context,
    private val trackContext: (MutableContextWrapper) -> Unit,
    private val prepareProfiles: () -> Unit,
) {
    private var spare: WebView? = null
    private val expire = Runnable { discard() }

    fun newView(): WebView {
        prepareProfiles()
        val wrapper = MutableContextWrapper(context()).also(trackContext)
        return PageMediaWebView(wrapper)
    }

    fun prepare() {
        if (spare != null) return
        spare = newView().apply {
            webViewClient = object : WebViewClient() {
                override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                    if (spare === view) discard()
                    return true
                }
            }
        }
        handler.postDelayed(expire, KEEP_MILLIS)
    }

    fun take(): WebView? {
        handler.removeCallbacks(expire)
        return spare.also { spare = null }
    }

    fun discard() {
        take()?.destroy()
    }

    fun configurationChanged(configuration: Configuration) {
        spare?.dispatchConfigurationChanged(configuration)
    }

    private companion object {
        const val KEEP_MILLIS = 8_000L
    }
}
