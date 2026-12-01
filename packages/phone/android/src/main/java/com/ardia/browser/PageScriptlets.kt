package com.ardia.browser

import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

internal class PageScriptlets(
    private val register: (String) -> (() -> Unit)?,
    private val post: (Runnable) -> Unit,
    private val waitMillis: Long = WAIT_MILLIS,
) {
    enum class BeforeRequest { CURRENT, INSTALLED, LATE }

    private var remove: (() -> Unit)? = null

    @Volatile
    private var installed: String? = null

    @Volatile
    private var generation = 0L

    val isInstalled: Boolean get() = installed != null

    fun navigationStarted() {
        generation++
    }

    fun install(script: String?) {
        if (script == installed) return
        remove?.invoke()
        remove = null
        installed = null
        if (script == null) return
        remove = register(script) ?: return
        installed = script
    }

    fun beforeRequest(policy: () -> String?): BeforeRequest {
        if (policy() == installed) return BeforeRequest.CURRENT
        val asked = generation
        val done = CountDownLatch(1)
        post(Runnable {
            try {
                if (asked == generation) install(policy())
            } finally {
                done.countDown()
            }
        })
        return if (done.await(waitMillis, TimeUnit.MILLISECONDS)) BeforeRequest.INSTALLED else BeforeRequest.LATE
    }

    fun forget() {
        remove = null
        installed = null
        generation++
    }

    private companion object {
        const val WAIT_MILLIS = 500L
    }
}
