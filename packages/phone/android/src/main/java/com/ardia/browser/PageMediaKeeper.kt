package com.ardia.browser

class PageMediaKeeper {
    data class Claim(val playing: Boolean, val hasVideo: Boolean, val startedAt: Long, val pausedAt: Long?, val ended: Boolean = false)

    data class Kept(val firm: Set<String>, val whileMemoryAllows: Set<String>, val underPressure: Set<String>) {
        companion object {
            val NONE = Kept(emptySet(), emptySet(), emptySet())
        }
    }

    private class Heard(val claim: Claim, val at: Long, var askedAt: Long)

    private val claims = HashMap<String, Heard>()
    private val playAsked = HashMap<String, Long>()
    private val lingering = HashMap<String, Long>()

    fun claim(id: String, claim: Claim?, now: Long) {
        if (claim == null) {
            if (claims.remove(id)?.claim?.hasVideo == true) lingering[id] = now + LINGER_MS
            return
        }
        lingering.remove(id)
        claims[id] = Heard(claim, now, now)
        if (claim.playing) playAsked.remove(id)
    }

    fun take(id: String, heard: PageMediaIntake.Heard<*>, now: Long): Boolean {
        val frame = heard.frame
        val at = frame?.updatedAt ?: now
        if (heard.publish) {
            claim(id, frame?.let { Claim(it.report.state == PageMediaState.Playing, it.report.hasVideo, it.startedAt, it.pausedAt, ended(it.report)) }, at)
            return true
        }
        if (!heard.renewed) return false
        val held = claims[id] ?: return false
        claims[id] = Heard(held.claim, at, maxOf(held.askedAt, at))
        return true
    }

    fun lapsesAt(id: String): Long? = claims[id]?.takeIf { it.claim.playing }?.let { it.at + CLAIM_LIFETIME_MS }

    fun playingPages(now: Long): Set<String> = claims.entries.filter { fresh(it.value, now) }.map { it.key }.toSet()

    private fun holdAfterPause(claim: Claim): Long = if (claim.ended) LINGER_MS else PAUSED_FOR_MS

    private fun ended(report: PageMediaReport): Boolean {
        val duration = report.duration ?: return false
        return report.state == PageMediaState.Paused && report.position >= duration - ENDED_WITHIN_S
    }

    fun forget(id: String) {
        claims.remove(id)
        playAsked.remove(id)
        lingering.remove(id)
    }

    fun visibleHold(now: Long, keepsPlaying: Boolean): String? {
        lingering.entries.removeAll { it.value <= now }
        if (!keepsPlaying) return null
        val video = claims.entries.filter { it.value.claim.hasVideo }
        video.filter { fresh(it.value, now) }.maxByOrNull { it.value.claim.startedAt }?.let { return it.key }
        video.filter { !it.value.claim.playing && now - (it.value.claim.pausedAt ?: now) < holdAfterPause(it.value.claim) }
            .maxByOrNull { it.value.claim.pausedAt ?: 0L }?.let { return it.key }
        return lingering.maxByOrNull { it.value }?.key
    }

    private fun fresh(heard: Heard, now: Long): Boolean = heard.claim.playing && now - heard.at < CLAIM_LIFETIME_MS

    fun kept(now: Long): Kept {
        val firm = claims.entries
            .filter { fresh(it.value, now) }
            .sortedByDescending { it.value.claim.startedAt }
            .take(MOST_PLAYING)
            .map { it.key }
        val paused = claims.entries
            .filter { !it.value.claim.playing && now - (it.value.claim.pausedAt ?: now) < PAUSED_FOR_MS }
            .sortedByDescending { it.value.claim.pausedAt ?: 0L }
            .take(PAUSED_SLOTS)
            .map { it.key }
        return Kept(firm.toSet(), paused.toSet(), firm.take(1).toSet())
    }

    fun parks(id: String, now: Long): Boolean {
        val heard = claims[id]
        if (heard != null && heard.claim.hasVideo && id in kept(now).firm) return true
        return (playAsked[id] ?: Long.MIN_VALUE) > now
    }

    fun playAsked(id: String, now: Long) {
        playAsked[id] = now + PLAY_CONFIRM_MS
    }

    fun playRefused(id: String) {
        playAsked.remove(id)
    }

    fun refreshDue(now: Long): List<String> {
        val firm = kept(now).firm
        return firm.filter { id -> claims[id]?.let { now - maxOf(it.at, it.askedAt) >= REFRESH_MS } == true }
    }

    fun refreshed(id: String, now: Long) {
        claims[id]?.askedAt = now
    }

    fun nextCheckAt(now: Long): Long? {
        val times = ArrayList<Long>()
        val kept = kept(now)
        for ((id, heard) in claims) {
            if (fresh(heard, now)) times += heard.at + CLAIM_LIFETIME_MS
            if (id in kept.firm) times += maxOf(heard.at, heard.askedAt) + REFRESH_MS
            val pausedAt = heard.claim.pausedAt
            if (id in kept.whileMemoryAllows && pausedAt != null) times += pausedAt + PAUSED_FOR_MS
        }
        for (until in playAsked.values) if (until > now) times += until
        claims.values.filter { it.claim.hasVideo && !it.claim.playing && it.claim.pausedAt != null }.maxByOrNull { it.claim.pausedAt ?: 0L }?.claim?.let { held ->
            val until = (held.pausedAt ?: 0L) + holdAfterPause(held)
            if (until > now) times += until
        }
        for (until in lingering.values) if (until > now) times += until
        return times.minOrNull()
    }

    companion object {
        const val MOST_PLAYING = 2
        const val PAUSED_SLOTS = 2
        const val PAUSED_FOR_MS = 600_000L
        const val CLAIM_LIFETIME_MS = 60_000L
        const val REFRESH_MS = 20_000L
        const val PLAY_CONFIRM_MS = 3_000L
        const val LINGER_MS = 1_000L
        const val ENDED_WITHIN_S = 0.25
    }
}
