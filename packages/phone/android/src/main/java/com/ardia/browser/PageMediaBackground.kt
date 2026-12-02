package com.ardia.browser

interface PageMediaAwayTarget {
    val pageId: String
    val isPrivate: Boolean

    fun leave(departure: Int, keepsPlaying: Boolean): Boolean

    fun returned()

    fun settingChanged(keepsPlaying: Boolean)
}

class PageMediaBackground(
    private val settings: () -> PageMediaSettings,
    private val targets: () -> List<PageMediaAwayTarget>,
    private val clock: () -> Long,
    private val scheduleAt: (Long?) -> Unit,
    private val service: (run: Boolean) -> Boolean,
    private val session: (item: PageMediaSessionItem?, skipSeconds: Int) -> Unit,
    private val playingPages: (now: Long) -> Set<String>,
    private val lapsesAt: (pageId: String) -> Long?,
    private val outcome: (Map<String, Any?>) -> Unit,
) {
    private val nowPlaying = PageMediaNowPlaying()
    private var inFront = true
    private var departure = 0
    private var keptCheckAt: Long? = null
    private var stopAt: Long? = null
    private var serviceAlive = false
    private var startAsked = false
    private var stopAsked = false

    val departures: Int get() = departure

    val runsService: Boolean get() = serviceAlive

    fun took(payload: Map<String, Any?>) {
        nowPlaying.take(payload)
        settle()
    }

    fun forgot(pageId: String) {
        nowPlaying.forget(pageId)
        settle()
    }

    fun serviceCreated() {
        serviceAlive = true
        startAsked = false
        stopAsked = false
        settle()
    }

    fun serviceDestroyed() {
        serviceAlive = false
        startAsked = false
        stopAsked = false
        settle()
    }

    fun serviceRefused() {
        serviceAlive = false
        startAsked = false
        settle()
    }

    fun left() {
        if (!inFront) return
        inFront = false
        departure = if (departure >= Int.MAX_VALUE - 1) 1 else departure + 1
        val keeps = settings().keepsPlaying
        for (target in targets()) target.leave(departure, keeps)
        keptCheckAt = if (keeps && playingPages(clock()).isNotEmpty()) clock() + KEPT_PLAYING_CHECK_MS else null
        settle()
    }

    fun cameBack() {
        if (inFront) return
        inFront = true
        keptCheckAt = null
        for (target in targets()) target.returned()
        settle()
    }

    fun settingsChanged(keepsPlayingChanged: Boolean) {
        if (keepsPlayingChanged) {
            val keeps = settings().keepsPlaying
            for (target in targets()) target.settingChanged(keeps)
            if (!keeps) keptCheckAt = null
        }
        settle()
    }

    fun fire() {
        val now = clock()
        keptCheckAt?.let { at ->
            if (now >= at) {
                keptCheckAt = null
                val playing = playingPages(now)
                if (!inFront && settings().keepsPlaying && playing.isNotEmpty()) {
                    val private = targets().any { it.pageId in playing && it.isPrivate }
                    outcome(mapOf("name" to PageMediaPublisher.WEB_VIDEO_EVENT, "outcome" to PageMediaAway.Outcome.PlayingInBackground.wire, "isPrivate" to private))
                }
            }
        }
        settle()
    }

    private fun valid(item: PageMediaSessionItem, now: Long): Boolean = !item.playing || (lapsesAt(item.pageId)?.let { now < it } ?: false)

    private fun settle() {
        val now = clock()
        val keeps = settings().keepsPlaying
        val front = nowPlaying.front { valid(it, now) }
        val playing = front?.playing == true
        val running = (serviceAlive && !stopAsked) || startAsked
        when {
            !keeps -> stop()
            front != null && (running || (inFront && playing)) -> {
                stopAt = null
                if (!running && inFront && playing) {
                    stopAsked = false
                    startAsked = service(true)
                }
            }
            running -> {
                val due = stopAt ?: (now + STOP_AFTER_MS).also { stopAt = it }
                if (now >= due) stop()
            }
        }
        session(if (keeps) front else null, settings().skipSeconds)
        val lapse = nowPlaying.playingPages().mapNotNull(lapsesAt).filter { it > now }.minOrNull()
        scheduleAt(listOfNotNull(keptCheckAt, stopAt.takeIf { running }, lapse).minOrNull())
    }

    private fun stop() {
        stopAt = null
        if ((!serviceAlive || stopAsked) && !startAsked) return
        startAsked = false
        stopAsked = true
        service(false)
    }

    companion object {
        const val KEPT_PLAYING_CHECK_MS = 5_000L
        const val STOP_AFTER_MS = 10_000L
    }
}
