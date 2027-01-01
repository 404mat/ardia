package com.ardia.browser

import android.app.Application
import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.content.IntentFilter
import android.net.Uri
import android.os.Build
import android.os.Message
import android.webkit.WebResourceRequest
import android.webkit.WebView
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowWebView

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class WebViewPageAppLinksTest {
    private val app: Application = RuntimeEnvironment.getApplication()
    private val unhandledHosts = mutableSetOf("short.example", "track.example", "hop.example")
    private val launcherContext = object : ContextWrapper(app) {
        override fun getApplicationContext(): Context = this

        override fun startActivity(intent: Intent) {
            if (intent.data?.host in unhandledHosts) throw ActivityNotFoundException()
            app.startActivity(intent)
        }
    }
    private var inApps = true
    private var now = 1000L
    private val sites = object : SitePreferences by SitePreferences.Defaults {
        override fun opensLinksInApps(host: String?, isPrivate: Boolean) = inApps
    }
    private val engine = DevelopmentWebViewEngine(launcherContext, sitePreferences = sites)
    private val page = WebViewPage("tab-1", false, engine, PageSetup.fresh("https://news.example/", VisitKind.Typed), null).also {
        it.appLinksClock = { now }
    }
    private val webView = WebView(app).also { WebViewPage::class.java.getDeclaredField("webView").apply { isAccessible = true }.set(page, it) }

    @After
    fun close() = page.discard()

    private class Tap(
        private val url: String,
        private val redirect: Boolean = false,
        private val gesture: Boolean = true,
    ) : WebResourceRequest {
        override fun getUrl(): Uri = Uri.parse(url)
        override fun isForMainFrame() = true
        override fun isRedirect() = redirect
        override fun hasGesture() = gesture
        override fun getMethod() = "GET"
        override fun getRequestHeaders() = emptyMap<String, String>()
    }

    private fun tapped(url: String, redirect: Boolean = false, gesture: Boolean = true) =
        WebViewPageClient(page).shouldOverrideUrlLoading(webView, Tap(url, redirect, gesture))

    private fun opened(): String? = shadowOf(app).nextStartedActivity?.also { assertTrue(it.flags and Intent.FLAG_ACTIVITY_REQUIRE_NON_BROWSER != 0) }?.dataString

    private fun newWindow(url: String, gesture: Boolean = true): Boolean {
        shadowOf(webView).setHitTestResult(ShadowWebView.createHitTestResult(WebView.HitTestResult.SRC_ANCHOR_TYPE, url))
        return WebViewPageChromeClient(page).onCreateWindow(webView, false, gesture, Message.obtain())
    }

    private fun popupPage(url: String?, gesture: Boolean = true, openerHost: String? = "news.example"): Pair<WebViewPage, WebView> {
        val popup = WebViewPage(
            "popup-1",
            false,
            engine,
            PageSetup(url = url),
            PopupRequest(url, gesture, false, "tab-1", Message.obtain(), openerHost),
        ).also {
            it.appLinksClock = { now }
        }
        val view = WebView(app).also { WebViewPage::class.java.getDeclaredField("webView").apply { isAccessible = true }.set(popup, it) }
        return popup to view
    }

    @Test
    fun aLinkThatOpensANewTabGoesToItsAppInstead() = runTest(UnconfinedTestDispatcher()) {
        val windows = mutableListOf<PageEvent>()
        backgroundScope.launch { page.events.collect { if (it is PageEvent.OpenWindow) windows += it } }
        assertFalse(newWindow(VIDEO))
        assertEquals(VIDEO, opened())
        assertTrue(windows.isEmpty())
        assertTrue("without a tap", newWindow(VIDEO, gesture = false))
        inApps = false
        assertTrue("setting on Ardia", newWindow(VIDEO))
        assertNull(opened())
        assertEquals(2, windows.size)
    }

    @Test
    fun aNewTabWithinTheSameSiteStaysInArdia() {
        assertTrue(newWindow("https://video.news.example/1"))
        assertNull(opened())
        assertTrue(tapped("https://video.news.example/1"))
        assertEquals("an ordinary tap is as before", "https://video.news.example/1", opened())
    }

    @Test
    fun aFileStaysInArdiaInEitherKindOfTab() {
        assertFalse(tapped(FILE))
        assertTrue(newWindow(FILE))
        assertNull(opened())
    }

    @Test
    fun aTapGoesToTheAppAndAnUnsolicitedRedirectDoesNot() {
        assertTrue(tapped(VIDEO))
        assertEquals(VIDEO, opened())
        assertFalse(tapped(VIDEO, redirect = true))
        assertNull(opened())
    }

    @Test
    fun aSameSiteTapThatRedirectsToAnAppOpensIt() {
        assertFalse(tapped("https://news.example/go"))
        assertNull(opened())
        assertTrue(tapped(VIDEO, redirect = true, gesture = false))
        assertEquals(VIDEO, opened())
    }

    @Test
    fun aTappedShortLinkThatRedirectsAcrossHopsToAnAppOpensIt() {
        assertFalse(tapped("https://short.example/abc", gesture = true))
        assertNull(opened())
        assertFalse(tapped("https://track.example/123", redirect = true, gesture = false))
        assertNull(opened())
        assertTrue(tapped(VIDEO, redirect = true, gesture = false))
        assertEquals(VIDEO, opened())
    }

    @Test
    fun aTappedHopPageThatForwardsWithAScriptOpensTheAppOnlyWithinTheWindow() {
        assertFalse(tapped("https://hop.example/go"))
        page.pageStarted(webView, "https://hop.example/go")
        page.historyUpdated(webView, "https://hop.example/go", isReload = false)
        now += PageAppLinks.DEFAULT_CLIENT_REDIRECT_WINDOW_MILLIS - 1
        assertTrue(tapped(VIDEO, redirect = false, gesture = false))
        assertEquals(VIDEO, opened())

        assertFalse(tapped("https://hop.example/go"))
        page.pageStarted(webView, "https://hop.example/go")
        page.historyUpdated(webView, "https://hop.example/go", isReload = false)
        now += PageAppLinks.DEFAULT_CLIENT_REDIRECT_WINDOW_MILLIS
        assertFalse(tapped(VIDEO, redirect = false, gesture = false))
        assertNull(opened())
    }

    @Test
    fun aPopupShortLinkOrEmptyWindowOpensTheAppAndRespectsSameSite() {
        val (shortPopup, shortView) = popupPage("https://short.example/abc", gesture = true)
        try {
            assertTrue(WebViewPageClient(shortPopup).shouldOverrideUrlLoading(shortView, Tap(VIDEO, redirect = true, gesture = false)))
            assertEquals(VIDEO, opened())
        } finally {
            shortPopup.discard()
        }

        val (emptyPopup, emptyView) = popupPage(null, gesture = true)
        try {
            emptyPopup.historyUpdated(emptyView, "about:blank", isReload = false)
            assertTrue(WebViewPageClient(emptyPopup).shouldOverrideUrlLoading(emptyView, Tap(VIDEO, redirect = false, gesture = false)))
            assertEquals(VIDEO, opened())
        } finally {
            emptyPopup.discard()
        }

        val (sameSitePopup, sameSiteView) = popupPage("https://short.example/local", gesture = true, openerHost = "news.example")
        try {
            assertFalse(
                WebViewPageClient(sameSitePopup).shouldOverrideUrlLoading(
                    sameSiteView,
                    Tap("https://short.example/local", redirect = false, gesture = true),
                ),
            )
            assertFalse(
                WebViewPageClient(sameSitePopup).shouldOverrideUrlLoading(
                    sameSiteView,
                    Tap("https://video.news.example/1", redirect = true, gesture = false),
                ),
            )
            assertNull(opened())
        } finally {
            sameSitePopup.discard()
        }

        val (automaticPopup, automaticView) = popupPage(null, gesture = false)
        try {
            assertFalse(WebViewPageClient(automaticPopup).shouldOverrideUrlLoading(automaticView, Tap(VIDEO, redirect = false, gesture = false)))
            assertNull(opened())
        } finally {
            automaticPopup.discard()
        }
    }

    @Test
    fun anUncommittedTapExpiresBeforeALaterAutomaticNavigation() {
        assertFalse(tapped("https://news.example/no-content"))
        now += PageAppLinks.DEFAULT_CLIENT_REDIRECT_WINDOW_MILLIS
        assertFalse(tapped(VIDEO, redirect = false, gesture = false))
        assertNull(opened())
    }

    @Test
    fun anAutomaticOrTypedRedirectStaysInArdia() {
        assertFalse(tapped(VIDEO, redirect = true, gesture = false))
        assertFalse(tapped(VIDEO, redirect = false, gesture = false))
        assertFalse(tapped("https://short.example/abc"))
        page.load("https://short.example/typed")
        assertFalse(tapped(VIDEO, redirect = true, gesture = false))
        assertNull(opened())
    }

    @Test
    fun aRedirectToAFileOrOriginSiteOrWithSettingOffStaysInArdia() {
        assertFalse(tapped("https://short.example/dl"))
        page.pageStarted(webView, "https://short.example/dl")
        assertFalse(tapped(FILE, redirect = true, gesture = false))
        assertFalse(tapped("https://news.example/final", redirect = true, gesture = false))
        assertNull(opened())

        inApps = false
        assertFalse(tapped("https://news.example/go"))
        assertFalse(tapped(VIDEO, redirect = true, gesture = false))
        assertNull(opened())
    }

    private fun installed(name: String, host: String?) {
        val component = ComponentName(name, "$name.Main")
        val packages = shadowOf(app.packageManager)
        packages.addOrUpdateActivity(packages.addActivityIfNotPresent(component).apply { exported = true })
        packages.addIntentFilterForActivity(
            component,
            IntentFilter(Intent.ACTION_VIEW).apply {
                addCategory(Intent.CATEGORY_DEFAULT)
                addCategory(Intent.CATEGORY_BROWSABLE)
                addDataScheme("https")
                host?.let { addDataAuthority(it, null) }
            },
        )
    }

    private fun onAndroid10(): Intent? = ExternalLauncher.tappedLinkIntent(app, VIDEO, Build.VERSION_CODES.Q)

    @Test
    fun android10KeepsALinkThatOnlyABrowserOpens() {
        assertNull(onAndroid10())
        installed("other.browser", null)
        assertNull(onAndroid10())
    }

    @Test
    fun android10OpensTheAppItWouldPick() {
        installed("video.app", "www.youtube.com")
        val intent = checkNotNull(onAndroid10())
        assertEquals("video.app", intent.`package`)
        assertEquals(VIDEO, intent.dataString)
        assertEquals(0, intent.flags and Intent.FLAG_ACTIVITY_REQUIRE_NON_BROWSER)
    }

    private companion object {
        const val VIDEO = "https://www.youtube.com/watch?v=1"
        const val FILE = "https://github.com/ardia-browser/ardia/releases/download/android-v1.1.4/Ardia-1.1.4.apk"
    }
}
