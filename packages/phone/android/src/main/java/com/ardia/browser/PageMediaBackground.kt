package com.ardia.browser

interface PageMediaAwayTarget {
    val pageId: String
    val isPrivate: Boolean

    fun leave(departure: Int, keepsPlaying: Boolean, sparesFullscreen: Boolean = false): Boolean

    fun returned()

    fun settingChanged(keepsPlaying: Boolean)
}

enum class PageMediaServiceOrder { Start, Promote, Stop }

data class PageMediaServiceState(val exists: Boolean, val foreground: Boolean)

class PageMediaBackground(
    private val settings: () -> PageMediaSettings,
    private val targets: () -> List<PageMediaAwayTarget>,
    private val clock: () -> Long,
    private val scheduleAt: (Long?) -> Unit,
    private val service: (PageMediaServiceOrder) -> Unit,
    private val serviceState: () -> PageMediaServiceState,
    private val session: (item: PageMediaSessionItem?, skipSeconds: Int) -> Unit,
    private val playingPages: (now: Long) -> Set<String>,
    private val lapsesAt: (pageId: String) -> Long?,
    private val outcome: (Map<String, Any?>) -> Unit,
) {
    private val nowPlaying = PageMediaNowPlaying()
    private var inFront = true
    private var departure = 0
    private var keptCheckAt: Long? = null
    private var idleSince: Long? = null
    private val askedAt = HashMap<PageMediaServiceOrder, Long>()

    val departures: Int get() = departure

    fun took(payload: Map<String, Any?>) {
        nowPlaying.take(payload)
        settle()
    }

    fun forgot(pageId: String) {
        nowPlaying.forget(pageId)
        settle()
    }

    fun serviceChanged() {
        settle()
    }

    fun left(sparing: String? = null) {
        if (!inFront) return
        inFront = false
        departure = if (departure >= Int.MAX_VALUE - 1) 1 else departure + 1
        val keeps = settings().keepsPlaying
        for (target in targets()) target.leave(departure, keeps, sparesFullscreen = target.pageId == sparing)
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
        val state = serviceState()
        var wakeAt: Long? = null
        when {
            !keeps -> {
                idleSince = null
                if (state.exists) ask(PageMediaServiceOrder.Stop, now)
            }
            front != null -> {
                idleSince = null
                if (inFront && front.playing) {
                    if (!state.exists) wakeAt = ask(PageMediaServiceOrder.Start, now)
                    else if (!state.foreground) wakeAt = ask(PageMediaServiceOrder.Promote, now)
                }
            }
            state.exists -> {
                val due = (idleSince ?: now.also { idleSince = it }) + STOP_AFTER_MS
                if (now >= due) ask(PageMediaServiceOrder.Stop, now) else wakeAt = due
            }
            else -> idleSince = null
        }
        session(if (keeps) front else null, settings().skipSeconds)
        val lapse = nowPlaying.playingPages().mapNotNull(lapsesAt).filter { it > now }.minOrNull()
        scheduleAt(listOfNotNull(keptCheckAt, wakeAt, lapse).minOrNull())
    }

    private fun ask(order: PageMediaServiceOrder, now: Long): Long? {
        val last = askedAt[order]
        if (order != PageMediaServiceOrder.Stop && last != null && now - last < ORDER_SPACING_MS) return last + ORDER_SPACING_MS
        askedAt[order] = now
        service(order)
        return if (order == PageMediaServiceOrder.Stop) null else now + ORDER_SPACING_MS
    }

    companion object {
        const val KEPT_PLAYING_CHECK_MS = 5_000L
        const val STOP_AFTER_MS = 10_000L
        const val ORDER_SPACING_MS = 2_000L
    }
}
