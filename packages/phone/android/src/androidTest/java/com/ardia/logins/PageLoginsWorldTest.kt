package com.ardia.logins

import android.annotation.SuppressLint
import android.view.ViewGroup
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.webkit.JavaScriptReplyProxy
import com.ardia.browser.PageTestActivity
import com.ardia.browser.onMain
import com.ardia.sync.LoginConnection
import com.ardia.sync.SyncedLogin
import com.ardia.sync.SyncedLoginOwner
import com.ardia.sync.SyncedProfile
import com.ardia.sync.core.SyncKeys
import java.io.File
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.PublicKey
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import javax.crypto.Cipher
import org.json.JSONArray
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class PageLoginsWorldTest {
    private class MemoryKeyPairs : LoginKeyPairs {
        val pairs = HashMap<String, KeyPair>()

        override fun create(activation: String): PublicKey? = KeyPairGenerator.getInstance("RSA").apply { initialize(2048) }.generateKeyPair().also { pairs[activation] = it }.public

        override fun state(activation: String) = if (activation in pairs) Readiness.READY else Readiness.NOT_READY

        override fun decrypter(activation: String): Cipher = Cipher.getInstance(SyncKeys.KEY_WRAP).apply { init(Cipher.DECRYPT_MODE, pairs.getValue(activation).private, SyncKeys.KEY_WRAP_PARAMETERS) }

        override fun delete(activation: String): Boolean = pairs.remove(activation).let { true }

        override fun activations(): List<String> = pairs.keys.toList()
    }

    private class Heard(val data: String?, val origin: String, val isMainFrame: Boolean, val reply: JavaScriptReplyProxy)

    private val context get() = InstrumentationRegistry.getInstrumentation().targetContext
    private val directory get() = File(context.noBackupFilesDir, "LoginsWorldTest")
    private val password = "correct horse"
    private val heard = LinkedBlockingQueue<Heard>()
    private lateinit var scenario: ActivityScenario<PageTestActivity>
    private lateinit var web: WebView
    private lateinit var logins: PageLogins
    private lateinit var keys: MemoryKeyPairs
    private var installed: PageLoginScript.Installed? = null

    private val pages = mapOf(
        "https://shop.example/login" to hostilePage(""),
        "https://shop.example/framed" to hostilePage("<iframe id=same src='https://shop.example/frame'></iframe><iframe id=cross src='https://ads.example/frame'></iframe>"),
        "https://shop.example/frame" to framePage,
        "https://ads.example/frame" to framePage,
        "https://other.example/login" to hostilePage(""),
        "https://shop.example/leave" to "<script>location.replace('https://other.example/login')</script>",
        "http://shop.example/login" to hostilePage(""),
    )

    @SuppressLint("SetJavaScriptEnabled")
    @Before
    fun setUp() {
        assumeTrue("this WebView has no isolated worlds", LoginStore.isolatedWorldsSupported())
        directory.deleteRecursively()
        keys = MemoryKeyPairs()
        val store = LoginStore(LoginFiles(directory), keys, object : LoginConditions {
            override fun switchedOn() = true

            override fun lock() = Readiness.READY
        })
        val sync = SyncKeys(ByteArray(32) { it.toByte() })
        val login = SyncedLogin("https://shop.example", "ada", sync.sealPassword(password, "https://shop.example", "ada"))
        store.session(LoginConnection("s1", 1))
        store.mirror(
            LoginConnection("s1", 1),
            listOf(SyncedLoginOwner("p1", listOf(login))),
            false,
            listOf(SyncedProfile(syncId = "p1", name = "Personal", isDefault = true, loginsOwner = "p1")),
            true,
            { public, binding -> runCatching { sync.wrapPasswordKey(public, binding) }.getOrNull() },
        )
        assertEquals(1, store.count)
        scenario = ActivityScenario.launch(PageTestActivity::class.java)
        scenario.onActivity { activity ->
            web = WebView(activity)
            web.settings.javaScriptEnabled = true
            web.webViewClient = object : WebViewClient() {
                override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse {
                    val body = pages[request.url.toString().substringBefore('?')] ?: ""
                    return WebResourceResponse("text/html", "utf-8", if (body.isEmpty()) 404 else 200, if (body.isEmpty()) "Not Found" else "OK", emptyMap(), body.byteInputStream())
                }
            }
            logins = PageLogins(activity, { web.url }, { store })
            installed = PageLoginScript.install(web, { true }, { data, origin, isMainFrame, reply ->
                heard.put(Heard(data, origin, isMainFrame, reply))
                logins.heard(data, origin, isMainFrame, reply, web)
            }, { logins.navigated() })
            activity.container.addView(web, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
            logins.shown = true
        }
        assertNotNull(installed)
    }

    @After
    fun tearDown() {
        if (!::scenario.isInitialized) return
        onMain { web.destroy() }
        scenario.close()
        PageLogins.foreground = true
        directory.deleteRecursively()
    }

    private fun load(url: String) {
        onMain { web.loadUrl(url) }
        settled(url)
    }

    private fun settled(url: String) = await { currentUrl() == url && probe("location.href + ' ' + document.readyState") == "\"$url complete\"" }

    private fun currentUrl(): String? = onMain { web.url }

    private fun probe(script: String): String? {
        val result = LinkedBlockingQueue<String>()
        onMain { web.evaluateJavascript(script) { result.put(it ?: "null") } }
        return result.poll(2, TimeUnit.SECONDS)
    }

    private fun main(script: String): String {
        val deadline = System.currentTimeMillis() + 10_000
        while (System.currentTimeMillis() < deadline) probe(script)?.let { return it }
        error("no answer to $script")
    }

    private fun await(probe: () -> Boolean) {
        val deadline = System.currentTimeMillis() + 15_000
        while (!probe()) {
            if (System.currentTimeMillis() > deadline) throw AssertionError("timed out")
            Thread.sleep(100)
        }
    }

    private fun focus(id: String) {
        onMain { web.requestFocus() }
        main("document.getElementById('$id').focus()")
    }

    private fun nextReport(): Heard {
        val deadline = System.currentTimeMillis() + 10_000
        while (System.currentTimeMillis() < deadline) {
            val next = heard.poll(500, TimeUnit.MILLISECONDS) ?: continue
            if (LoginFields.parse(next.data) != null) return next
        }
        throw AssertionError("no field report")
    }

    private fun quiet(millis: Long = 1_500): List<Heard> {
        Thread.sleep(millis)
        return generateSequence { heard.poll() }.toList()
    }

    private fun tokenOf(report: Heard) = LoginFields.parse(report.data)!!.token

    private fun fill(report: Heard, token: String = tokenOf(report)) {
        onMain { report.reply.postMessage(LoginFields.fill(token, "ada", password.toCharArray())) }
    }

    private fun leaks(): List<String> {
        val json = JSONArray(main("window.__leakReport()").let { org.json.JSONTokener(it).nextValue() as String })
        return (0 until json.length()).map { json.getString(it) }
    }

    private fun fields(): Pair<String, String> {
        val json = JSONArray(main("window.__fieldReport()").let { org.json.JSONTokener(it).nextValue() as String })
        return json.getString(0) to json.getString(1)
    }

    @Test
    fun aFillReachesOnlyTheIsolatedWorldAndTheReportedField() {
        load("https://shop.example/login")
        assertEquals("\"undefined\"", main("window.__bridgeAtStart"))
        focus("p")
        val report = nextReport()
        assertTrue(report.isMainFrame)
        assertEquals("https://shop.example", report.origin.trimEnd('/'))
        await { logins.offer.value != null }
        fill(report)
        assertTrue(generateSequence { heard.poll(10, TimeUnit.SECONDS) }.take(5).any { it.data?.startsWith(LoginFields.FILLED) == true })
        assertEquals("ada" to password, fields())
        val seen = leaks()
        assertTrue(seen.toString(), seen.none { it.contains(password) || it.contains(tokenOf(report)) })
        assertTrue(seen.toString(), seen.none { it.startsWith("fakeBridge") || it.startsWith("windowMessage") || it.startsWith("valueSetter") })
    }

    @Test
    fun aFieldSwappedRetypedOrMovedAfterTheReportIsNotFilled() {
        for (change in listOf(
            "const p = document.getElementById('p'); const n = p.cloneNode(); n.id = 'p2'; p.replaceWith(n); document.body.focus()",
            "document.getElementById('p').type = 'text'",
            "document.getElementById('other').appendChild(document.getElementById('p'))",
            "document.getElementById('p').blur(); document.getElementById('decoy').focus()",
        ).withIndex()) {
            load("https://shop.example/login?case=${change.index}")
            focus("p")
            val report = nextReport()
            main(change.value)
            quiet(300)
            fill(report)
            val answers = quiet(2_000).map { it.data }
            assertFalse(change.value, answers.any { it?.startsWith(LoginFields.FILLED) == true })
            assertEquals(change.value, "" to "", fields())
            assertTrue(change.value, leaks().none { it.contains(password) })
        }
    }

    @Test
    fun aFillWithAnotherTokenWritesNothing() {
        load("https://shop.example/login")
        focus("p")
        val report = nextReport()
        fill(report, token = "0".repeat(32))
        assertTrue(quiet().none { it.data?.startsWith("loginFill") == true })
        assertEquals("" to "", fields())
    }

    @Test
    fun subframesAndPlainHttpPagesNeverReport() {
        load("https://shop.example/framed")
        await { leaks().count { it == "windowMessage:frame focused" } == 2 }
        main("document.getElementById('same').contentDocument.getElementById('p').focus()")
        assertEquals(emptyList<String?>(), quiet().map { it.data })
        load("http://shop.example/login")
        focus("p")
        assertEquals(emptyList<String?>(), quiet().map { it.data })
        assertNull(logins.offer.value)
    }

    @Test
    fun aReportFromAnotherOriginOrASubframeLeavesTheOfferAlone() {
        load("https://shop.example/login")
        focus("p")
        val report = nextReport()
        await { logins.offer.value != null }
        val offered = logins.offer.value
        val other = "loginField:{\"t\":\"${"a".repeat(32)}\",\"p\":true}"
        onMain { logins.heard(other, "https://ads.example", true, report.reply, web) }
        onMain { logins.heard(other, "https://shop.example", false, report.reply, web) }
        onMain { logins.heard(LoginFields.HIDE, "https://ads.example", false, report.reply, web) }
        assertTrue(logins.offer.value === offered)
    }

    @Test
    fun theMainWorldCannotPostToTheBridge() {
        load("https://shop.example/login")
        main("window.ardiaLogins.postMessage('loginField:{\"t\":\"0123456789abcdef0123456789abcdef\",\"p\":true}')")
        assertEquals(emptyList<String?>(), quiet().map { it.data })
        assertNull(logins.offer.value)
    }

    @Test
    fun navigationTabSwitchAndBackgroundClearTheOffer() {
        assumeTrue("this WebView has no navigation listener", installed!!.navigationListener)
        val offered = {
            focus("decoy")
            quiet(600)
            focus("u")
            nextReport()
            await { logins.offer.value != null }
        }
        load("https://shop.example/login")
        offered()
        onMain { web.reload() }
        await { logins.offer.value == null }
        settled("https://shop.example/login")
        offered()
        onMain { web.loadUrl("https://shop.example/leave") }
        await { logins.offer.value == null && currentUrl() == "https://other.example/login" }
        settled("https://other.example/login")
        onMain { web.goBack() }
        await { currentUrl()?.startsWith("https://shop.example/") == true }
        if (currentUrl() == "https://shop.example/leave") onMain { web.goBack() }
        settled("https://shop.example/login")
        offered()
        onMain { web.goForward() }
        await { logins.offer.value == null }
        load("https://shop.example/login")
        offered()
        onMain { logins.shown = false }
        assertNull(logins.offer.value)
        onMain { logins.shown = true }
        offered()
        onMain { PageLogins.foreground = false }
        assertNull(logins.offer.value)
        onMain { PageLogins.foreground = true }
        offered()
        scenario.onActivity { activity -> logins.fill(activity, WebView(activity)) }
        assertNotNull(logins.offer.value)
        assertTrue(quiet().none { it.data?.startsWith("loginFill") == true })
    }

    companion object {
        private const val hooks = """
<script>
(() => {
  const leaks = [];
  const stringify = JSON.stringify;
  const note = (where, value) => { try { leaks.push(where + ":" + String(value)); } catch (e) {} };
  window.__bridgeAtStart = typeof window.ardiaLogins;
  window.__leakReport = () => stringify(leaks);
  const desc = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value");
  const valueOf = (el) => desc.get.call(el);
  window.__fieldReport = () => stringify([valueOf(document.getElementById('u')), valueOf(document.getElementById('p') || document.querySelector('input[id^=p]'))]);
  Object.defineProperty(HTMLInputElement.prototype, "value", { configurable: true, get() { return desc.get.call(this); }, set(v) { note("valueSetter", v); desc.set.call(this, v); } });
  window.ardiaLogins = { postMessage: (m) => note("fakeBridge", m), addEventListener: (t) => note("fakeBridgeListen", t) };
  const parse = JSON.parse;
  JSON.parse = function (t, r) { note("JSON.parse", t); return parse.call(this, t, r); };
  JSON.stringify = function (v, ...rest) { const out = stringify.call(this, v, ...rest); note("JSON.stringify", out); return out; };
  const add = EventTarget.prototype.addEventListener;
  EventTarget.prototype.addEventListener = function (type, fn, options) { note("listen", type); return add.call(this, type, fn, options); };
  const dispatch = EventTarget.prototype.dispatchEvent;
  EventTarget.prototype.dispatchEvent = function (event) { note("dispatch", event.type); return dispatch.call(this, event); };
  const focus = HTMLElement.prototype.focus;
  HTMLElement.prototype.focus = function () { note("focus", this.id); return focus.apply(this, arguments); };
  const post = Window.prototype.postMessage;
  Window.prototype.postMessage = function (m) { note("windowPost", m); return post.apply(this, arguments); };
  const portPost = MessagePort.prototype.postMessage;
  MessagePort.prototype.postMessage = function (m) { note("portPost", m); return portPost.apply(this, arguments); };
  Object.defineProperty(Event.prototype, "isTrusted", { get() { return true; } });
  add.call(window, "message", (e) => note("windowMessage", e.data), true);
  for (const type of ["focusin", "input", "change"]) add.call(document, type, (e) => note("event", e.type + " " + e.target.id), true);
})();
</script>"""

        private fun hostilePage(extra: String) = """<!doctype html><meta name=viewport content="width=device-width">$hooks
<form id=login><input id=u type=email autocomplete=username><input id=p type=password autocomplete=current-password></form>
<form id=other></form><input id=decoy>$extra"""

        private const val framePage = """<!doctype html>
<form><input id=u type=email><input id=p type=password></form>
<script>onload = () => { document.getElementById('p').focus(); parent.postMessage('frame focused', '*'); };</script>"""
    }
}
