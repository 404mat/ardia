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
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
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
    private val counter: (field: String, by: Int) -> Unit = { _, _ -> },
    private val lab: (String) -> Unit = {},
    private val random: SecureRandom = SecureRandom(),
    private val revokeWaitMillis: Long = 2_000,
    private val owedRevokeDone: () -> Unit = {},
) : LoginSink {
    private class Published(val activation: String, val connection: String, val rows: Map<String, IndexRow>, val byOrigin: Map<PageOrigin, List<LoginEntry>>)

    private class Stored(val binding: StoredBinding, val state: StateFile?)

    private class View(val eligible: EligibleLogins, val wrapper: PasswordKeyWrapper)

    private val lock = ReentrantLock()
    private var generation = 0L
    private val queuedCounts = ArrayList<String>()
    private var owedDone = false

    @Volatile
    private var session: LoginConnection? = null

    @Volatile
    private var confirmed = false
    private var newestSerial = 0L

    @Volatile
    private var owed = false

    @Volatile
    private var published: Published? = null

    @Volatile
    var revokeFailed: Boolean = false
        private set

    val count: Int get() = published?.rows?.size ?: 0

    val revokePending: Boolean get() = owed

    val lockHeld: Boolean get() = lock.isLocked

    val activation: String? get() = published?.activation

    fun offers(page: PageOrigin): List<LoginEntry> = published?.byOrigin?.get(page).orEmpty()

    fun ready(): Boolean = runCatching { conditions.switchedOn() && conditions.lock() == Readiness.READY }.getOrDefault(false)

    override fun session(connection: LoginConnection?): Boolean {
        if (connection == null) {
            session = null
            confirmed = true
            return guardedRevoke("connection none")
        }
        return locked {
            if (connection.serial < newestSerial) return@locked false
            newestSerial = connection.serial
            session = connection
            confirmed = true
            settleLocked(null)
        }
    }

    override fun revoke(): Boolean = guardedRevoke("asked")

    fun reconcile(): Boolean = locked { settleLocked(null) }

    override fun mirror(connection: LoginConnection, owners: List<SyncedLoginOwner>?, truncated: Boolean, profiles: List<SyncedProfile>, current: Boolean, wrapper: PasswordKeyWrapper) {
        val captured = locked { generation }
        val view = if (current && owners != null) View(LoginRows.eligible(owners, profiles, truncated), wrapper) else null
        locked {
            if (session != connection) return@locked
            if (generation != captured) {
                lab("pass dropped: a revoke ran while it read the view")
                return@locked
            }
            settleLocked(view)
            Unit
        }
    }

    private inline fun <T> locked(body: () -> T): T {
        lock.lock()
        val result = try {
            finishOwedLocked()
            body()
        } finally {
            release()
        }
        return result
    }

    private fun release() {
        val counts = ArrayList(queuedCounts)
        queuedCounts.clear()
        val done = owedDone
        owedDone = false
        lock.unlock()
        for (field in counts) counter(field, 1)
        if (done) {
            changed()
            owedRevokeDone()
        }
    }

    private fun count(field: String) {
        queuedCounts += field
    }

    private fun guardedRevoke(why: String): Boolean {
        if (!lock.tryLock(revokeWaitMillis, TimeUnit.MILLISECONDS)) {
            denyWithoutLock(why)
            return false
        }
        return try {
            finishOwedLocked()
            revokeLocked(why)
        } finally {
            release()
        }
    }

    private fun denyWithoutLock(why: String) {
        owed = true
        published = null
        val activations = keys.activations()
        for (activation in activations.orEmpty()) keys.delete(activation)
        files.deleteState()
        revokeFailed = true
        lab("revoke ($why) couldn't take the lock: key pairs and state denied, the rest is owed")
        changed()
    }

    private fun finishOwedLocked() {
        if (!owed) return
        if (revokeLocked("owed")) {
            owed = false
            owedDone = true
        }
    }

    fun <T> dispatch(entry: LoginEntry, authorized: Cipher, deliver: (CharArray) -> T?): T? = locked {
        val now = published ?: return@locked null
        val connection = session ?: return@locked null
        if (now.activation != entry.activation || now.connection != connection.id || !ready()) return@locked null
        val state = (files.readState() as? Read.Present)?.value ?: return@locked null
        if (state.activation != entry.activation || state.connection != connection.id) return@locked null
        val row = now.rows[entry.id] ?: return@locked null
        if (row.origin != entry.origin.serialized || row.username != entry.username) return@locked null
        val key = (files.readKey() as? Read.Present)?.value ?: return@locked null
        if (key.activation != entry.activation || key.connection != connection.id) return@locked null
        val wrapped = runCatching { Base64.getDecoder().decode(key.wrapped) }.getOrNull() ?: return@locked null
        val unwrapped = try {
            authorized.doFinal(wrapped)
        } catch (error: Exception) {
            count(PendingCounts.PASSWORDS_OPEN_FAILED)
            lab("the authorized key didn't unwrap this activation's password key")
            return@locked null
        }
        try {
            if (unwrapped.size != SyncKeys.PASSWORD_KEY_BYTES + SyncKeys.BINDING_BYTES) return@locked null
            val bound = unwrapped.copyOfRange(SyncKeys.PASSWORD_KEY_BYTES, unwrapped.size)
            if (!MessageDigest.isEqual(bound, LoginRows.binding(entry.activation, connection.id))) return@locked null
            val passwordKey = unwrapped.copyOfRange(0, SyncKeys.PASSWORD_KEY_BYTES)
            try {
                val password = try {
                    SyncKeys.openPasswordWith(passwordKey, row.sealed, row.origin, row.username)
                } catch (error: SyncKeys.Failure) {
                    count(PendingCounts.PASSWORDS_OPEN_FAILED)
                    lab("the selected login didn't open")
                    return@locked null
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
                    confirmed = confirmed,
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
            count(PendingCounts.PASSWORDS_STORE_FAILED)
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
        val wasOffering = published != null
        published = null
        val activations = keys.activations()
        if (activations != null && activations.isEmpty() && files.leftovers() == false) {
            val wasFailed = revokeFailed
            revokeFailed = false
            if (wasOffering || wasFailed) changed()
            return true
        }
        var ok = activations != null
        for (activation in activations.orEmpty()) ok = keys.delete(activation) && ok
        ok = files.deleteAll() && ok
        revokeFailed = !ok
        if (!ok) count(PendingCounts.PASSWORDS_STORE_FAILED)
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

        private val background = Executors.newSingleThreadExecutor { runnable -> Thread(runnable, "ardia-logins-counts").apply { isDaemon = true } }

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
                    counter = { field, by -> background.execute { PendingCounts.add(app, field, UsageConsent.window(app), by) } },
                    lab = { line -> if (com.ardia.phone.PhoneLab.isOn) android.util.Log.i("PAGELAB", "PAGELAB logins $line") },
                    owedRevokeDone = { com.ardia.sync.SyncController.active?.refreshLogins() },
                ).also { shared = it }
            }
        }
    }
}
