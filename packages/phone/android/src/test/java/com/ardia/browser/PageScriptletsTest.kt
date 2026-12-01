package com.ardia.browser

import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PageScriptletsTest {
    private class HeldMainThread {
        val queue = ConcurrentLinkedQueue<Runnable>()

        fun post(task: Runnable) {
            queue += task
        }

        fun runAll() {
            while (true) queue.poll()?.run() ?: return
        }
    }

    private class Page {
        val main = HeldMainThread()
        val registered = ArrayList<String>()

        @Volatile
        var blocking = true
        val scriptlets = PageScriptlets(
            register = { script ->
                registered += script
                ({ registered -= script })
            },
            post = main::post,
            waitMillis = 100,
        )

        fun policy(): String? = if (blocking) "scriptlets" else null
    }

    private val requests = Executors.newSingleThreadExecutor()

    private fun requestOnItsOwnThread(page: Page): PageScriptlets.BeforeRequest =
        requests.submit<PageScriptlets.BeforeRequest> { page.scriptlets.beforeRequest(page::policy) }.get(5, TimeUnit.SECONDS)

    @Test
    fun aRequestWaitingOnTheMainThreadNeverInstallsAPolicyThatChangedWhileItWaited() {
        val page = Page()
        page.scriptlets.install(null)
        assertEquals(PageScriptlets.BeforeRequest.LATE, requestOnItsOwnThread(page))
        page.blocking = false
        page.scriptlets.install(page.policy())
        page.main.runAll()
        assertEquals(emptyList<String>(), page.registered)
        assertFalse(page.scriptlets.isInstalled)
    }

    @Test
    fun aHeldMainThreadLetsTheRequestGoOnInTimeAndTheLateInstallBringsTheCurrentPolicy() {
        val page = Page()
        val started = System.nanoTime()
        assertEquals(PageScriptlets.BeforeRequest.LATE, requestOnItsOwnThread(page))
        assertTrue("the request waited at most its bound", System.nanoTime() - started < TimeUnit.SECONDS.toNanos(2))
        assertFalse(page.scriptlets.isInstalled)
        page.main.runAll()
        assertEquals(listOf("scriptlets"), page.registered)
    }

    @Test
    fun aLateInstallIsDroppedAfterANewerNavigationOrATeardown() {
        val navigated = Page()
        assertEquals(PageScriptlets.BeforeRequest.LATE, requestOnItsOwnThread(navigated))
        navigated.scriptlets.navigationStarted()
        navigated.blocking = false
        navigated.main.runAll()
        assertEquals(emptyList<String>(), navigated.registered)

        val closed = Page()
        assertEquals(PageScriptlets.BeforeRequest.LATE, requestOnItsOwnThread(closed))
        closed.scriptlets.forget()
        closed.main.runAll()
        assertEquals(emptyList<String>(), closed.registered)
    }

    @Test
    fun aFreeMainThreadInstallsBeforeTheRequestGoesOn() {
        val page = Page()
        val pump = Executors.newSingleThreadScheduledExecutor()
        val running = pump.scheduleWithFixedDelay({ page.main.runAll() }, 0, 5, TimeUnit.MILLISECONDS)
        try {
            assertEquals(PageScriptlets.BeforeRequest.INSTALLED, requestOnItsOwnThread(page))
            assertEquals(listOf("scriptlets"), page.registered)
            assertEquals(PageScriptlets.BeforeRequest.CURRENT, requestOnItsOwnThread(page))
        } finally {
            running.cancel(false)
            pump.shutdownNow()
        }
    }
}
