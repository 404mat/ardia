package com.ardia.logins

import java.io.File
import java.io.FileOutputStream
import java.nio.ByteBuffer
import java.nio.CharBuffer
import java.nio.channels.FileChannel
import java.nio.charset.CodingErrorAction
import java.nio.file.StandardOpenOption
import java.security.MessageDigest
import java.security.PublicKey
import java.security.SecureRandom
import java.security.spec.MGF1ParameterSpec
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.OAEPParameterSpec
import javax.crypto.spec.PSource
import javax.crypto.spec.SecretKeySpec
import kotlinx.serialization.Serializable
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

enum class LoginKeyState { MISSING, VALID, INVALIDATED }

interface LoginKeys {
    fun state(): LoginKeyState

    fun create(): Boolean

    fun publicKey(): PublicKey?

    fun decrypter(): Cipher

    fun delete()
}

data class LoginEntry(val id: String, val owner: String, val origin: LoginOrigin, val username: String, val profile: String?, val version: String, val generation: Long)

@Serializable
data class VaultState(val generation: Long = 0, val connection: String? = null)

@Serializable
data class SealedEntry(
    val id: String,
    val owner: String,
    val origin: String,
    val username: String,
    val profile: String? = null,
    val version: String,
    val wrapped: String,
    val box: String,
)

class LoginVault(private val directory: File, val keys: LoginKeys, private val random: SecureRandom = SecureRandom()) {
    private val storeFile get() = File(directory, STORE)
    private val stateFile get() = File(directory, STATE)

    fun readState(): VaultState? {
        val file = stateFile
        if (!file.exists()) return VaultState()
        val bytes = runCatching { file.readBytes() }.getOrNull() ?: return null
        return runCatching { json.decodeFromString<VaultState>(String(bytes, Charsets.UTF_8)) }.getOrNull()
    }

    fun writeState(state: VaultState): Boolean = writeAtomically(stateFile, json.encodeToString(state).toByteArray(Charsets.UTF_8))

    fun hasStore(): Boolean = storeFile.exists() || File(directory, "$STORE.partial").exists()

    fun holdsAnything(): Boolean = hasStore() || runCatching { keys.state() }.getOrDefault(LoginKeyState.VALID) != LoginKeyState.MISSING

    fun wipe(): Boolean {
        File(directory, "$STORE.partial").delete()
        storeFile.delete()
        syncDirectory()
        runCatching { keys.delete() }
        return !hasStore() && runCatching { keys.state() }.getOrDefault(LoginKeyState.VALID) == LoginKeyState.MISSING
    }

    fun readEntries(generation: Long): List<SealedEntry>? {
        val file = storeFile
        if (!file.exists() || file.length() > MOST_STORE_BYTES) return null
        val bytes = runCatching { file.readBytes() }.getOrNull() ?: return null
        val stored = runCatching { json.decodeFromString<StoredFile>(String(bytes, Charsets.UTF_8)) }.getOrNull() ?: return null
        if (stored.version != VERSION || stored.generation != generation) return null
        val keyId = keys.publicKey()?.let(::keyId) ?: return null
        if (stored.keyId != keyId) return null
        return stored.entries.filter { entry(it, generation) != null }
    }

    fun encoded(generation: Long, entries: List<SealedEntry>): ByteArray? {
        val keyId = keys.publicKey()?.let(::keyId) ?: return null
        val bytes = json.encodeToString(StoredFile(VERSION, generation, keyId, entries)).toByteArray(Charsets.UTF_8)
        return bytes.takeIf { it.size <= MOST_STORE_BYTES }
    }

    fun writeStore(bytes: ByteArray): Boolean = writeAtomically(storeFile, bytes)

    fun ensureKey(): Boolean = when (runCatching { keys.state() }.getOrDefault(LoginKeyState.MISSING)) {
        LoginKeyState.VALID -> true
        LoginKeyState.INVALIDATED -> false
        LoginKeyState.MISSING -> keys.create()
    }

    fun seal(generation: Long, id: String, owner: String, origin: String, username: String, profile: String?, version: String, password: CharArray): SealedEntry? {
        if (password.isEmpty() || password.size > MOST_PASSWORD) return null
        val public = keys.publicKey() ?: return null
        val keyId = keyId(public)
        val content = ByteArray(CONTENT_KEY_BYTES).also(random::nextBytes)
        val nonce = ByteArray(NONCE_BYTES).also(random::nextBytes)
        val plain = utf8(password)
        try {
            val box = Cipher.getInstance(GCM).run {
                init(Cipher.ENCRYPT_MODE, SecretKeySpec(content, "AES"), GCMParameterSpec(TAG_BYTES * 8, nonce))
                updateAAD(associatedData(keyId, generation, id, origin, username, owner))
                doFinal(plain)
            }
            val wrapped = wrapper(Cipher.ENCRYPT_MODE, public).doFinal(content)
            return SealedEntry(id, owner, origin, username, profile, version, encode(wrapped), encode(nonce + box)).takeIf { entry(it, generation) != null }
        } catch (error: Exception) {
            return null
        } finally {
            content.fill(0)
            plain.fill(0)
        }
    }

    fun open(stored: SealedEntry, generation: Long, authorized: Cipher): CharArray? {
        val entry = entry(stored, generation) ?: return null
        val keyId = keys.publicKey()?.let(::keyId) ?: return null
        val wrapped = decode(stored.wrapped) ?: return null
        val box = decode(stored.box)?.takeIf { it.size > NONCE_BYTES + TAG_BYTES } ?: return null
        val content = try {
            authorized.doFinal(wrapped)
        } catch (error: Exception) {
            return null
        }
        var plain: ByteArray? = null
        try {
            if (content.size != CONTENT_KEY_BYTES) return null
            plain = try {
                Cipher.getInstance(GCM).run {
                    init(Cipher.DECRYPT_MODE, SecretKeySpec(content, "AES"), GCMParameterSpec(TAG_BYTES * 8, box, 0, NONCE_BYTES))
                    updateAAD(associatedData(keyId, generation, stored.id, stored.origin, stored.username, stored.owner))
                    doFinal(box, NONCE_BYTES, box.size - NONCE_BYTES)
                }
            } catch (error: Exception) {
                return null
            }
            return chars(plain)?.takeIf { it.isNotEmpty() && entry.id == stored.id }
        } finally {
            content.fill(0)
            plain?.fill(0)
        }
    }

    fun entry(stored: SealedEntry, generation: Long): LoginEntry? {
        val origin = LoginOrigin.parse(stored.origin) ?: return null
        if (!LoginOrigin.isUsername(stored.username) || !ID.matches(stored.id) || !OWNER.matches(stored.owner)) return null
        if (stored.id != recordId(stored.owner, stored.origin, stored.username)) return null
        if (stored.wrapped.length > MOST_FIELD || stored.box.length > MOST_FIELD || stored.version.length > MOST_FIELD) return null
        return LoginEntry(stored.id, stored.owner, origin, stored.username, stored.profile?.takeIf(LoginOrigin::isProfileName), stored.version, generation)
    }

    private fun syncDirectory() {
        runCatching { FileChannel.open(directory.toPath(), StandardOpenOption.READ).use { it.force(true) } }
    }

    private fun writeAtomically(target: File, bytes: ByteArray): Boolean {
        val partial = File(target.parentFile, "${target.name}.partial")
        return try {
            directory.mkdirs()
            FileOutputStream(partial).use { out ->
                out.write(bytes)
                out.fd.sync()
            }
            if (partial.renameTo(target)) {
                syncDirectory()
                true
            } else {
                partial.delete()
                false
            }
        } catch (error: Exception) {
            partial.delete()
            false
        }
    }

    @Serializable
    private data class StoredFile(val version: Int, val generation: Long, val keyId: String, val entries: List<SealedEntry>)

    companion object {
        const val STORE = "logins.json"
        const val STATE = "state.json"
        const val MOST_RECORDS = 5_000
        const val MOST_STORE_BYTES = 16L * 1024 * 1024
        const val MOST_PASSWORD = 4_096
        const val MOST_SEALED = 8_192
        private const val VERSION = 3
        private const val GCM = "AES/GCM/NoPadding"
        private const val NONCE_BYTES = 12
        private const val TAG_BYTES = 16
        private const val CONTENT_KEY_BYTES = 32
        private const val MOST_FIELD = 4_096
        private val ID = Regex("^[A-Za-z0-9_-]{22}$")
        val OWNER = Regex("^[A-Za-z0-9_.:-]{1,128}$")
        private val json = Json { ignoreUnknownKeys = true; explicitNulls = false; encodeDefaults = true }

        val oaep: OAEPParameterSpec = OAEPParameterSpec("SHA-256", "MGF1", MGF1ParameterSpec.SHA1, PSource.PSpecified.DEFAULT)

        fun wrapper(mode: Int, key: java.security.Key): Cipher = Cipher.getInstance("RSA/ECB/OAEPPadding").apply { init(mode, key, oaep) }

        fun keyId(public: PublicKey): String = encode(MessageDigest.getInstance("SHA-256").digest(public.encoded).copyOf(16))

        fun digest(sealed: String): String = encode(sha256("ardia-login-sealed/1\n$sealed"))

        fun recordId(owner: String, origin: String, username: String): String =
            Base64.getUrlEncoder().withoutPadding().encodeToString(sha256("ardia-login-id/1\n$owner\npws:$origin\n$username").copyOf(16))

        private fun sha256(text: String): ByteArray = MessageDigest.getInstance("SHA-256").digest(text.toByteArray(Charsets.UTF_8))

        private fun associatedData(keyId: String, generation: Long, id: String, origin: String, username: String, owner: String): ByteArray {
            val parts = listOf("ardia-login/3", keyId, generation.toString(), id, origin, owner, username)
            val out = java.io.ByteArrayOutputStream()
            for (part in parts) {
                val bytes = part.toByteArray(Charsets.UTF_8)
                out.write(ByteBuffer.allocate(4).putInt(bytes.size).array())
                out.write(bytes)
            }
            return out.toByteArray()
        }

        private fun encode(bytes: ByteArray): String = Base64.getEncoder().encodeToString(bytes)

        private fun decode(text: String): ByteArray? = runCatching { Base64.getDecoder().decode(text) }.getOrNull()

        internal fun utf8(chars: CharArray): ByteArray {
            val encoder = Charsets.UTF_8.newEncoder().onMalformedInput(CodingErrorAction.REPLACE).onUnmappableCharacter(CodingErrorAction.REPLACE)
            val buffer = ByteBuffer.allocate((chars.size * 3) + 4)
            encoder.encode(CharBuffer.wrap(chars), buffer, true)
            encoder.flush(buffer)
            val out = buffer.array().copyOf(buffer.position())
            buffer.array().fill(0)
            return out
        }

        internal fun chars(bytes: ByteArray): CharArray? {
            val decoder = Charsets.UTF_8.newDecoder().onMalformedInput(CodingErrorAction.REPORT).onUnmappableCharacter(CodingErrorAction.REPORT)
            val out = CharBuffer.allocate(bytes.size)
            return try {
                if (decoder.decode(ByteBuffer.wrap(bytes), out, true).isError) return null
                if (decoder.flush(out).isError) return null
                out.array().copyOf(out.position())
            } finally {
                out.array().fill('\u0000')
            }
        }
    }
}
