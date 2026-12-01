package com.ardia.phone

import com.ardia.research.FakeWeb
import com.ardia.research.ResearchDns
import com.ardia.research.ResearchFetch
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ResearchRequestProxyTest {
    private fun body(decision: ResearchRequestProxy.Decision): String =
        (decision as? ResearchRequestProxy.Decision.Respond)?.response?.data?.bufferedReader()?.readText().orEmpty()

    @Test
    fun aRenderedPageRedirectedToAPrivateServiceGetsNoText() {
        FakeWeb().use { web ->
            web.page("192.168.1.1/admin", "private router text")
            web.page("169.254.169.254/latest/meta-data/", "private metadata text")
            web.redirect("public.example/a", "http://192.168.1.1/admin")
            web.redirect("public.example/b", "http://169.254.169.254/latest/meta-data/")
            web.redirect("public.example/c", "http://rebind.example/")
            var refusals = 0
            val proxy = ResearchRequestProxy(ResearchFetch(ResearchDns(web.names), web.sockets), 5_000, onRefused = { refusals++ })
            for (path in listOf("a", "b", "c")) {
                val decision = proxy.intercept("GET", "http://public.example/$path", emptyMap(), true)
                assertEquals(path, ResearchRequestProxy.Decision.Refused, decision)
                assertFalse(body(decision).contains("private"))
            }
            for (url in listOf("http://127.0.0.1/", "http://[::1]/", "http://0x7f000001/", "http://localhost:3000/")) {
                assertEquals(url, ResearchRequestProxy.Decision.Refused, proxy.intercept("GET", url, emptyMap(), false))
                assertEquals(url, ResearchRequestProxy.Decision.Refused, proxy.intercept("POST", url, emptyMap(), false))
            }
            assertEquals(ResearchRequestProxy.Decision.Refused, proxy.intercept("POST", "http://rebind.example/", emptyMap(), false))
            assertEquals(12, refusals)
            assertTrue(web.requested.none { !it.startsWith("public.example/") })
        }
    }

    @Test
    fun aPublicPageLoadsThroughTheProxy() {
        FakeWeb().use { web ->
            web.redirect("public.example/a", "http://www.public.example/article")
            web.page("www.public.example/article", "public research text")
            val proxy = ResearchRequestProxy(ResearchFetch(ResearchDns(web.names), web.sockets), 5_000, onRefused = {})
            val decision = proxy.intercept("GET", "http://public.example/a", mapOf("Cookie" to "x=1", "Accept" to "text/html"), true)
            val response = (decision as ResearchRequestProxy.Decision.Respond).response
            assertEquals(200, response.statusCode)
            assertEquals("text/html", response.mimeType)
            assertFalse(response.responseHeaders.keys.any { it.equals("Set-Cookie", ignoreCase = true) })
            assertTrue(body(decision).contains("public research text"))
            assertEquals(ResearchRequestProxy.Decision.PassThrough, proxy.intercept("POST", "http://public.example/form", emptyMap(), false))
        }
    }
}
