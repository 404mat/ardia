package com.ardia.browser

interface PageMediaAwayTarget {
    val pageId: String
    val isPrivate: Boolean

    fun leave(departure: Int, keepsPlaying: Boolean): Boolean

    fun returned()

    fun settingChanged(keepsPlaying: Boolean)
}

enum class PageMediaServiceOrder { Start, Promote, Stop }

data class PageMediaServiceState(val exists: Boolean, val foreground: Boolean)

data class PageMediaSoundingPage(val pageId: String, val isPrivate: Boolean)

internal class PageMediaBackground(
    private val settings: () -> PageMediaSettings,
    private val targets: () -> List<PageMediaAwayTarget>,
    private val clock: () -> Long,
    private val wallClock: () -> Double,
    private val scheduleAt: (Long?) -> Unit,
    private val service: (PageMediaServiceOrder) -> Unit,
    private val serviceState: () -> PageMediaServiceState,
    private val session: (item: PageMediaSessionItem?, skipSeconds: Int) -> Unit,
    private val sound: () -> SoundHold.State,
    private val soundingPages: () -> List<PageMediaSoundingPage>,
) {
    private val nowPlaying = PageMediaNowPlaying()
    private var inFront = true
    private var departure = 0
    private val askedAt = HashMap<PageMediaServiceOrder, Long>()
    private var shownPlaying: PageMediaSessionItem? = null

    val departures: Int get() = departure

    val isInFront: Boolean get() = inFront

    fun took(payload: Map<String, Any?>) {
        nowPlaying.take(payload)
        (payload["pageId"] as? String)?.let(::reckon)
        settle()
    }

    fun forgot(pageId: String) {
        nowPlaying.forget(pageId)
        reckon(pageId)
        settle()
    }

    private fun reckon(pageId: String) {
        if (nowPlaying.of(pageId) == null && shownPlaying?.pageId == pageId) shownPlaying = null
    }

    fun serviceChanged() {
        settle()
    }

    fun soundChanged() {
        settle()
    }

    fun left() {
        if (!inFront) return
        inFront = false
        departure = if (departure >= Int.MAX_VALUE - 1) 1 else departure + 1
        val keeps = settings().keepsPlaying
        for (target in targets()) target.leave(departure, keeps)
        settle()
    }

    fun cameBack() {
        if (inFront) return
        inFront = true
        for (target in targets()) target.returned()
        settle()
    }

    fun settingsChanged(keepsPlayingChanged: Boolean) {
        if (keepsPlayingChanged) {
            val keeps = settings().keepsPlaying
            for (target in targets()) target.settingChanged(keeps)
        }
        settle()
    }

    fun fire() {
        settle()
    }

    private fun shown(sound: SoundHold.State): PageMediaSessionItem? {
        when (sound) {
            SoundHold.State.Heard -> {
                val sounding = soundingPages()
                val heard = sounding.map { it.pageId }.toSet()
                val playing = nowPlaying.front { it.playing && it.pageId in heard } ?: sounding.firstOrNull()?.let(::plain)
                val keepsItsRecord = playing?.bare == true && shownPlaying?.let { !it.bare && it.pageId == playing.pageId } == true
                if (playing != null && !keepsItsRecord) shownPlaying = playing
                return playing
            }
            SoundHold.State.Lingering -> {
                val kept = shownPlaying?.let { if (it.playing) stopped(it).also { frozen -> shownPlaying = frozen } else it } ?: return null
                return nowPlaying.of(kept.pageId)?.takeIf { !it.playing && !kept.bare && it.frame == kept.frame && it.playback == kept.playback } ?: kept
            }
            SoundHold.State.Down -> {
                shownPlaying = null
                return null
            }
        }
    }

    private fun stopped(item: PageMediaSessionItem): PageMediaSessionItem {
        val now = wallClock()
        val moved = ((now - item.sampledAtWallMs).coerceAtLeast(0.0) * item.rate).toLong()
        val position = (item.positionMs + moved).let { at -> item.durationMs?.let { at.coerceAtMost(it) } ?: at }
        return item.copy(playing = false, positionMs = position, sampledAtWallMs = now)
    }

    private fun plain(page: PageMediaSoundingPage): PageMediaSessionItem =
        PageMediaSessionItem(page.pageId, page.isPrivate, true, false, "", "", null, null, 0, 0f, wallClock(), wallClock(), false, false, bare = true)

    private fun settle() {
        val now = clock()
        val keeps = settings().keepsPlaying
        val sound = sound()
        val state = serviceState()
        var wakeAt: Long? = null
        when {
            !keeps || sound == SoundHold.State.Down -> if (state.exists) ask(PageMediaServiceOrder.Stop, now)
            sound == SoundHold.State.Heard && inFront ->
                wakeAt = if (!state.exists) ask(PageMediaServiceOrder.Start, now) else if (!state.foreground) ask(PageMediaServiceOrder.Promote, now) else null
        }
        if (!keeps) shownPlaying = null
        session(if (keeps) shown(sound) else null, settings().skipSeconds)
        scheduleAt(wakeAt)
    }

    private fun ask(order: PageMediaServiceOrder, now: Long): Long? {
        val last = askedAt[order]
        if (order != PageMediaServiceOrder.Stop && last != null && now - last < ORDER_SPACING_MS) return last + ORDER_SPACING_MS
        askedAt[order] = now
        service(order)
        return if (order == PageMediaServiceOrder.Stop) null else now + ORDER_SPACING_MS
    }

    companion object {
        const val ORDER_SPACING_MS = 2_000L
    }
}
