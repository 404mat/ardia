package com.ardia.browser

import android.annotation.SuppressLint
import android.webkit.WebView
import androidx.webkit.ScriptHandler
import androidx.webkit.WebViewCompat

internal class PageScriptlets {
    private var handler: ScriptHandler? = null
    private var installed: String? = null

    @SuppressLint("RequiresFeature")
    fun install(web: WebView, script: String?) {
        if (script == installed) return
        handler?.remove()
        handler = null
        installed = script
        if (script != null) handler = WebViewCompat.addDocumentStartJavaScript(web, script, setOf("*"))
    }

    fun forget() {
        handler = null
        installed = null
    }
}
