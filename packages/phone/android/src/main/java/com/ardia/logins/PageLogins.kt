package com.ardia.logins

import android.app.Activity
import android.content.Context
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.os.SystemClock
import android.security.keystore.KeyPermanentlyInvalidatedException
import androidx.webkit.JavaScriptReplyProxy
import com.ardia.browser.R
import com.ardia.phone.PendingCounts
import com.ardia.phone.UsageConsent
import com.ardia.sync.SyncController
import java.util.WeakHashMap
import javax.crypto.Cipher
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

class PageLogins(
    private val context: Context,
    private val committedUrl: () -> String?,
    private val store: () -> LoginStore = { LoginStore.shared(context) },
    private val clock: () -> Long = SystemClock::uptimeMillis,
) {
    class Offer internal constructor(
        val origin: PageOrigin,
        val count: Int,
        internal val token: String,
        internal val reply: JavaScriptReplyProxy,
        internal val page: Long,
        internal val view: Any,
    )

    private class Pending(val token: String, val via: String)

    private val mutableOffer = MutableStateFlow<Offer?>(null)
    val offer: StateFlow<Offer?> = mutableOffer.asStateFlow()
    private var page = 0L
    private var filling: CancellationSignal? = null
    private var pending: Pending? = null
    private var lastReport: Pair<String, Long>? = null
    private val reports = ArrayDeque<Long>()

    @Volatile
    var shown: Boolean = false
        set(value) {
            field = value
            if (!value) clear()
        }

    init {
        synchronized(live) { live[this] = Unit }
    }

    fun heard(data: String?, frameOrigin: String, isMainFrame: Boolean, reply: JavaScriptReplyProxy, view: Any): Boolean {
        if (!LoginFields.isReport(data)) return false
        if (!isMainFrame) return true
        LoginFields.ack(data)?.let { (token, wrote) ->
            acknowledged(token, wrote)
            return true
        }
        if (data == LoginFields.HIDE) {
            if (mutableOffer.value?.reply === reply && filling == null) mutableOffer.value = null
            return true
        }
        val report = LoginFields.parse(data) ?: return true
        if (!accepts(report)) return true
        val origin = LoginFields.pageOrigin(committedUrl(), frameOrigin) ?: return true
        val logins = store()
        if (!logins.ready()) return true.also { notReady(logins) }
        val entries = logins.offers(origin)
        lab("field focused (password ${report.password}): ${entries.size} login(s) for this exact origin")
        if (entries.isEmpty()) {
            if (mutableOffer.value?.origin == origin && filling == null) mutableOffer.value = null
            return true
        }
        if (filling != null) return true
        mutableOffer.value = Offer(origin, entries.size, report.token, reply, page, view)
        return true
    }

    private fun accepts(report: LoginFieldReport): Boolean {
        val now = clock()
        val key = report.token + report.password
        val last = lastReport
        if (last != null && last.first == key && now - last.second < SAME_REPORT_MILLIS) return false
        while (reports.isNotEmpty() && now - reports.first() > WINDOW_MILLIS) reports.removeFirst()
        if (reports.size >= MOST_REPORTS) return false
        reports.addLast(now)
        lastReport = key to now
        return true
    }

    private fun notReady(logins: LoginStore) {
        clear()
        Thread { logins.reconcile() }.start()
    }

    fun navigated() {
        page++
        clear()
    }

    fun clear() {
        filling?.cancel()
        filling = null
        mutableOffer.value = null
    }

    private fun current(offer: Offer, view: Any?): Boolean =
        shown && foreground && mutableOffer.value === offer && offer.page == page && view === offer.view && (view as? android.view.View)?.isShown == true &&
            PageOrigin.ofUrl(committedUrl()) == offer.origin

    fun fill(activity: Activity, view: Any?) {
        val offer = mutableOffer.value ?: return
        if (filling != null || !current(offer, view)) return
        val logins = store()
        if (!logins.ready()) return notReady(logins)
        val entries = LoginFields.offered(offer.origin, logins.offers(offer.origin))
        val activation = entries.firstOrNull()?.activation ?: return clear()
        if (entries.any { it.activation != activation }) return clear()
        val cipher = try {
            logins.keys.decrypter(activation)
        } catch (invalidated: KeyPermanentlyInvalidatedException) {
            notReady(logins)
            SyncController.active?.refreshLogins()
            return
        } catch (other: Exception) {
            count(PendingCounts.AUTOFILL_AUTH_FAILED)
            return
        }
        val cancellation = CancellationSignal()
        filling = cancellation
        val prompt = BiometricPrompt.Builder(activity)
            .setTitle(activity.getString(R.string.ardia_logins_prompt_title))
            .setSubtitle(offer.origin.serialized)
            .apply {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    setAllowedAuthenticators(KeystoreLoginKeys.AUTHENTICATORS)
                } else {
                    setNegativeButton(activity.getString(android.R.string.cancel), activity.mainExecutor) { _, _ -> ended(cancellation, PendingCounts.AUTOFILL_AUTH_CANCELLED) }
                }
            }
            .build()
        val callback = object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                val authorized = result.cryptoObject?.cipher
                if (authorized == null || filling !== cancellation || !current(offer, view)) return ended(cancellation, null)
                choose(activity, offer, view, entries, authorized, cancellation)
            }

            override fun onAuthenticationError(errorCode: Int, errString: CharSequence?) =
                ended(cancellation, if (errorCode in CANCELLED_CODES) PendingCounts.AUTOFILL_AUTH_CANCELLED else PendingCounts.AUTOFILL_AUTH_FAILED)
        }
        try {
            prompt.authenticate(BiometricPrompt.CryptoObject(cipher), cancellation, activity.mainExecutor, callback)
        } catch (error: Exception) {
            ended(cancellation, PendingCounts.AUTOFILL_AUTH_FAILED)
        }
    }

    private fun choose(activity: Activity, offer: Offer, view: Any?, entries: List<LoginEntry>, authorized: Cipher, cancellation: CancellationSignal) {
        if (entries.size == 1) return put(offer, view, entries[0], authorized, cancellation, PendingCounts.AUTOFILL_FILLS_SUGGESTION)
        if (activity.isFinishing || activity.isDestroyed) return ended(cancellation, null)
        val picker = LoginPicker.show(activity, offer.origin.serialized, entries, onPick = { entry ->
            put(offer, view, entry, authorized, cancellation, PendingCounts.AUTOFILL_FILLS_LIST)
        }, onDismiss = {
            if (filling === cancellation) ended(cancellation, PendingCounts.AUTOFILL_AUTH_CANCELLED)
        })
        cancellation.setOnCancelListener { picker?.dismiss() }
        if (picker == null) ended(cancellation, null)
    }

    private fun put(offer: Offer, view: Any?, entry: LoginEntry, authorized: Cipher, cancellation: CancellationSignal, via: String) {
        if (filling !== cancellation || cancellation.isCanceled || !current(offer, view) || !offer.origin.admits(entry.origin)) return ended(cancellation, null)
        val sent = store().dispatch(entry, authorized) { password ->
            if (filling !== cancellation || !current(offer, view)) return@dispatch null
            runCatching { offer.reply.postMessage(LoginFields.fill(offer.token, entry.username, password)) }.isSuccess.takeIf { it }
        }
        if (sent == true) {
            pending = Pending(offer.token, via)
            filling = null
            mutableOffer.value = null
            lab("fill handed to the page's isolated world (${if (via == PendingCounts.AUTOFILL_FILLS_LIST) "picked" else "one login"})")
        } else {
            ended(cancellation, null)
        }
    }

    private fun acknowledged(token: String, wrote: Boolean) {
        val waiting = pending ?: return
        if (waiting.token != token) return
        pending = null
        lab(if (wrote) "the isolated world wrote the fields" else "the isolated world refused: the field changed")
        if (wrote) count(waiting.via)
    }

    private fun ended(cancellation: CancellationSignal, counted: String?) {
        if (filling !== cancellation) return
        filling = null
        counted?.let(::count)
    }

    private fun lab(line: String) {
        if (com.ardia.phone.PhoneLab.isOn) android.util.Log.i("PAGELAB", "PAGELAB logins $line")
    }

    private fun count(field: String) {
        val app = context.applicationContext ?: context
        val window = UsageConsent.window(app) ?: return
        Thread { PendingCounts.add(app, field, window) }.start()
    }

    companion object {
        private const val SAME_REPORT_MILLIS = 500L
        private const val WINDOW_MILLIS = 10_000L
        private const val MOST_REPORTS = 20
        private val CANCELLED_CODES = setOf(BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED, BiometricPrompt.BIOMETRIC_ERROR_CANCELED)
        private val live = WeakHashMap<PageLogins, Unit>()

        @Volatile
        var foreground: Boolean = true
            set(value) {
                field = value
                if (!value) clearAll()
            }

        fun clearAll() {
            val all = synchronized(live) { live.keys.toList() }
            all.forEach { it.clear() }
        }
    }
}
