package com.ardia.logins

import com.ardia.sync.LoginConnection
import com.ardia.sync.PasswordKeyWrapper
import com.ardia.sync.SyncedLogin
import com.ardia.sync.SyncedLoginOwner
import com.ardia.sync.SyncedProfile
import com.ardia.sync.core.SyncKeys
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.security.GeneralSecurityException
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.PublicKey
import java.util.concurrent.TimeUnit
import javax.crypto.Cipher
import org.json.JSONArray

class SoftwareKeyPairs : LoginKeyPairs {
    val pairs = LinkedHashMap<String, KeyPair>()
    val invalidated = HashSet<String>()
    var creatable = true
    var stuck = false
    var unreadable = false
    var unknown = false

    override fun create(activation: String): PublicKey? {
        if (!creatable) return null
        return generator.generateKeyPair().also { pairs[activation] = it }.public
    }

    override fun state(activation: String): Readiness = when {
        unknown -> Readiness.UNKNOWN
        activation !in pairs || activation in invalidated -> Readiness.NOT_READY
        else -> Readiness.READY
    }

    override fun decrypter(activation: String): Cipher {
        val pair = pairs[activation] ?: throw GeneralSecurityException("no key pair for $activation")
        if (activation in invalidated) throw GeneralSecurityException("invalidated")
        return Cipher.getInstance(SyncKeys.KEY_WRAP).apply { init(Cipher.DECRYPT_MODE, pair.private, SyncKeys.KEY_WRAP_PARAMETERS) }
    }

    override fun delete(activation: String): Boolean {
        if (stuck) return false
        pairs.remove(activation)
        invalidated.remove(activation)
        return true
    }

    override fun activations(): List<String>? = if (unreadable) null else pairs.keys.toList()

    companion object {
        private val generator = KeyPairGenerator.getInstance("RSA").apply { initialize(2048) }
    }
}

class Crash(step: String) : Error("process died writing $step")

class FaultyFiles(directory: File) : LoginFiles(directory) {
    var crashOn: String? = null
    var failOn: String? = null
    var unreadable = false
    var stuckDelete = false

    override fun writeBytes(target: File, bytes: ByteArray): Boolean {
        if (target.name == crashOn) throw Crash(target.name)
        if (target.name == failOn) return false
        return super.writeBytes(target, bytes)
    }

    override fun readBytes(file: File, most: Long): ByteArray? {
        if (unreadable) throw IOException("transient read error")
        return super.readBytes(file, most)
    }

    override fun delete(file: File): Boolean = if (stuckDelete) false else super.delete(file)
}

class Conditions(var on: Boolean = true, var lock: Readiness = Readiness.READY) : LoginConditions {
    override fun switchedOn(): Boolean = on

    override fun lock(): Readiness = lock
}

class Replica(seed: Int = 0) {
    val keys = SyncKeys(ByteArray(32) { (it + seed).toByte() })

    fun login(origin: String, username: String, password: String) = SyncedLogin(origin, username, keys.sealPassword(password, origin, username))

    val wrapper = PasswordKeyWrapper { public, binding -> runCatching { keys.wrapPasswordKey(public, binding) }.getOrNull() }
}

fun owner(id: String, vararg logins: SyncedLogin) = SyncedLoginOwner(id, logins.toList())

fun connection(id: String, serial: Long = 1) = LoginConnection(id, serial)

fun profile(id: String, name: String, owner: String = id) = SyncedProfile(syncId = id, name = name, isDefault = id == "p1", loginsOwner = owner)

class Rig(
    val conditions: Conditions = Conditions(),
    val keys: SoftwareKeyPairs = SoftwareKeyPairs(),
    val directory: File = Files.createTempDirectory("logins").toFile(),
) {
    val counted = ArrayList<Pair<String, Int>>()
    var countedUnderLock = false
    var owedDone = 0
    val lab = ArrayList<String>()
    val replica = Replica()
    val files = FaultyFiles(directory)
    val store: LoginStore = LoginStore(
        files,
        keys,
        conditions,
        { field, by ->
            countedUnderLock = countedUnderLock || this.store.lockHeld
            counted += field to by
        },
        { lab += it },
        revokeWaitMillis = 200,
        owedRevokeDone = { owedDone += 1 },
    )
    val profiles = listOf(profile("p1", "Personal"), profile("p2", "Work"))

    fun view(vararg owners: SyncedLoginOwner, current: Boolean = true, session: LoginConnection = connection("s1"), truncated: Boolean = false, wrapper: PasswordKeyWrapper = replica.wrapper) =
        store.mirror(session, owners.toList(), truncated, profiles, current, wrapper)

    fun offered(origin: String): List<LoginEntry> {
        val parsed = LoginOrigin.parse(origin)!!
        return store.offers(PageOrigin(parsed.host, parsed.port))
    }

    fun authorize(entry: LoginEntry): Cipher = keys.decrypter(entry.activation)

    fun password(entry: LoginEntry, cipher: Cipher = authorize(entry)): String? = store.dispatch(entry, cipher) { String(it) }

    fun fresh(): Rig = Rig(conditions, keys, directory)

    fun onDisk(): List<String> = directory.list()?.sorted().orEmpty()

    fun fillable(): Boolean = store.count > 0 || onDisk().contains(LoginFiles.STATE)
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

    private fun asciiJson(strings: List<String>): String = strings.joinToString(",", "[", "]") { text ->
        text.map { char -> if (char.code in 0x20..0x7e && char != '"' && char != '\\') char.toString() else "\\u%04x".format(char.code) }.joinToString("", "\"", "\"")
    }

    fun companionEscapedBytes(strings: List<String>): List<Int> {
        val logins = File(root, "packages/sync/src/companion/logins.ts")
        val script = "let input = ''; process.stdin.on('data', (d) => (input += d)); process.stdin.on('end', () => import(process.argv[1]).then((m) => process.stdout.write(JSON.stringify(JSON.parse(input).map(m.escapedBytes)))))"
        val process = ProcessBuilder(listOf("node", "--experimental-strip-types", "--no-warnings", "-e", script, logins.toURI().toString())).start()
        process.outputStream.use { it.write(asciiJson(strings).toByteArray(Charsets.US_ASCII)) }
        val text = process.inputStream.readBytes().toString(Charsets.UTF_8)
        check(process.waitFor(60, TimeUnit.SECONDS) && process.exitValue() == 0) { "node failed: " + process.errorStream.readBytes().toString(Charsets.UTF_8) }
        val array = JSONArray(text)
        return (0 until array.length()).map { array.getInt(it) }
    }

    val fineOrigins: List<String> get() = origins.first.also { check(it.size > 5) }
    val refusedOrigins: List<String> get() = origins.second.also { check(it.size > 20) }
}
