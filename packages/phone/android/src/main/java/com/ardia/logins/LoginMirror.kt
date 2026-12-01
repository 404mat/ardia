package com.ardia.logins

import android.app.KeyguardManager
import android.content.Context
import android.hardware.biometrics.BiometricManager
import android.os.Build
import com.ardia.phone.PendingCounts
import com.ardia.phone.SyncOffer
import com.ardia.phone.UsageConsent
import com.ardia.sync.LoginConnection
import com.ardia.sync.LoginSink
import com.ardia.sync.SyncedLogin
import com.ardia.sync.SyncedLoginOwner
import com.ardia.sync.SyncedProfile
import java.io.File
import javax.crypto.Cipher
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

interface LoginConditions {
    fun switchedOn(): Boolean

    fun lockReady(): Boolean
}

class LoginMirror(
    val vault: LoginVault,
    private val conditions: LoginConditions,
    private val count: (field: String, by: Int) -> Unit = { _, _ -> },
    private val now: () -> Long = System::currentTimeMillis,
    private val lab: (String) -> Unit = {},
) : LoginSink {
    private class Failure(val version: String, val attempts: Int, val nextAt: Long)

    private class Pass(val session: LoginConnection, val generation: Long, val stored: Map<String, SealedEntry>, val key: List<Any?>)

    private val lock = Any()
    private var state: VaultState? = null
    private var generation = 0L
    private var session: LoginConnection? = null
    private var newestSerial = 0L
    private var entries: Map<String, SealedEntry> = emptyMap()
    private var lastPass: List<Any?>? = null
    private val failures = HashMap<String, Failure>()

    @Volatile
    private var byOrigin: Map<PageOrigin, List<LoginEntry>> = emptyMap()

    @Volatile
    var revokeFailed: Boolean = false
        private set

    val offerable: Int get() = byOrigin.values.sumOf { it.size }

    fun offers(page: PageOrigin): List<LoginEntry> = byOrigin[page].orEmpty()

    override fun session(connection: LoginConnection?): Boolean = synchronized(lock) {
        if (connection != null && connection.serial < newestSerial) return@synchronized false
        if (connection != null) newestSerial = connection.serial
        val id = connection?.id
        val stored = loaded()
        if (id == null || stored.connection != id) {
            if (stored.connection != null || vault.holdsAnything() || entries.isNotEmpty()) {
                if (!revokeLocked("connection ${if (id == null) "none" else "replaced"}")) {
                    session = null
                    return@synchronized false
                }
            }
        }
        session = connection
        if (id != null && loaded().connection == null) {
            val next = loaded().copy(connection = id)
            if (!vault.writeState(next)) {
                session = null
                return@synchronized false
            }
            state = next
        }
        if (id != null) publishFromDiskLocked()
        true
    }

    override fun revoke(): Boolean = synchronized(lock) { revokeLocked("asked") }

    fun ready(): Boolean = runCatching { conditions.switchedOn() && conditions.lockReady() }.getOrDefault(false)

    fun reconcile(): Boolean = synchronized(lock) {
        val ok = runCatching { conditions.switchedOn() && conditions.lockReady() }.getOrDefault(false)
        if (ok) return@synchronized true
        if (entries.isNotEmpty() || byOrigin.isNotEmpty() || vault.holdsAnything() || revokeFailed) revokeLocked("switch off or no lock")
        false
    }

    override fun mirror(session: LoginConnection, owners: List<SyncedLoginOwner>?, profiles: List<SyncedProfile>, current: Boolean, open: (SyncedLogin) -> CharArray?, force: Boolean) {
        val pass = synchronized(lock) {
            if (this.session != session) return
            if (!runCatching { conditions.switchedOn() && conditions.lockReady() }.getOrDefault(false)) {
                if (entries.isNotEmpty() || vault.holdsAnything() || revokeFailed) revokeLocked("switch off or no lock")
                return
            }
            if (!current || owners == null) return
            if (loaded().connection != session.id) {
                if (loaded().connection != null && !revokeLocked("connection replaced")) return
                if (!sessionRecordedLocked(session.id)) return
            }
            when (runCatching { vault.keys.state() }.getOrDefault(LoginKeyState.MISSING)) {
                LoginKeyState.INVALIDATED -> {
                    if (!revokeLocked("key invalidated")) return
                    if (!this.sessionRecordedLocked(session.id)) return
                }
                LoginKeyState.MISSING -> if (entries.isNotEmpty() || vault.hasStore()) {
                    if (!revokeLocked("key missing")) return
                    if (!this.sessionRecordedLocked(session.id)) return
                }
                LoginKeyState.VALID -> Unit
            }
            if (!vault.ensureKey()) return
            val key = listOf(session, generation, owners, profiles.map { it.syncId to it.name })
            val due = failures.values.any { it.nextAt <= now() }
            if (!force && key == lastPass && !due) return
            Pass(session, generation, entries, key)
        }
        val plan = LoginPlan.make(pass.stored, owners.orEmpty(), profiles, pass.generation, open, vault::seal, failures.toMap().mapValues { it.value.version to it.value.nextAt }, now())
        synchronized(lock) {
            if (generation != pass.generation || this.session != session || !runCatching { conditions.switchedOn() && conditions.lockReady() }.getOrDefault(false)) {
                lab("pass dropped: generation or conditions changed while it ran")
                return
            }
            for ((id, version) in plan.failed) {
                val before = failures[id]
                val attempts = if (before != null && before.version == version) before.attempts + 1 else 1
                failures[id] = Failure(version, attempts, now() + backoff(attempts))
                if (attempts == 1) count(PendingCounts.PASSWORDS_OPEN_FAILED, 1)
            }
            for (id in plan.opened) failures.remove(id)
            failures.keys.retainAll(plan.next.keys + plan.failed.map { it.first })
            val published = publishLocked(plan.next, pass.generation)
            if (!published) {
                count(PendingCounts.PASSWORDS_STORE_FAILED, 1)
                lab("store write failed; kept the last published store")
                return
            }
            lastPass = pass.key
            lab("mirrored ${plan.next.size} (added ${plan.added}, removed ${plan.removed}, failed to open ${plan.failed.size}, refused ${plan.refused})")
        }
    }

    fun <T> dispatch(entry: LoginEntry, authorized: Cipher, deliver: (CharArray) -> T?): T? = synchronized(lock) {
        val stored = entries[entry.id]
        val ok = session != null && session?.id == state?.connection && generation == entry.generation && stored != null && stored.version == entry.version &&
            runCatching { conditions.switchedOn() && conditions.lockReady() }.getOrDefault(false)
        if (!ok || stored == null) return@synchronized null
        val password = vault.open(stored, generation, authorized) ?: return@synchronized null
        try {
            deliver(password)
        } finally {
            password.fill('\u0000')
        }
    }

    private fun loaded(): VaultState {
        state?.let { return it }
        val read = vault.readState()
        val loaded = read ?: VaultState(generation = 1, connection = UNREADABLE)
        state = loaded
        generation = loaded.generation
        return loaded
    }

    private fun sessionRecordedLocked(id: String): Boolean {
        val next = loaded().copy(connection = id)
        if (!vault.writeState(next)) return false
        state = next
        return true
    }

    private fun publishFromDiskLocked() {
        val stored = loaded()
        if (session == null || session?.id != stored.connection) return
        if (!runCatching { conditions.switchedOn() && conditions.lockReady() }.getOrDefault(false)) return
        val read = vault.readEntries(stored.generation) ?: return
        entries = read.associateBy { it.id }
        rebuildIndexLocked()
    }

    private fun publishLocked(next: Map<String, SealedEntry>, passGeneration: Long): Boolean {
        if (next == entries && vault.hasStore()) return true
        val bytes = vault.encoded(passGeneration, next.values.toList()) ?: return false
        if (!vault.writeStore(bytes)) return false
        entries = next
        rebuildIndexLocked()
        return true
    }

    private fun rebuildIndexLocked() {
        val index = HashMap<PageOrigin, MutableList<LoginEntry>>()
        for (stored in entries.values) {
            val entry = vault.entry(stored, generation) ?: continue
            index.getOrPut(PageOrigin(entry.origin.host, entry.origin.port)) { ArrayList() } += entry
        }
        byOrigin = index
        changed()
    }

    private fun revokeLocked(why: String): Boolean {
        generation = maxOf(generation, loaded().generation) + 1
        entries = emptyMap()
        byOrigin = emptyMap()
        lastPass = null
        failures.clear()
        val wiped = runCatching { vault.wipe() }.getOrDefault(false)
        val next = VaultState(generation, connection = null)
        val written = vault.writeState(next)
        state = if (written) next else VaultState(generation, connection = UNREADABLE)
        val ok = wiped && written
        revokeFailed = !ok
        if (!ok) count(PendingCounts.PASSWORDS_STORE_FAILED, 1)
        lab("revoked ($why): ${if (ok) "store and key gone" else "FAILED, something is still on this phone"}")
        changed()
        return ok
    }

    companion object {
        private const val UNREADABLE = "\u0000unreadable"
        private val version = MutableStateFlow(0L)

        val changes: StateFlow<Long> = version.asStateFlow()

        fun changed() {
            version.value = version.value + 1
        }

        fun backoff(attempts: Int): Long = (30_000L shl (attempts - 1).coerceIn(0, 7)).coerceAtMost(3_600_000L)

        fun directory(context: Context): File = File((context.applicationContext ?: context).noBackupFilesDir, "Logins")

        private const val PREFERENCES = "ardia-logins"
        private const val SWITCH = "fill"

        private fun preferences(context: Context) = (context.applicationContext ?: context).getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)

        fun switchedOn(context: Context): Boolean = preferences(context).getBoolean(SWITCH, false)

        fun switchOn(context: Context, on: Boolean): Boolean = preferences(context).edit().putBoolean(SWITCH, on).commit()

        fun deviceSecure(context: Context): Boolean =
            (context.applicationContext ?: context).getSystemService(KeyguardManager::class.java)?.isDeviceSecure == true

        fun canProve(context: Context): Boolean = runCatching { provable(context) }.getOrDefault(false)

        private fun provable(context: Context): Boolean {
            val biometrics = (context.applicationContext ?: context).getSystemService(BiometricManager::class.java) ?: return false
            return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                biometrics.canAuthenticate(KeystoreLoginKeys.AUTHENTICATORS) == BiometricManager.BIOMETRIC_SUCCESS
            } else {
                @Suppress("DEPRECATION")
                biometrics.canAuthenticate() == BiometricManager.BIOMETRIC_SUCCESS
            }
        }

        fun isolatedWorldsSupported(): Boolean =
            runCatching { androidx.webkit.WebViewFeature.isFeatureSupported(androidx.webkit.WebViewFeature.JS_INJECTION_IN_FRAME_AND_WORLD) }.getOrDefault(false)

        fun supported(context: Context): Boolean =
            SyncOffer.isOffered && isolatedWorldsSupported() && (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R || canProve(context))

        fun lockReady(context: Context): Boolean = deviceSecure(context) && canProve(context)

        @Volatile
        private var shared: LoginMirror? = null

        fun shared(context: Context): LoginMirror = shared ?: synchronized(this) {
            shared ?: run {
                val app = context.applicationContext ?: context
                val conditions = object : LoginConditions {
                    override fun switchedOn(): Boolean = supported(app) && switchedOn(app)

                    override fun lockReady(): Boolean = lockReady(app)
                }
                LoginMirror(
                    LoginVault(directory(app), KeystoreLoginKeys()),
                    conditions,
                    count = { field, by -> PendingCounts.add(app, field, UsageConsent.window(app), by) },
                    lab = { line -> if (com.ardia.phone.PhoneLab.isOn) android.util.Log.i("PAGELAB", "PAGELAB logins $line") },
                ).also { shared = it }
            }
        }
    }
}
