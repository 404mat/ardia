package com.ardia.browser

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PageAppLinksTest {
    @Test
    fun idleStateNeverTriesAppForRedirectsOrNonGestureNavigations() {
        var now = 0L
        val links = PageAppLinks({ now })
        for (url in listOf(VIDEO, SAME_HOST, SUBDOMAIN, FILE)) {
            assertFalse(links.canTryApp(url, ORIGIN, isRedirect = true, hasGesture = false))
            assertFalse(links.canTryApp(url, ORIGIN, isRedirect = true, hasGesture = true))
            assertFalse(links.canTryApp(url, ORIGIN, isRedirect = false, hasGesture = false))
        }
    }

    @Test
    fun stateSpacePreservesOriginHostExpiryAndResetInvariants() {
        for (fromPopup in listOf(false, true)) {
            for (commitUrl in listOf(null, "about:blank", "https://hop.example/1")) {
                for (delay in listOf(0L, 1499L, 1500L, 9999L, 10_000L)) {
                    for (isRedirect in listOf(false, true)) {
                        var now = 100L
                        val links = PageAppLinks({ now })
                        if (fromPopup) {
                            links.startedFromPopup(ORIGIN)
                        } else {
                            links.navigationAllowed(ORIGIN, isRedirect = false, hasGesture = true)
                        }
                        if (commitUrl != null) links.committed(commitUrl)
                        now += delay

                        val committedWeb = commitUrl != null && BrowserUrl.isWeb(commitUrl)
                        val limit = if (!committedWeb && isRedirect) {
                            PageAppLinks.DEFAULT_PENDING_REDIRECT_WINDOW_MILLIS
                        } else {
                            PageAppLinks.DEFAULT_CLIENT_REDIRECT_WINDOW_MILLIS
                        }
                        val active = delay < limit

                        assertTrue(
                            "external target should match active=$active",
                            links.canTryApp(VIDEO, "hop.example", isRedirect = isRedirect, hasGesture = false) == active,
                        )
                        assertFalse(links.canTryApp(SAME_HOST, "hop.example", isRedirect = isRedirect, hasGesture = false))
                        assertFalse(links.canTryApp("https://hop.example/2", "hop.example", isRedirect = isRedirect, hasGesture = false))
                        assertFalse(links.canTryApp(FILE, "hop.example", isRedirect = isRedirect, hasGesture = false))
                        val expectedSubdomain = active && !fromPopup
                        assertTrue(
                            "subdomain target should match expected=$expectedSubdomain",
                            links.canTryApp(SUBDOMAIN, "hop.example", isRedirect = isRedirect, hasGesture = false) == expectedSubdomain,
                        )

                        links.reset()
                        assertFalse(links.canTryApp(VIDEO, "hop.example", isRedirect = isRedirect, hasGesture = false))
                    }
                }
            }
        }
    }

    @Test
    fun popupInitialTappedRequestKeepsOpenerSameSiteRuleUntilPageLoads() {
        var now = 100L
        val links = PageAppLinks({ now })
        links.startedFromPopup(ORIGIN)
        assertFalse(links.canTryApp(SUBDOMAIN, "short.example", isRedirect = false, hasGesture = true))
        links.navigationAllowed("short.example", isRedirect = false, hasGesture = true)
        assertFalse(links.canTryApp(SUBDOMAIN, "short.example", isRedirect = true, hasGesture = false))
        assertTrue(links.canTryApp(VIDEO, "short.example", isRedirect = true, hasGesture = false))

        links.navigationAllowed(ORIGIN, isRedirect = false, hasGesture = true)
        assertTrue(links.canTryApp(SUBDOMAIN, "short.example", isRedirect = true, hasGesture = false))
    }

    @Test
    fun reloadOrOpeningClearsTheActiveChain() {
        var now = 100L
        val links = PageAppLinks({ now })
        links.navigationAllowed(ORIGIN, isRedirect = false, hasGesture = true)
        links.committed("https://hop.example/1", isReload = true)
        assertFalse(links.canTryApp(VIDEO, "hop.example", isRedirect = true, hasGesture = false))

        links.navigationAllowed(ORIGIN, isRedirect = false, hasGesture = true)
        links.opened()
        assertFalse(links.canTryApp(VIDEO, "hop.example", isRedirect = true, hasGesture = false))
    }

    private companion object {
        const val ORIGIN = "news.example"
        const val SAME_HOST = "https://news.example/article"
        const val SUBDOMAIN = "https://video.news.example/1"
        const val VIDEO = "https://www.youtube.com/watch?v=1"
        const val FILE = "https://github.com/ardia-browser/ardia/releases/download/android-v1.1.4/Ardia-1.1.4.apk"
    }
}
