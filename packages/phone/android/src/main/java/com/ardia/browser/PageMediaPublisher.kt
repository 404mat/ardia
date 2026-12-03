package com.ardia.browser

class PageMediaPublisher<R : Any>(
    private val pageId: String,
    private val isPrivate: Boolean,
    private val clock: () -> Long,
    private val wallClock: () -> Double,
    private val timers: (timer: Timer, at: Long?) -> Unit,
    private val post: (reply: R, message: String) -> Boolean,
    private val heardBy: (pageId: String, heard: PageMediaIntake.Heard<*>) -> Unit,
    private val emit: (Map<String, Any?>) -> Unit,
) {
    enum class Timer { Settle, AskAgain, Event }

    private val intake = PageMediaIntake<R>()
    private val events = PageMediaEvents<Map<String, Any?>>()
    private var generation = 0
    private var shownState: Any? = PageMediaState.None.wire

    val currentGeneration: Int get() = generation

    fun heard(data: String?, reply: R, from: Int, fromTop: Boolean = false): Boolean {
        if (data == null || !data.startsWith(PageMediaScript.PREFIX)) return false
        if (from != generation || data.length > PageMediaMessage.LONGEST_MESSAGE + PageMediaScript.PREFIX.length) return true
        deliver(intake.offer(reply, data, clock(), wallClock(), fromTop))
        return true
    }

    fun fire(timer: Timer) {
        val now = clock()
        when (timer) {
            Timer.Settle -> deliver(intake.settle(now))
            Timer.AskAgain -> {
                for (order in intake.owedOrders(now)) post(order.reply, order.message)
                scheduleIntake()
            }
            Timer.Event -> {
                events.due(now)?.let(::show)
                timers(Timer.Event, events.dueAt)
            }
        }
    }

    fun transferring() {
        intake.frames.transferring(clock() + TRANSFER_MS)
    }

    fun command(name: String, seconds: Double?): Boolean {
        val order = intake.frames.order(name, seconds) ?: return false
        intake.answerExpected(clock() + ANSWER_WINDOW_MS)
        return post(order.reply, order.message)
    }

    fun refresh(): Boolean {
        val order = intake.frames.refreshOrder() ?: return false
        return post(order.reply, order.message)
    }

    fun ended() {
        generation += 1
        events.clear()
        for (timer in Timer.values()) timers(timer, null)
        val heard = intake.end()
        if (heard.publish) heardBy(pageId, heard)
        if (shownState != PageMediaState.None.wire) show(payload(pageId, isPrivate, null))
    }

    private fun show(event: Map<String, Any?>) {
        emit(event)
        shownState = event["state"]
    }

    private fun deliver(result: PageMediaIntake.Heard<R>?) {
        scheduleIntake()
        result ?: return
        if (!result.publish && !result.renewed) return
        heardBy(pageId, result)
        if (!result.publish) return
        events.offer(payload(pageId, isPrivate, result.frame), clock())?.let(::show)
        timers(Timer.Event, events.dueAt)
    }

    private fun scheduleIntake() {
        timers(Timer.Settle, intake.settleAt)
        timers(Timer.AskAgain, intake.owedAt(clock()))
    }

    companion object {
        const val EVENT = "pages.media"
        const val ANSWER_WINDOW_MS = 3_000L
        const val TRANSFER_MS = 600L

        fun payload(pageId: String, isPrivate: Boolean, frame: PageMediaFrames.Frame<*>?): Map<String, Any?> {
            val report = frame?.report ?: return mapOf("name" to EVENT, "pageId" to pageId, "state" to PageMediaState.None.wire, "isPrivate" to isPrivate)
            return mapOf(
                "name" to EVENT,
                "pageId" to pageId,
                "state" to report.state.wire,
                "isPrivate" to isPrivate,
                "hasVideo" to report.hasVideo,
                "title" to report.title,
                "artist" to report.artist,
                "artworkUrl" to report.artworkUrl,
                "duration" to report.duration,
                "position" to report.position,
                "rate" to report.rate,
                "at" to frame.updatedWallMs,
                "startedAt" to frame.startedWallMs,
                "canPrevious" to report.canPrevious,
                "canNext" to report.canNext,
                "canPictureInPicture" to false,
                "inPictureInPicture" to false,
            )
        }
    }
}
