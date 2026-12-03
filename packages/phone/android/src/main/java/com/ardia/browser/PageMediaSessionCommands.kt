package com.ardia.browser

internal class PageMediaSessionCommands(private val page: (String) -> WebViewPage?) {
    fun command(shown: PageMediaShown, name: String, seconds: Double?): Boolean =
        page(shown.pageId)?.media?.command(name, seconds, shown.playback, shown.frame) == true
}
