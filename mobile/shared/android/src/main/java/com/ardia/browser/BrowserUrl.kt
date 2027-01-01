package com.ardia.browser

object BrowserUrl {
    const val BROWSE_SCHEME = "ardia"

    fun scheme(url: String): String? {
        val end = url.indexOf(':')
        if (end <= 0) return null
        val scheme = url.substring(0, end)
        if (!scheme[0].isLetter() || scheme.any { !it.isLetterOrDigit() && it != '+' && it != '-' && it != '.' }) return null
        return scheme.lowercase()
    }

    private fun isWebAuthorityScheme(scheme: String): Boolean =
        scheme == "http" || scheme == "https" || scheme == "ws" || scheme == "wss" || scheme == "ftp"

    private fun authorityStart(url: String, scheme: String): Int? {
        var start = scheme.length + 1
        if (!url.startsWith("//", start)) return null
        start += 2
        if (isWebAuthorityScheme(scheme)) {
            while (start < url.length && (url[start] == '/' || url[start] == '\\')) start++
        }
        return start
    }

    fun rawHost(url: String): String? {
        val scheme = scheme(url) ?: return null
        val start = authorityStart(url, scheme) ?: return null
        var end = start
        while (end < url.length && url[end] != '/' && url[end] != '?' && url[end] != '#' && url[end] != '\\') end++
        var authority = url.substring(start, end)
        val at = authority.lastIndexOf('@')
        if (at >= 0) authority = authority.substring(at + 1)
        val host = if (authority.startsWith("[")) {
            authority.substring(0, (authority.indexOf(']').takeIf { it > 0 } ?: (authority.length - 1)) + 1)
        } else {
            authority.substringBefore(':')
        }
        return host.lowercase().trimEnd('.').ifEmpty { null }
    }

    fun host(url: String): String? = rawHost(url)?.removePrefix("www.")?.ifEmpty { null }

    fun path(url: String): String {
        val scheme = scheme(url) ?: return ""
        val start = authorityStart(url, scheme) ?: return ""
        rawHost(url) ?: return ""
        val hostEnd = url.indexOfAny(charArrayOf('/', '\\', '?', '#'), start)
        if (hostEnd < 0 || (url[hostEnd] != '/' && url[hostEnd] != '\\')) return "/"
        val end = url.indexOfAny(charArrayOf('?', '#'), hostEnd).takeIf { it >= 0 } ?: url.length
        return if (url[hostEnd] == '\\') "/" + url.substring(hostEnd + 1, end) else url.substring(hostEnd, end)
    }

    fun withoutFragment(url: String): String = url.substringBefore('#')

    fun isSecure(url: String?): Boolean = url != null && scheme(url) == "https"

    fun isWeb(url: String?): Boolean = url != null && scheme(url).let { it == "http" || it == "https" }
}
