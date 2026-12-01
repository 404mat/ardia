package com.ardia.phone

import android.content.Context
import com.ardia.logins.LoginMirror
import com.ardia.logins.PageLogins
import com.ardia.sync.SyncController
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch

class LoginsModule : Module() {
    private val context: Context get() = appContext.reactContext?.applicationContext ?: throw CodedException("ERR_NO_CONTEXT", "The app context is gone", null)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private var watching: Job? = null

    override fun definition() = ModuleDefinition {
        Name("ArdiaLogins")

        Events("onLoginsChange")

        AsyncFunction("state") { -> state(context) }

        AsyncFunction("setEnabled") { on: Boolean ->
            val app = context
            val mirror = LoginMirror.shared(app)
            lab("switch asked ${if (on) "on" else "off"}: supported ${LoginMirror.supported(app)}, screen lock ${LoginMirror.deviceSecure(app)}, can prove ${LoginMirror.canProve(app)}")
            if (!LoginMirror.supported(app)) return@AsyncFunction state(app)
            if (on) {
                if (!LoginMirror.lockReady(app)) return@AsyncFunction state(app) + ("needsScreenLock" to true)
                LoginMirror.switchOn(app, true)
                SyncController.active?.refreshLogins()
            } else {
                LoginMirror.switchOn(app, false)
                mirror.revoke()
            }
            state(app)
        }

        AsyncFunction("openProviderSettings") { -> Unit }

        OnStartObserving("onLoginsChange") {
            watching?.cancel()
            watching = scope.launch {
                LoginMirror.changes.drop(1).collect { runCatching { sendEvent("onLoginsChange", state(context)) } }
            }
        }

        OnStopObserving("onLoginsChange") {
            watching?.cancel()
            watching = null
        }

        OnActivityEntersForeground {
            PageLogins.foreground = true
            scope.launch {
                val app = context
                if (LoginMirror.shared(app).reconcile()) SyncController.active?.refreshLogins()
            }
        }

        OnActivityEntersBackground {
            PageLogins.foreground = false
        }

        OnDestroy {
            scope.cancel()
        }
    }

    private fun lab(line: String) {
        if (PhoneLab.isOn) android.util.Log.i("PAGELAB", "PAGELAB logins $line")
    }

    private fun state(app: Context): Map<String, Any> {
        val mirror = LoginMirror.shared(app)
        val supported = LoginMirror.supported(app)
        val on = supported && LoginMirror.switchedOn(app)
        val ready = on && mirror.reconcile()
        return buildMap {
            put("supported", supported)
            put("providerEnabled", on)
            put("count", if (ready) mirror.offerable else 0)
            if (on && !LoginMirror.lockReady(app)) put("needsScreenLock", true)
            if (mirror.revokeFailed) put("revokeFailed", true)
        }
    }
}
