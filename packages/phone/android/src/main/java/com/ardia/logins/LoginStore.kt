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
import com.ardia.sync.PasswordKeyWrapper
import com.ardia.sync.SyncedLoginOwner
import com.ardia.sync.SyncedProfile
import com.ardia.sync.core.SyncKeys
import java.io.File
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64
import javax.crypto.Cipher
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

interface LoginConditions {
    fun switchedOn(): Boolean

    fun lock(): Readiness
}

class LoginStore(
    val files: LoginFiles,
    val keys: LoginKeyPairs,
    private val conditions: LoginConditions,
    private val count: (field: String, by: Int) -> Unit = { _, _ -> },
    private val lab: (String) -> Unit = {},
    private val random: SecureRandom = SecureRandom(),
) : LoginSink {
    private class Published(val activation: String, val connection: String, val rows: Map<String, IndexRow>, val byOrigin: Map<PageOrigin, List<LoginEntry>>)

    private class Stored(val binding: StoredBinding, val state: StateFile?)

    private class View(val eligible: EligibleLogins, val wrapper: PasswordKeyWrapper)

    private val lock = Any()
    private var generation = 0L
    private var session: LoginConnection? = null
    private var newestSerial = 0L

    @Volatile
    private var published: Published? = null

    @Volatile
    var revokeFailed: Boolean = false
        private set

    val count: Int get() = published?.rows?.size ?: 0

    val activation: String? get() = published?.activation

    fun offers(page: PageOrigin): List<LoginEntry> = published?.byOrigin?.get(page).orEmpty()

    fun ready(): Boolean = runCatching { conditions.switchedOn() && conditions.lock() == Readiness.READY }.getOrDefault(false)

    override fun session(connection: LoginConnection?): Boolean = synchronized(lock) {
        if (connection != null && connection.serial < newestSerial) return@synchronized false
        if (connection != null) newestSerial = connection.serial
        session = connection
        settleLocked(null)
    }

    override fun revoke(): Boolean = synchronized(lock) { revokeLocked("asked") }

    fun reconcile(): Boolean = synchronized(lock) { settleLocked(null) }

    override fun mirror(connection: LoginConnection, owners: List<SyncedLoginOwner>?, truncated: Boolean, profiles: List<SyncedProfile>, current: Boolean, wrapper: PasswordKeyWrapper) {
        val captured = synchronized(lock) { generation }
        val view = if (current && owners != null) View(LoginRows.eligible(owners, profiles, truncated), wrapper) else null
        synchronized(lock) {
            if (session != connection) return
            if (generation != captured) {
                lab("pass dropped: a revoke ran while it read the view")
                return
            }
            settleLocked(view)
        }
    }

    fun <T> dispatch(entry: LoginEntry, authorized: Cipher, deliver: (CharArray) -> T?): T? = synchronized(lock) {
        val now = published ?: return@synchronized null
        val connection = session ?: return@synchronized null
        if (now.activation != entry.activation || now.connection != connection.id || !ready()) return@synchronized null
        val state = (files.readState() as? Read.Present)?.value ?: return@synchronized null
        if (state.activation != entry.activation || state.connection != connection.id) return@synchronized null
        val row = now.rows[entry.id] ?: return@synchronized null
        if (row.origin != entry.origin.serialized || row.username != entry.username) return@synchronized null
        val key = (files.readKey() as? Read.Present)?.value ?: return@synchronized null
        if (key.activation != entry.activation || key.connection != connection.id) return@synchronized null
        val wrapped = runCatching { Base64.getDecoder().decode(key.wrapped) }.getOrNull() ?: return@synchronized null
        val unwrapped = try {
            authorized.doFinal(wrapped)
        } catch (error: Exception) {
            count(PendingCounts.PASSWORDS_OPEN_FAILED, 1)
            lab("the authorized key didn't unwrap this activation's password key")
            return@synchronized null
        }
        try {
            if (unwrapped.size != SyncKeys.PASSWORD_KEY_BYTES + SyncKeys.BINDING_BYTES) return@synchronized null
            val bound = unwrapped.copyOfRange(SyncKeys.PASSWORD_KEY_BYTES, unwrapped.size)
            if (!MessageDigest.isEqual(bound, LoginRows.binding(entry.activation, connection.id))) return@synchronized null
            val passwordKey = unwrapped.copyOfRange(0, SyncKeys.PASSWORD_KEY_BYTES)
            try {
                val password = try {
                    SyncKeys.openPasswordWith(passwordKey, row.sealed, row.origin, row.username)
                } catch (error: SyncKeys.Failure) {
                    count(PendingCounts.PASSWORDS_OPEN_FAILED, 1)
                    lab("the selected login didn't open")
                    return@synchronized null
                }
                try {
                    if (password.isEmpty()) null else deliver(password)
                } finally {
                    password.fill('\u0000')
                }
            } finally {
                passwordKey.fill(0)
            }
        } finally {
            unwrapped.fill(0)
        }
    }

    private fun settleLocked(view: View?): Boolean {
        var revoked = false
        repeat(3) {
            val stored = storedLocked()
            val decision = LoginRules.decide(
                LoginInputs(
                    connected = session != null,
                    stored = stored.binding,
                    leftovers = if (stored.binding == StoredBinding.NONE) leftoversLocked() else false,
                    switchOn = runCatching { conditions.switchedOn() }.getOrDefault(false),
                    lock = runCatching { conditions.lock() }.getOrDefault(Readiness.UNKNOWN),
                    key = stored.state?.let { keys.state(it.activation) } ?: Readiness.UNKNOWN,
                    view = when {
                        view == null -> ViewState.UNREAD
                        stored.binding == StoredBinding.BOUND_HERE && stored.state?.digest == view.eligible.digest -> ViewState.SAME
                        else -> ViewState.CHANGED
                    },
                ),
            )
            when (decision) {
                Decision.REVOKE -> {
                    if (revoked || !revokeLocked(why(stored))) return false
                    revoked = true
                }
                Decision.HOLD -> {
                    if (stored.binding == StoredBinding.BOUND_HERE && lockIsReady()) publishFromDiskLocked(stored.state!!) else published = null
                    return published != null
                }
                Decision.ACTIVATE -> return view != null && activateLocked(view)
            }
        }
        return false
    }

    private fun lockIsReady(): Boolean = runCatching { conditions.lock() }.getOrDefault(Readiness.UNKNOWN) == Readiness.READY

    private fun why(stored: Stored): String = when {
        session == null -> "connection none"
        stored.binding == StoredBinding.BOUND_ELSEWHERE -> "another connection"
        !runCatching { conditions.switchedOn() }.getOrDefault(false) -> "switch off"
        runCatching { conditions.lock() }.getOrDefault(Readiness.UNKNOWN) == Readiness.NOT_READY -> "no screen lock"
        stored.binding == StoredBinding.BOUND_HERE -> "key gone"
        else -> "leftovers"
    }

    private fun leftoversLocked(): Boolean? {
        val onDisk = files.leftovers() ?: return null
        val aliases = keys.activations() ?: return null
        return onDisk || aliases.isNotEmpty()
    }

    private fun storedLocked(): Stored {
        val connection = session ?: return Stored(StoredBinding.NONE, null)
        return when (val read = files.readState()) {
            Read.Absent, Read.Malformed -> Stored(StoredBinding.NONE, null)
            Read.Unreadable -> Stored(StoredBinding.UNREADABLE, null)
            is Read.Present -> {
                val state = read.value
                when {
                    state.format != FORMAT || !LoginRows.isActivation(state.activation) -> Stored(StoredBinding.NONE, null)
                    state.connection != connection.id -> Stored(StoredBinding.BOUND_ELSEWHERE, state)
                    else -> Stored(StoredBinding.BOUND_HERE, state)
                }
            }
        }
    }

    private fun publishFromDiskLocked(state: StateFile) {
        val now = published
        if (now != null && now.activation == state.activation && now.connection == state.connection) return
        val index = (files.readIndex() as? Read.Present)?.value
        val key = (files.readKey() as? Read.Present)?.value
        if (index == null || key == null || index.activation != state.activation || key.activation != state.activation || index.connection != state.connection ||
            key.connection != state.connection || !LoginRows.within(index.rows) || LoginRows.digest(index.rows) != state.digest
        ) {
            published = null
            lab("the stored index doesn't match its state; nothing offered until the next pass")
            return
        }
        publishLocked(state.activation, state.connection, index.rows)
    }

    private fun publishLocked(activation: String, connection: String, rows: List<IndexRow>) {
        val byOrigin = HashMap<PageOrigin, MutableList<LoginEntry>>()
        for (row in rows) {
            val origin = LoginOrigin.parse(row.origin) ?: continue
            byOrigin.getOrPut(PageOrigin(origin.host, origin.port)) { ArrayList() } += LoginEntry(row.id, row.owner, origin, row.username, row.profile, activation)
        }
        published = Published(activation, connection, rows.associateBy { it.id }, byOrigin)
        changed()
    }

    private fun activateLocked(view: View): Boolean {
        val connection = session ?: return false
        if (!revokeLocked("new activation")) return false
        val activation = newActivation()
        val failed = { step: String ->
            count(PendingCounts.PASSWORDS_STORE_FAILED, 1)
            lab("activation failed at $step; nothing is fillable until the next pass")
            revokeLocked("activation failed")
            false
        }
        val public = keys.create(activation) ?: return failed("key pair")
        val wrapped = view.wrapper.wrap(public, LoginRows.binding(activation, connection.id)) ?: return failed("wrap")
        if (!files.writeKey(KeyFile(activation = activation, connection = connection.id, wrapped = Base64.getEncoder().encodeToString(wrapped)))) return failed("key file")
        val rows = view.eligible.rows
        if (!files.writeIndex(IndexFile(activation = activation, connection = connection.id, rows = rows))) return failed("index file")
        if (!files.writeState(StateFile(activation = activation, connection = connection.id, serial = connection.serial, digest = view.eligible.digest))) return failed("state file")
        publishLocked(activation, connection.id, rows)
        lab("activated ${rows.size} login(s)${if (view.eligible.truncated) " (the view was truncated)" else ""}")
        return true
    }

    private fun revokeLocked(why: String): Boolean {
        generation += 1
        published = null
        val activations = keys.activations()
        var ok = activations != null
        for (activation in activations.orEmpty()) ok = keys.delete(activation) && ok
        ok = files.deleteAll() && ok
        revokeFailed = !ok
        if (!ok) count(PendingCounts.PASSWORDS_STORE_FAILED, 1)
        lab("revoked ($why): ${if (ok) "key pair and files gone" else "FAILED, something is still on this phone"}")
        changed()
        return ok
    }

    private fun newActivation(): String = Base64.getUrlEncoder().withoutPadding().encodeToString(ByteArray(16).also(random::nextBytes))

    companion object {
        private val version = MutableStateFlow(0L)

        val changes: StateFlow<Long> = version.asStateFlow()

        fun changed() {
            version.value = version.value + 1
        }

        fun directory(context: Context): File = File((context.applicationContext ?: context).noBackupFilesDir, "Logins")

        private const val PREFERENCES = "ardia-logins"
        private const val SWITCH = "fill"

        private fun preferences(context: Context) = (context.applicationContext ?: context).getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)

        fun switchedOn(context: Context): Boolean = preferences(context).getBoolean(SWITCH, false)

        fun switchOn(context: Context, on: Boolean): Boolean = preferences(context).edit().putBoolean(SWITCH, on).commit()

        fun deviceSecure(context: Context): Boolean =
            (context.applicationContext ?: context).getSystemService(KeyguardManager::class.java)?.isDeviceSecure == true

        fun lock(context: Context): Readiness = try {
            if (!deviceSecure(context)) {
                Readiness.NOT_READY
            } else {
                val biometrics = (context.applicationContext ?: context).getSystemService(BiometricManager::class.java)
                val answer = when {
                    biometrics == null -> null
                    Build.VERSION.SDK_INT >= Build.VERSION_CODES.R -> biometrics.canAuthenticate(KeystoreLoginKeys.AUTHENTICATORS)
                    else -> @Suppress("DEPRECATION") biometrics.canAuthenticate()
                }
                when (answer) {
                    BiometricManager.BIOMETRIC_SUCCESS -> Readiness.READY
                    BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE, null -> Readiness.UNKNOWN
                    else -> Readiness.NOT_READY
                }
            }
        } catch (error: Exception) {
            Readiness.UNKNOWN
        }

        fun canProve(context: Context): Boolean = lock(context) == Readiness.READY

        fun isolatedWorldsSupported(): Boolean =
            runCatching { androidx.webkit.WebViewFeature.isFeatureSupported(androidx.webkit.WebViewFeature.JS_INJECTION_IN_FRAME_AND_WORLD) }.getOrDefault(false)

        fun supported(context: Context): Boolean =
            SyncOffer.isOffered && isolatedWorldsSupported() && (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R || canProve(context))

        fun lockReady(context: Context): Boolean = canProve(context)

        @Volatile
        private var shared: LoginStore? = null

        fun shared(context: Context): LoginStore = shared ?: synchronized(this) {
            shared ?: run {
                val app = context.applicationContext ?: context
                val conditions = object : LoginConditions {
                    override fun switchedOn(): Boolean = supported(app) && switchedOn(app)

                    override fun lock(): Readiness = lock(app)
                }
                LoginStore(
                    LoginFiles(directory(app)),
                    KeystoreLoginKeys(),
                    conditions,
                    count = { field, by -> PendingCounts.add(app, field, UsageConsent.window(app), by) },
                    lab = { line -> if (com.ardia.phone.PhoneLab.isOn) android.util.Log.i("PAGELAB", "PAGELAB logins $line") },
                ).also { shared = it }
            }
        }
    }
}
