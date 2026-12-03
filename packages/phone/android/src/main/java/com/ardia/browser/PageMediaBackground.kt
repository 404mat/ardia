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
    private var provenance: PageMediaSessionItem? = null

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

    fun playRefused(pageId: String, playback: Int?) {
        val held = provenance ?: return
        if (held.pageId != pageId || (playback != null && held.playback != playback)) return
        provenance = null
        settle()
    }

    private fun reckon(pageId: String) {
        val record = nowPlaying.of(pageId)
        if (record == null && shownPlaying?.pageId == pageId) shownPlaying = null
        val shown = shownPlaying
        if (shown != null && shown.pageId == pageId && !shown.bare && record != null && !record.playing && !record.ended && record.playback > 0 && record.playback == shown.playback) {
            provenance = record
            return
        }
        val held = provenance ?: return
        if (held.pageId != pageId) return
        if (record == null || record.playing || record.ended || record.playback != held.playback) provenance = null else provenance = record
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
                if (playing != null) shownPlaying = playing
                val held = provenance
                if (playing != null && held != null && (held.pageId != playing.pageId || (!playing.bare && held.playback != playing.playback))) provenance = null
                return playing
            }
            SoundHold.State.Lingering -> {
                provenance?.let { return it.copy(resumable = true) }
                return shownPlaying?.copy(playing = false, resumable = false)
            }
            SoundHold.State.Down -> {
                shownPlaying = null
                provenance = null
                return null
            }
        }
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
        if (!keeps) {
            shownPlaying = null
            provenance = null
        }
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
