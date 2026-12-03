package com.ardia.browser

import android.content.Context
import android.webkit.WebView
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class WebViewPageZoomTest {
    private class RememberedSites : SitePreferences {
        val zoom = mutableMapOf<Pair<String, Boolean>, Double>()

        override fun nightShade(host: String?, isPrivate: Boolean) = NightShadeMode.Disabled

        override fun pageZoom(host: String?, isPrivate: Boolean): Double? {
            host ?: return null
            return zoom[host to isPrivate] ?: if (isPrivate) zoom[host to false] else null
        }

        override fun setPageZoom(host: String, isPrivate: Boolean, zoom: Double?) {
            if (zoom == null) this.zoom.remove(host to isPrivate) else this.zoom[host to isPrivate] = zoom
        }

        override fun opensLinksInApps(host: String?, isPrivate: Boolean) = false
    }

    private class EvaluatingWebView(context: Context, private val address: String) : WebView(context) {
        val evaluated = mutableListOf<String>()

        override fun getUrl(): String = address

        override fun evaluateJavascript(script: String, resultCallback: android.webkit.ValueCallback<String>?) {
            evaluated += script
        }
    }

    private lateinit var context: Context
    private lateinit var sites: RememberedSites
    private lateinit var engine: DevelopmentWebViewEngine
    private val pages = mutableListOf<WebViewPage>()

    @Before
    fun setUp() {
        context = RuntimeEnvironment.getApplication()
        sites = RememberedSites()
        engine = DevelopmentWebViewEngine(context, sites)
    }

    @After
    fun tearDown() {
        for (page in pages) page.discard()
    }

    private fun live(id: String, url: String): Pair<WebViewPage, EvaluatingWebView> {
        val page = engine.open(id, PageSetup.fresh(url, VisitKind.Typed)) as WebViewPage
        val web = EvaluatingWebView(context, url)
        WebViewPage::class.java.getDeclaredField("webView").apply { isAccessible = true }.set(page, web)
        pages += page
        return page to web
    }

    @Test
    fun aZoomChangeReachesEveryLiveTabOnThatSiteAndNoOther() {
        val (shown, _) = live("a", "https://example.com/one")
        val (sameSite, sameSiteView) = live("b", "https://example.com/two")
        val (otherSite, otherSiteView) = live("c", "https://other.example/")

        shown.setPageZoom(1.5)

        assertEquals(1.5, shown.state.value.pageZoom, 0.0)
        assertEquals(1.5, sameSite.state.value.pageZoom, 0.0)
        assertEquals(PageZoomCss.script("example.com", 1.5), sameSiteView.evaluated.last())
        assertEquals(1.0, otherSite.state.value.pageZoom, 0.0)
        assertEquals(emptyList<String>(), otherSiteView.evaluated)
    }

    @Test
    fun resettingTheZoomTakesEveryLiveTabOnThatSiteBackToHundredPercent() {
        val (shown, _) = live("a", "https://example.com/one")
        val (sameSite, sameSiteView) = live("b", "https://example.com/two")
        shown.setPageZoom(1.25)
        shown.setPageZoom(1.0)

        assertEquals(1.0, sameSite.state.value.pageZoom, 0.0)
        assertEquals(PageZoomCss.script("example.com", 1.0), sameSiteView.evaluated.last())
    }
}
