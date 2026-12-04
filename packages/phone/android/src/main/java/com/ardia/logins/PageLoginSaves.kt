package com.ardia.logins

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import com.ardia.browser.R
import com.ardia.phone.PendingCounts
import com.ardia.sync.SyncController
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

interface LoginSaveHost {
    fun offering(origin: String): Boolean

    fun seal(origin: String, username: String, password: CharArray): String?

    fun stored(origin: PageOrigin): List<StoredSeal>?

    fun save(origin: String, username: String, sealed: String, done: (Boolean) -> Unit)

    fun never(origin: String)

    fun count(field: String)

    fun failed()
}

class SystemLoginSaveHost(context: Context, private val tabId: String?, private val counter: (String) -> Unit) : LoginSaveHost {
    private val app = context.applicationContext ?: context
    private val main by lazy { Handler(Looper.getMainLooper()) }

    private val settings: LoginSaveSettings get() = LoginSaveSettings.shared(app)

    override fun offering(origin: String): Boolean = runCatching {
        SyncController.active?.savesLogins == true && LoginStore.supported(app) && LoginStore.switchedOn(app) && settings.offers() && !settings.isNever(origin)
    }.getOrDefault(false)

    override fun seal(origin: String, username: String, password: CharArray): String? = SyncController.active?.sealLogin(origin, username, password)

    override fun stored(origin: PageOrigin): List<StoredSeal>? = runCatching { LoginStore.shared(app).seals(origin) }.getOrNull()

    override fun save(origin: String, username: String, sealed: String, done: (Boolean) -> Unit) {
        val sync = SyncController.active?.takeIf { it.savesLogins } ?: return done(false)
        sync.saveLogin(origin, username, sealed, { tabId?.let { com.ardia.phone.PhoneSync.source(app).profileOf(it) } }) { saved -> main.post { done(saved) } }
    }

    override fun never(origin: String) {
        Thread({
            settings.addNever(origin)
            LoginStore.changed()
        }, "ardia-logins-never").start()
    }

    override fun count(field: String) = counter(field)

    override fun failed() {
        runCatching { android.widget.Toast.makeText(app, R.string.ardia_logins_save_failed, android.widget.Toast.LENGTH_LONG).show() }
    }
}

class PageLoginSaves(
    private val isPrivate: Boolean,
    private val committedUrl: () -> String?,
    private val host: LoginSaveHost,
    private val visible: (Any?) -> Boolean,
    private val clock: () -> Long = SystemClock::elapsedRealtime,
    private val later: (Long, () -> Unit) -> Unit = { delay, work -> Handler(Looper.getMainLooper()).postDelayed(work, delay) },
) {
    class Ask internal constructor(val kind: SaveKind, val origin: String, val username: String, internal val sealed: String) {
        internal var counted = false
    }

    private class Pending(val token: String, val id: String, val origin: PageOrigin, val username: String, val password: CharArray, val at: Long)

    private val mutableAsk = MutableStateFlow<Ask?>(null)
    val ask: StateFlow<Ask?> = mutableAsk.asStateFlow()
    private var pending: Pending? = null
    private val submits = ArrayDeque<Long>()

    val holdsPassword: Boolean get() = pending != null

    fun heard(data: String?, frameOrigin: String, isMainFrame: Boolean, view: Any?): Boolean {
        if (!LoginSubmits.isSubmit(data)) return false
        if (isPrivate || !isMainFrame) return true
        LoginSubmits.gone(data)?.let { gone ->
            fieldGone(gone, frameOrigin, view)
            return true
        }
        val submission = LoginSubmits.parse(data) ?: return true
        var kept = false
        try {
            val origin = LoginFields.pageOrigin(committedUrl(), frameOrigin) ?: return true
            if (!visible(view) || !accepts() || !host.offering(origin.serialized)) return true
            wipe()
            val held = Pending(submission.token, submission.id, origin, submission.username, submission.password, clock())
            pending = held
            kept = true
            later(WINDOW_MILLIS) { if (pending === held) wipe() }
        } finally {
            if (!kept) submission.password.fill('\u0000')
        }
        return true
    }

    private fun fieldGone(gone: LoginSubmitGone, frameOrigin: String, view: Any?) {
        val waiting = pending ?: return
        if (waiting.token != gone.token || waiting.id != gone.id) return
        if (LoginFields.pageOrigin(committedUrl(), frameOrigin) != waiting.origin) return
        decide(waiting, view)
    }

    fun committed(view: Any?) {
        val waiting = pending ?: return
        decide(waiting, view)
    }

    private fun decide(waiting: Pending, view: Any?) {
        pending = null
        try {
            if (clock() - waiting.at > WINDOW_MILLIS || !visible(view)) return
            val origin = waiting.origin.serialized
            if (!host.offering(origin)) return
            val sealed = host.seal(origin, waiting.username, waiting.password) ?: return
            val kind = LoginSaving.decide(waiting.username, sealed, host.stored(waiting.origin)) ?: return
            mutableAsk.value = Ask(kind, origin, waiting.username, sealed)
        } finally {
            waiting.password.fill('\u0000')
        }
    }

    fun shown(ask: Ask) {
        if (mutableAsk.value !== ask || ask.counted) return
        ask.counted = true
        host.count(PendingCounts.PASSWORDS_SAVE_OFFERED)
    }

    fun answer(ask: Ask, answer: SaveAnswer) {
        if (mutableAsk.value !== ask) return
        mutableAsk.value = null
        when (answer) {
            SaveAnswer.NOT_NOW -> Unit
            SaveAnswer.NEVER -> {
                if (ask.kind != SaveKind.SAVE) return
                host.never(ask.origin)
                host.count(PendingCounts.PASSWORDS_SAVE_NEVER)
            }
            SaveAnswer.SAVE -> host.save(ask.origin, ask.username, ask.sealed) { saved ->
                if (saved) {
                    host.count(if (ask.kind == SaveKind.UPDATE) PendingCounts.PASSWORDS_UPDATED else PendingCounts.PASSWORDS_SAVED)
                } else {
                    host.count(PendingCounts.PASSWORDS_SAVE_FAILED)
                    host.failed()
                }
            }
        }
    }

    fun dropAsk() {
        mutableAsk.value = null
    }

    fun forget() {
        dropAsk()
        wipe()
    }

    private fun wipe() {
        pending?.password?.fill('\u0000')
        pending = null
    }

    private fun accepts(): Boolean {
        val now = clock()
        while (submits.isNotEmpty() && now - submits.first() > RATE_WINDOW_MILLIS) submits.removeFirst()
        if (submits.size >= MOST_SUBMITS) return false
        submits.addLast(now)
        return true
    }

    companion object {
        const val WINDOW_MILLIS = 60_000L
        private const val RATE_WINDOW_MILLIS = 10_000L
        private const val MOST_SUBMITS = 5
    }
}
