package com.ardia.logins

import android.webkit.WebView
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.Navigation
import androidx.webkit.NavigationListener
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature

object PageLoginScript {
    class Installed(val navigationListener: Boolean)

    fun install(web: WebView, attached: () -> Boolean, heard: (String?, String, Boolean, JavaScriptReplyProxy) -> Unit, navigated: () -> Unit): Installed? = runCatching {
        val world = WebViewCompat.getExecutionWorld(web, WORLD)
        WebViewCompat.addWebMessageListener(web, BRIDGE, setOf("*"), world) { _, message, origin, isMainFrame, reply ->
            if (!attached() || message.type != WebMessageCompat.TYPE_STRING) return@addWebMessageListener
            heard(message.data, origin.toString(), isMainFrame, reply)
        }
        WebViewCompat.addJavaScriptOnEvent(web, script, WebViewCompat.INJECTION_EVENT_DOCUMENT_START, setOf("*"), world)
        val listens = WebViewFeature.isFeatureSupported(WebViewFeature.NAVIGATION_LISTENER)
        if (listens) {
            WebViewCompat.addNavigationListener(web, object : NavigationListener {
                override fun onNavigationStarted(navigation: Navigation) {
                    if (attached() && !navigation.isSameDocument) navigated()
                }

                override fun onNavigationRedirected(navigation: Navigation) {
                    if (attached() && !navigation.isSameDocument) navigated()
                }

                override fun onNavigationCompleted(navigation: Navigation) {
                    if (attached() && !navigation.isSameDocument) navigated()
                }
            })
        }
        Installed(listens)
    }.getOrNull()

    const val WORLD = "ardia-logins"
    const val BRIDGE = "ardiaLogins"

    val script: String = """
(() => {
  if (window !== window.top || location.protocol !== "https:" || globalThis.__ardiaLoginFields) return;
  const bridge = globalThis.$BRIDGE;
  if (!bridge || typeof bridge.postMessage !== "function" || typeof bridge.addEventListener !== "function") return;
  globalThis.__ardiaLoginFields = true;
  const send = (message) => {
    try {
      bridge.postMessage(message);
    } catch (error) {}
  };
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  const token = Array.from(bytes, (b) => (b < 16 ? "0" : "") + b.toString(16)).join("");
  const visible = (el) => !!el && el.isConnected && !el.disabled && !el.readOnly && el.getClientRects().length > 0;
  const isCurrentPassword = (el) => !!el && el.tagName === "INPUT" && el.type === "password" && (el.getAttribute("autocomplete") || "").toLowerCase() !== "new-password";
  const passwordIn = (root) => Array.from((root || document).querySelectorAll("input[type=password]")).find((el) => visible(el) && isCurrentPassword(el)) || null;
  const usernameFor = (password) => {
    const scope = password.form || document;
    const fields = Array.from(scope.querySelectorAll("input")).filter((el) => visible(el) && /^(text|email|tel|)${'$'}/i.test(el.getAttribute("type") || "text"));
    return fields.filter((el) => el.compareDocumentPosition(password) & Node.DOCUMENT_POSITION_FOLLOWING).pop() || null;
  };
  const loginField = (el) => {
    if (!el || el.tagName !== "INPUT" || !visible(el)) return null;
    if (el.type === "password") return isCurrentPassword(el) ? { password: el, username: usernameFor(el), form: el.form, focused: el } : null;
    const password = passwordIn(el.form || document);
    if (!password) return null;
    return usernameFor(password) === el ? { password, username: el, form: password.form, focused: el } : null;
  };
  let active = null;
  let filling = false;
  const hide = () => {
    if (!active) return;
    active = null;
    send("loginField:hide");
  };
  addEventListener("focusin", (e) => {
    if (!e.isTrusted || filling) return;
    const found = loginField(e.target);
    if (!found) return hide();
    active = found;
    send("loginField:" + JSON.stringify({ t: token, p: e.target === found.password }));
  }, true);
  addEventListener("focusout", (e) => {
    if (!e.isTrusted || filling || !active || (e.target !== active.password && e.target !== active.username)) return;
    setTimeout(() => {
      const now = document.activeElement;
      if (active && now !== active.password && now !== active.username) hide();
    }, 0);
  }, true);
  addEventListener("pagehide", hide, true);
  const stillTheReportedField = (found) => {
    if (!found || !found.password.isConnected || !isCurrentPassword(found.password) || !visible(found.password)) return false;
    if (found.password.form !== found.form) return false;
    if (found.username && (!found.username.isConnected || found.username.form !== found.form || found.username.type === "password")) return false;
    const now = document.activeElement;
    return now === found.focused || now === found.password || now === found.username;
  };
  const put = (el, value) => {
    el.focus();
    el.value = value;
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
  };
  bridge.addEventListener("message", (event) => {
    const data = event && event.data;
    if (typeof data !== "string" || data.slice(0, 10) !== "loginFill:") return;
    let fill = null;
    try {
      fill = JSON.parse(data.slice(10));
    } catch (error) {
      return;
    }
    if (!fill || fill.t !== token || typeof fill.p !== "string" || !fill.p || typeof fill.u !== "string") return;
    const found = active;
    if (!stillTheReportedField(found)) {
      send("loginFillRefused:" + JSON.stringify({ t: token }));
      return;
    }
    filling = true;
    try {
      if (found.username && fill.u) put(found.username, fill.u);
      put(found.password, fill.p);
    } finally {
      filling = false;
      fill.p = "";
    }
    send("loginFilled:" + JSON.stringify({ t: token }));
  });
})();
""".trim()
}
