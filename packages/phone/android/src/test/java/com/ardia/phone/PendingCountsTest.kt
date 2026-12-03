package com.ardia.phone

import com.ardia.browser.DevelopmentWebViewEngine
import com.ardia.browser.PageSetup
import com.ardia.browser.VisitKind
import com.ardia.browser.WebViewPage
import com.ardia.logins.PageLogins
import com.ardia.logins.Replica
import com.ardia.logins.Rig
import com.ardia.logins.owner

import org.junit.Assert.assertNull
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class PendingCountsTest {
    private val app = RuntimeEnvironment.getApplication()

    @Test
    fun privatePasswordEventsNeverEnterPendingCounts() {
        UsageConsent.set(app, true)
        PendingCounts.clear(app)
        val engine = DevelopmentWebViewEngine(app)
        val count = PageLogins::class.java.getDeclaredMethod("count", String::class.java).apply { isAccessible = true }
        for (isPrivate in listOf(false, true)) {
            val page = WebViewPage("count-$isPrivate", isPrivate, engine, PageSetup.fresh("https://example.test/login", VisitKind.Typed), null)
            count.invoke(page.logins, PendingCounts.AUTOFILL_AUTH_CANCELLED)
            Thread.getAllStackTraces().keys.filter { it.name == "ardia-logins-count" }.forEach { it.join() }
            assertEquals(if (isPrivate) emptyMap() else mapOf(PendingCounts.AUTOFILL_AUTH_CANCELLED to 1), PendingCounts.take(app))
            page.discard()
            val rig = Rig()
            try {
                rig.connect()
                rig.view(owner("p1", Replica(3).login("https://example.test", "test", "test-password")))
                val entry = rig.offered("https://example.test").single()
                rig.counted.clear()
                assertNull(rig.store.dispatch(entry, rig.authorize(entry), countFailure = !isPrivate) { error("an unreadable password must not be delivered") })
                assertEquals(if (isPrivate) emptyList() else listOf(PendingCounts.PASSWORDS_OPEN_FAILED to 1), rig.counted)
            } finally {
                rig.directory.deleteRecursively()
            }
        }
    }

    @Test
    fun sendsMadeWhileTheAppWasNotRunningWaitUntilItTakesThemOnce() {
        UsageConsent.set(app, true)
        assertEquals(emptyMap<String, Int>(), PendingCounts.take(app))
        PendingCounts.add(app, PendingCounts.TABS_SENT, UsageConsent.window(app))
        PendingCounts.add(app, PendingCounts.TABS_SENT, UsageConsent.window(app))
        assertEquals(mapOf("tabs_sent" to 2), PendingCounts.take(app))
        assertEquals("taken once, then empty", emptyMap<String, Int>(), PendingCounts.take(app))
    }
}
