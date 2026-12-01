package com.ardia.browser

import android.annotation.SuppressLint
import android.os.Handler
import android.webkit.WebView
import androidx.webkit.ScriptHandler
import androidx.webkit.WebViewCompat
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

internal class PageScriptlets {
    private var handler: ScriptHandler? = null

    @Volatile
    private var installed: String? = null

    val isInstalled: Boolean get() = installed != null

    fun wants(script: String?): Boolean = script != installed

    @SuppressLint("RequiresFeature")
    fun install(web: WebView, script: String?) {
        if (script == installed) return
        handler?.remove()
        handler = null
        installed = script
        if (script != null) handler = WebViewCompat.addDocumentStartJavaScript(web, script, setOf("*"))
    }

    fun installBeforeRequest(main: Handler, script: String?, install: (String?) -> Unit) {
        if (!wants(script)) return
        val done = CountDownLatch(1)
        main.post {
            try {
                install(script)
            } finally {
                done.countDown()
            }
        }
        done.await(WAIT_MILLIS, TimeUnit.MILLISECONDS)
    }

    fun forget() {
        handler = null
        installed = null
    }

    private companion object {
        const val WAIT_MILLIS = 500L
    }
}
