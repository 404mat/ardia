package com.ardia.logins

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LoginFieldsTest {
    private val token = "0123456789abcdef0123456789abcdef"
    private val shop = LoginEntry("a".repeat(22), "p1", LoginOrigin.parse("https://shop.example")!!, "ada", "Personal", "a".repeat(22))
    private val shopPort = LoginEntry("b".repeat(22), "p1", LoginOrigin.parse("https://shop.example:8443")!!, "ada", "Personal", "a".repeat(22))
    private val other = LoginEntry("c".repeat(22), "p1", LoginOrigin.parse("https://other.example")!!, "ada", "Personal", "a".repeat(22))
    private val index = listOf(shop, shopPort, other)

    @Test
    fun aFieldReportIsOnlyItsTokenAndKind() {
        assertEquals(LoginFieldReport(token, true), LoginFields.parse("loginField:{\"t\":\"$token\",\"p\":true}"))
        assertEquals(LoginFieldReport(token, false), LoginFields.parse("loginField:{\"t\":\"$token\",\"p\":false}"))
        for (bad in listOf("loginField:{\"t\":\"$token\",\"p\":true,\"origin\":\"https://shop.example\"}", "loginField:{\"t\":\"${token.uppercase()}\",\"p\":true}", "loginField:{\"p\":true,\"t\":\"$token\"}", "loginField:hide", "loginField:", null)) {
            assertNull(bad, LoginFields.parse(bad))
        }
    }

    @Test
    fun hostileReportsAreDropped() {
        for ((id, value) in SharedFixtures.hostile) {
            for (candidate in listOf(value, "loginField:$value", "loginField:{\"t\":\"$value\",\"p\":true}", "loginField:{\"t\":\"$token\",\"p\":$value}", "loginField:{\"t\":\"$token$value\",\"p\":true}")) {
                val report = LoginFields.parse(candidate) ?: continue
                assertEquals(id, token.length, report.token.length)
                assertTrue(id, report.token.all { it in "0123456789abcdef" })
            }
        }
    }

    @Test
    fun theOriginIsTheTabsCommittedOneAndTheFrameMustShareIt() {
        assertEquals(PageOrigin("shop.example", null), LoginFields.pageOrigin("https://shop.example/login", "https://shop.example"))
        assertEquals(PageOrigin("shop.example", 8443), LoginFields.pageOrigin("https://shop.example:8443/login", "https://shop.example:8443"))
        assertNull(LoginFields.pageOrigin("https://shop.example/login", "https://ads.example"))
        assertNull(LoginFields.pageOrigin("https://shop.example/login", "https://shop.example:8443"))
        assertNull(LoginFields.pageOrigin("https://shop.example:8443/login", "https://shop.example"))
        assertNull(LoginFields.pageOrigin("http://shop.example/login", "http://shop.example"))
        assertNull(LoginFields.pageOrigin(null, "https://shop.example"))
        assertNull(LoginFields.pageOrigin("https://shop.example/", "null"))
    }

    @Test
    fun onlyTheExactOriginsLoginsAreOffered() {
        assertEquals(listOf(shop), LoginFields.offered(PageOrigin("shop.example", null), index))
        assertEquals(listOf(shopPort), LoginFields.offered(PageOrigin("shop.example", 8443), index))
        assertEquals(emptyList<LoginEntry>(), LoginFields.offered(PageOrigin("login.shop.example", null), index))
        assertEquals(emptyList<LoginEntry>(), LoginFields.offered(PageOrigin("example", null), index))
    }

    @Test
    fun hostileOriginsNeverReachALogin() {
        for ((id, value) in SharedFixtures.hostile) {
            for ((committed, frame) in listOf(value to value, "https://shop.example/" to value, value to "https://shop.example", "https://shop.example/" to "https://shop.example$value", "https://shop.example$value/" to "https://shop.example$value")) {
                val page = LoginFields.pageOrigin(committed, frame) ?: continue
                val offered = LoginFields.offered(page, index)
                assertTrue(id, offered.isEmpty() || offered.all { page.admits(it.origin) && it.origin.host == page.host })
                assertTrue(id, LoginOrigin.isHost(page.host))
            }
        }
    }

    @Test
    fun theFillMessageCarriesTheValuesSafely() {
        val password = "p\"a\\s\ns w\u0000rd".toCharArray()
        val message = LoginFields.fill(token, "ada</script>", password)
        assertTrue(message.startsWith(LoginFields.FILL))
        val parsed = JSONObject(message.removePrefix(LoginFields.FILL))
        assertEquals(token, parsed.getString("t"))
        assertEquals("ada</script>", parsed.getString("u"))
        assertEquals(String(password), parsed.getString("p"))
        assertTrue(message.none { it == '\n' || it == ' ' || it == '\u0000' })
    }

    @Test
    fun anAcknowledgementIsOnlyItsTokenAndOutcome() {
        assertEquals(token to true, LoginFields.ack("loginFilled:{\"t\":\"$token\"}"))
        assertEquals(token to false, LoginFields.ack("loginFillRefused:{\"t\":\"$token\"}"))
        assertNull(LoginFields.ack("loginFilled:{\"t\":\"$token\",\"p\":1}"))
        for ((id, value) in SharedFixtures.hostile) assertNull(id, LoginFields.ack("loginFilled:$value"))
    }
}
