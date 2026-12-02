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
    private val service: (run: Boolean) -> Unit,
    private val session: (item: PageMediaSessionItem?, skipSeconds: Int) -> Unit,
    private val playingNow: (now: Long) -> Boolean,
    private val outcome: (Map<String, Any?>) -> Unit,
) {
    private val nowPlaying = PageMediaNowPlaying()
    private var inFront = true
    private var departure = 0
    private var keptCheckAt: Long? = null
    private var stopAt: Long? = null
    private var serviceRuns = false

    val departures: Int get() = departure

    val runsService: Boolean get() = serviceRuns

    fun took(payload: Map<String, Any?>) {
        nowPlaying.take(payload)
        settle()
    }

    fun forgot(pageId: String) {
        nowPlaying.forget(pageId)
        settle()
    }

    fun left() {
        if (!inFront) return
        inFront = false
        departure = if (departure >= Int.MAX_VALUE - 1) 1 else departure + 1
        val keeps = settings().keepsPlaying
        for (target in targets()) target.leave(departure, keeps)
        keptCheckAt = if (keeps && playingNow(clock())) clock() + KEPT_PLAYING_CHECK_MS else null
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
                if (!inFront && settings().keepsPlaying && playingNow(now)) {
                    outcome(mapOf("name" to PageMediaPublisher.WEB_VIDEO_EVENT, "outcome" to PageMediaAway.Outcome.PlayingInBackground.wire, "isPrivate" to targets().any { it.isPrivate }))
                }
            }
        }
        settle()
    }

    private fun settle() {
        val now = clock()
        val keeps = settings().keepsPlaying
        val front = nowPlaying.front()
        val wanted = keeps && front != null && (serviceRuns || (inFront && front.playing))
        when {
            !keeps -> stop()
            wanted -> {
                stopAt = null
                if (!serviceRuns) {
                    serviceRuns = true
                    service(true)
                }
            }
            serviceRuns -> {
                val due = stopAt ?: (now + STOP_AFTER_MS).also { stopAt = it }
                if (now >= due) stop()
            }
        }
        session(if (keeps) front else null, settings().skipSeconds)
        scheduleAt(listOfNotNull(keptCheckAt, stopAt.takeIf { serviceRuns }).minOrNull())
    }

    private fun stop() {
        stopAt = null
        if (!serviceRuns) return
        serviceRuns = false
        service(false)
    }

    companion object {
        const val KEPT_PLAYING_CHECK_MS = 5_000L
        const val STOP_AFTER_MS = 10_000L
    }
}
