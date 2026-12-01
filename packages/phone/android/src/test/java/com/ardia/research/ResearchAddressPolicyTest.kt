package com.ardia.research

import kotlinx.coroutines.runBlocking
import okhttp3.Request
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ResearchAddressPolicyTest {
    private val privateUrls = listOf(
        "http://127.0.0.1/secret",
        "http://127.1/secret",
        "http://0x7f000001/secret",
        "http://0x7f.1/secret",
        "http://2130706433/secret",
        "http://017700000001/secret",
        "http://0177.0.0.1/secret",
        "http://0/secret",
        "http://0.0.0.0/secret",
        "http://[::1]/secret",
        "http://[::]/secret",
        "http://[::ffff:127.0.0.1]/secret",
        "http://[::ffff:7f00:1]/secret",
        "http://[::ffff:192.168.1.1]/secret",
        "http://[::127.0.0.1]/secret",
        "http://[64:ff9b::a9fe:a9fe]/secret",
        "http://[2002:c0a8:0101::]/secret",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.1/secret",
        "http://172.16.0.1/secret",
        "http://172.31.255.255/secret",
        "http://192.168.1.1/secret",
        "http://100.64.0.1/secret",
        "http://100.127.255.255/secret",
        "http://224.0.0.1/secret",
        "http://255.255.255.255/secret",
        "http://[fc00::1]/secret",
        "http://[fd12:3456::1]/secret",
        "http://[fe80::1]/secret",
        "http://[ff02::1]/secret",
        "http://localhost/secret",
        "http://LOCALHOST./secret",
        "http://api.localhost/secret",
        "http://printer.local/secret",
        "http://metadata.google.internal/computeMetadata/v1/",
        "http://router.lan/secret",
        "http://nas.home.arpa/secret",
        "http://intranet/secret",
        "http://public.example:8080/secret",
        "https://public.example:80/secret",
        "ftp://public.example/secret",
        "file:///etc/hosts",
    )

    @Test
    fun refusesPrivateLoopbackLinkLocalAndLocalNames() {
        for (url in privateUrls) assertFalse(url, ResearchAddressPolicy.allowsUrl(url))
    }

    @Test
    fun allowsPublicAddressesAndNames() {
        for (url in listOf("https://en.wikipedia.org/wiki/Mount_Everest", "http://93.184.216.34/", "https://[2606:4700::1111]/", "https://public.example:443/a", "http://172.32.0.1/", "http://100.128.0.1/", "https://example.com./x")) {
            assertTrue(url, ResearchAddressPolicy.allowsUrl(url))
        }
    }

    @Test
    fun literalFormsDecodeToTheSameAddress() {
        val loopback = listOf(127, 0, 0, 1).map { it.toByte() }
        for (form in listOf("127.0.0.1", "127.1", "0x7f000001", "2130706433", "017700000001", "0177.0.0.1", "0x7f.0.0.1")) {
            assertEquals(form, loopback, ResearchAddressPolicy.literalAddress(form)?.toList())
        }
        assertNull(ResearchAddressPolicy.literalAddress("256.0.0.1"))
        assertNull(ResearchAddressPolicy.literalAddress("example.com"))
    }

    @Test
    fun dnsRefusesNamesThatResolveToPrivateAddresses() {
        FakeWeb().use { web ->
            val dns = ResearchDns(web.names)
            assertEquals(1, dns.lookup("public.example").size)
            for (host in listOf("rebind.example", "mixed.example", "mapped.example", "localhost", "10.0.0.1")) {
                assertTrue(host, runCatching { dns.lookup(host) }.exceptionOrNull() is ResearchAddressRefused)
            }
        }
    }

    @Test
    fun redirectHopsToPrivateAddressesReturnNoText() {
        FakeWeb().use { web ->
            val fetch = ResearchFetch(ResearchDns(web.names), web.sockets)
            val targets = listOf(
                "http://127.0.0.1/secret",
                "http://[::1]/secret",
                "http://169.254.169.254/latest/meta-data/",
                "http://10.1.2.3/secret",
                "http://192.168.0.1/secret",
                "http://0x7f000001/secret",
                "http://2130706433/secret",
                "http://[::ffff:127.0.0.1]/secret",
                "http://rebind.example/secret",
                "http://public.example:8080/secret",
            )
            for (served in listOf("127.0.0.1/secret", "[::1]/secret", "169.254.169.254/latest/meta-data/", "10.1.2.3/secret", "192.168.0.1/secret", "rebind.example/secret", "public.example:8080/secret")) web.page(served, "private service text")
            for ((index, target) in targets.withIndex()) {
                web.redirect("public.example/hop$index", target)
                val text = runCatching {
                    runBlocking { fetch.exchange(Request.Builder().url("http://public.example/hop$index").build(), 5_000) { it.body?.string() } }
                }
                assertTrue(target, text.exceptionOrNull() is ResearchAddressRefused)
                assertFalse(target, text.getOrNull().orEmpty().contains("private"))
            }
            assertTrue(web.requested.none { !it.startsWith("public.example/") })
        }
    }

    @Test
    fun aRedirectChainBetweenPublicPagesStillLoads() {
        FakeWeb().use { web ->
            web.redirect("public.example/start", "http://www.public.example/next")
            web.redirect("www.public.example/next", "/article")
            web.page("www.public.example/article", "public research text")
            val fetch = ResearchFetch(ResearchDns(web.names), web.sockets)
            val text = runBlocking { fetch.exchange(Request.Builder().url("http://public.example/start").build(), 5_000) { it.body?.string() } }
            assertTrue(text.orEmpty().contains("public research text"))
        }
    }

    @Test
    fun theFirstUrlIsCheckedBeforeAnyConnection() {
        FakeWeb().use { web ->
            web.page("127.0.0.1/secret", "private router text")
            val fetch = ResearchFetch(ResearchDns(web.names), web.sockets)
            val result = runCatching { runBlocking { fetch.exchange(Request.Builder().url("http://127.0.0.1/secret").build(), 5_000) { it.body?.string() } } }
            assertTrue(result.exceptionOrNull() is ResearchAddressRefused)
            assertTrue(web.requested.isEmpty())
        }
    }
}
