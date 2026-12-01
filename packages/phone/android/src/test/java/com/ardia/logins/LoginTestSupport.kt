package com.ardia.logins

import com.ardia.sync.LoginConnection
import com.ardia.sync.SyncedLogin
import com.ardia.sync.SyncedLoginKey
import com.ardia.sync.SyncedLoginOwner
import com.ardia.sync.SyncedProfile
import com.ardia.sync.core.SyncKeys
import java.io.File
import java.nio.file.Files
import java.security.GeneralSecurityException
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.PublicKey
import java.util.concurrent.TimeUnit
import javax.crypto.Cipher
import org.json.JSONArray

class SoftwareLoginKeys : LoginKeys {
    var pair: KeyPair? = null
    var invalidated = false
    var creatable = true
    var stuck = false
    var made = 0

    override fun state(): LoginKeyState = when {
        pair == null -> LoginKeyState.MISSING
        invalidated -> LoginKeyState.INVALIDATED
        else -> LoginKeyState.VALID
    }

    override fun create(): Boolean {
        if (!creatable) return false
        pair = generator.generateKeyPair()
        invalidated = false
        made++
        return true
    }

    override fun publicKey(): PublicKey? = pair?.public

    override fun decrypter(): Cipher {
        val current = pair ?: throw GeneralSecurityException("no key")
        if (invalidated) throw GeneralSecurityException("invalidated")
        return LoginVault.wrapper(Cipher.DECRYPT_MODE, current.private)
    }

    override fun delete() {
        if (stuck) return
        pair = null
        invalidated = false
    }

    companion object {
        private val generator = KeyPairGenerator.getInstance("RSA").apply { initialize(2048) }
    }
}

class Conditions(var on: Boolean = true, var ready: Boolean = true) : LoginConditions {
    override fun switchedOn(): Boolean = on

    override fun lockReady(): Boolean = ready
}

class Replica(seed: Int = 0) {
    val keys = SyncKeys(ByteArray(32) { (it + seed).toByte() })

    fun login(origin: String, username: String, password: String) = SyncedLogin(origin, username, keys.sealPassword(password, origin, username))

    val open: (SyncedLogin) -> CharArray? = { login -> runCatching { keys.openPasswordChars(login.sealed, login.origin, login.username) }.getOrNull() }
}

fun owner(id: String, vararg logins: SyncedLogin, complete: Boolean = true, present: List<SyncedLoginKey>? = null) =
    SyncedLoginOwner(id, complete, present ?: logins.map { SyncedLoginKey(it.origin, it.username) }, logins.toList())

fun connection(id: String, serial: Long = 1) = LoginConnection(id, serial)

fun profile(id: String, name: String, owner: String = id) = SyncedProfile(syncId = id, name = name, isDefault = id == "p1", loginsOwner = owner)

class Rig(val conditions: Conditions = Conditions(), val keys: SoftwareLoginKeys = SoftwareLoginKeys()) {
    val directory: File = Files.createTempDirectory("logins").toFile()
    val counted = ArrayList<Pair<String, Int>>()
    var clock = 1_000_000L
    val replica = Replica()
    val vault = LoginVault(directory, keys)
    val mirror = LoginMirror(vault, conditions, { field, by -> counted += field to by }, { clock })
    val profiles = listOf(profile("p1", "Personal"), profile("p2", "Work"))

    fun view(vararg owners: SyncedLoginOwner, current: Boolean = true, session: LoginConnection = connection("s1"), open: (SyncedLogin) -> CharArray? = replica.open, force: Boolean = false) =
        mirror.mirror(session, owners.toList(), profiles, current, open, force)

    fun offered(origin: String): List<LoginEntry> {
        val parsed = LoginOrigin.parse(origin)!!
        return mirror.offers(PageOrigin(parsed.host, parsed.port))
    }

    fun password(entry: LoginEntry): String? = mirror.dispatch(entry, keys.decrypter()) { String(it) }

    fun fresh(): Rig {
        val next = Rig(conditions, keys)
        directory.copyRecursively(next.directory, overwrite = true)
        return next
    }

    val storeFile get() = File(directory, LoginVault.STORE)
}

object SharedFixtures {
    private fun node(script: String, vararg args: String): String {
        val process = ProcessBuilder(listOf("node", "-e", script) + args).start()
        val text = process.inputStream.readBytes().toString(Charsets.UTF_8)
        check(process.waitFor(60, TimeUnit.SECONDS) && process.exitValue() == 0) { "node failed: " + process.errorStream.readBytes().toString(Charsets.UTF_8) }
        return text
    }

    private val root: File by lazy {
        File(System.getProperty("ardia.syncFixtures") ?: error("ardia.syncFixtures isn't set")).parentFile.parentFile.parentFile.parentFile
    }

    private fun strings(json: String): List<String> = JSONArray(json).let { array -> (0 until array.length()).map { array.getString(it) } }

    val hostile: List<Pair<String, String>> by lazy {
        val module = File(root, "scripts/security/hostile-inputs.mjs")
        val text = node("import(process.argv[1]).then((m) => process.stdout.write(JSON.stringify(m.HOSTILE_STRINGS.map((e) => [e.id, e.value]))))", module.toURI().toString())
        val array = JSONArray(text)
        (0 until array.length()).map { array.getJSONArray(it).let { pair -> pair.getString(0) to pair.getString(1) } }.also { check(it.size > 50) }
    }

    private val origins: Pair<List<String>, List<String>> by lazy {
        val test = File(root, "packages/sync/src/companion/companion.test.ts")
        val script = """
            const fs = require("fs"); const vm = require("vm");
            const text = fs.readFileSync(process.argv[1], "utf8");
            const start = text.indexOf("only an origin a browser would write back unchanged");
            const pick = (name) => {
              const at = text.indexOf("const " + name + " = [", start);
              let depth = 0, i = text.indexOf("[", at);
              const from = i;
              for (; i < text.length; i++) { if (text[i] === "[") depth++; else if (text[i] === "]" && --depth === 0) break; }
              return vm.runInNewContext(text.slice(from, i + 1));
            };
            process.stdout.write(JSON.stringify([pick("fine"), pick("refused")]));
        """.trimIndent()
        val array = JSONArray(node(script, test.absolutePath))
        strings(array.getJSONArray(0).toString()) to strings(array.getJSONArray(1).toString())
    }

    val fineOrigins: List<String> get() = origins.first.also { check(it.size > 5) }
    val refusedOrigins: List<String> get() = origins.second.also { check(it.size > 20) }
}
