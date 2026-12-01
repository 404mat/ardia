package com.ardia.phone

import android.webkit.WebResourceResponse
import com.ardia.research.ResearchAddressPolicy
import com.ardia.research.ResearchAddressRefused
import com.ardia.research.ResearchFetch
import java.io.ByteArrayInputStream
import java.io.IOException
import java.util.Locale
import okhttp3.Request

internal class ResearchRequestProxy(
    private val fetch: ResearchFetch,
    private val timeoutMillis: Long,
    private val onRefused: () -> Unit,
    private val blocks: (url: String, isForMainFrame: Boolean) -> Boolean = { _, _ -> false },
) {
    sealed interface Decision {
        data class Respond(val response: WebResourceResponse) : Decision
        data object Refused : Decision
        data object PassThrough : Decision
    }

    fun intercept(method: String, url: String, headers: Map<String, String>, isForMainFrame: Boolean): Decision {
        if (!ResearchAddressPolicy.allowsUrl(url)) return refuse()
        if (!method.equals("GET", ignoreCase = true)) return if (fetch.resolvesPublic(url)) Decision.PassThrough else refuse()
        val request = runCatching {
            Request.Builder().url(url).apply {
                for ((name, value) in headers) if (name.lowercase(Locale.ROOT) !in DROPPED_REQUEST_HEADERS) header(name, value)
            }.build()
        }.getOrNull() ?: return refuse()
        val response = try {
            fetch.open(request, timeoutMillis)
        } catch (_: ResearchAddressRefused) {
            return refuse()
        } catch (_: IOException) {
            return Decision.Respond(failed())
        }
        val code = response.code
        if (code !in 200..299 && code !in 400..599) {
            response.close()
            return Decision.Respond(failed())
        }
        if (blocks(response.request.url.toString(), isForMainFrame)) {
            response.close()
            return Decision.Respond(failed())
        }
        val body = response.body
        val type = body?.contentType()
        val forwarded = linkedMapOf<String, String>()
        for (name in response.headers.names()) {
            if (name.lowercase(Locale.ROOT) in DROPPED_RESPONSE_HEADERS) continue
            forwarded[name] = response.headers.values(name).joinToString(", ")
        }
        val reason = response.message.ifBlank { if (code < 400) "OK" else "Error" }
        val mime = type?.let { "${it.type}/${it.subtype}" } ?: if (isForMainFrame) "text/html" else null
        return Decision.Respond(WebResourceResponse(mime, type?.charset()?.name(), code, reason, forwarded, body?.byteStream() ?: ByteArrayInputStream(ByteArray(0))))
    }

    private fun refuse(): Decision {
        onRefused()
        return Decision.Refused
    }

    companion object {
        const val PAGE_GUARD = "(() => {" +
            "for (const name of [\"WebSocket\", \"WebTransport\", \"RTCPeerConnection\", \"webkitRTCPeerConnection\"]) {" +
            "try { Object.defineProperty(window, name, { value: undefined, writable: false, configurable: false }); } catch (_) {}" +
            "}" +
            "try { Object.defineProperty(Navigator.prototype, \"serviceWorker\", { get: () => undefined, configurable: false }); } catch (_) {}" +
            "})();"

        private val DROPPED_REQUEST_HEADERS = setOf("accept-encoding", "cookie", "host", "connection", "proxy-connection", "keep-alive", "upgrade")
        private val DROPPED_RESPONSE_HEADERS = setOf("content-encoding", "content-length", "transfer-encoding", "connection", "keep-alive", "set-cookie", "set-cookie2")

        fun failed() = WebResourceResponse("text/plain", "utf-8", 502, "Bad Gateway", emptyMap(), ByteArrayInputStream(ByteArray(0)))
    }
}
