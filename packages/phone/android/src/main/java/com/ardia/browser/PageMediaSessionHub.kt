package com.ardia.browser

import java.util.concurrent.CopyOnWriteArraySet

object PageMediaSessionHub {
    @Volatile
    var item: PageMediaSessionItem? = null
        private set

    @Volatile
    var skipSeconds: Int = PageMediaSettingsStore.STANDARD_SKIP
        private set

    @Volatile
    var host: (String) -> String = { "" }

    @Volatile
    var pageTitle: (String) -> String = { "" }

    @Volatile
    var command: (pageId: String, name: String, seconds: Double?) -> Boolean = { _, _, _ -> false }

    @Volatile
    var serviceEvents: (PageMediaServiceEvent) -> Unit = { }

    @Volatile
    var mediaId: String = "ardia-media-0"
        private set

    private var mediaCount = 0

    private val watchers = CopyOnWriteArraySet<() -> Unit>()

    fun publish(next: PageMediaSessionItem?, skip: Int) {
        if (next == item && skip == skipSeconds) return
        if (next != null && next.pageId != item?.pageId) {
            mediaCount = if (mediaCount >= Int.MAX_VALUE - 1) 1 else mediaCount + 1
            mediaId = "ardia-media-$mediaCount"
        }
        item = next
        skipSeconds = skip
        for (watcher in watchers) watcher()
    }

    fun watch(watcher: () -> Unit) {
        watchers += watcher
    }

    fun unwatch(watcher: () -> Unit) {
        watchers -= watcher
    }

    fun view(nowWallMs: Double): PageMediaSessionView? = item?.let { PageMediaSessionView.of(it, skipSeconds, host, pageTitle, nowWallMs) }

    fun send(name: String, seconds: Double? = null): Boolean {
        val pageId = item?.pageId ?: return false
        return command(pageId, name, seconds)
    }
}

enum class PageMediaServiceEvent { Created, Destroyed, Refused }
