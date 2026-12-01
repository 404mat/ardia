package com.ardia.logins

import com.ardia.sync.SyncedLoginOwner
import com.ardia.sync.SyncedProfile
import java.io.File
import java.io.FileNotFoundException
import java.io.FileOutputStream
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
import java.nio.file.StandardOpenOption
import java.security.MessageDigest
import java.util.Base64
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

data class LoginEntry(val id: String, val owner: String, val origin: LoginOrigin, val username: String, val profile: String?, val activation: String)

@Serializable
data class IndexRow(val id: String, val owner: String, val profile: String? = null, val origin: String, val username: String, val sealed: String)

@Serializable
data class StateFile(val format: Int = FORMAT, val activation: String, val connection: String, val serial: Long, val digest: String)

@Serializable
data class KeyFile(val format: Int = FORMAT, val activation: String, val connection: String, val wrapped: String)

@Serializable
data class IndexFile(val format: Int = FORMAT, val activation: String, val connection: String, val rows: List<IndexRow>)

const val FORMAT = 1

sealed interface Read<out T> {
    data object Absent : Read<Nothing>

    data object Unreadable : Read<Nothing>

    data object Malformed : Read<Nothing>

    data class Present<T>(val value: T) : Read<T>
}

class EligibleLogins(val rows: List<IndexRow>, val truncated: Boolean) {
    val digest: String = LoginRows.digest(rows)
}

object LoginRows {
    const val MOST_LOGINS = 5_000
    const val MOST_LOGIN_BYTES = 4 * 1024 * 1024
    const val LONGEST_SEALED = 8_192
    const val LONGEST_USERNAME_BYTES = 512
    private val BASE64 = Regex("^[A-Za-z0-9+/]+={0,2}$")
    private val ACTIVATION = Regex("^[A-Za-z0-9_-]{22}$")
    private val ID = Regex("^[A-Za-z0-9_-]{22}$")
    val OWNER = Regex("^[A-Za-z0-9_.:-]{1,128}$")

    fun isSeal(sealed: String): Boolean = sealed.length in 4..LONGEST_SEALED && sealed.length % 4 == 0 && BASE64.matches(sealed)

    fun isActivation(text: String): Boolean = ACTIVATION.matches(text)

    fun utf8Bytes(text: String): Int {
        var bytes = 0
        var index = 0
        while (index < text.length) {
            val point = text.codePointAt(index)
            bytes += when {
                point < 0x80 -> 1
                point < 0x800 -> 2
                point < 0x10000 -> 3
                else -> 4
            }
            index += Character.charCount(point)
        }
        return bytes
    }

    fun charge(row: IndexRow): Int = utf8Bytes(row.origin) + utf8Bytes(row.username) + row.sealed.length

    fun recordId(owner: String, origin: String, username: String): String =
        Base64.getUrlEncoder().withoutPadding().encodeToString(sha256(lengthPrefixed("ardia-login-id/1", owner, origin, username)).copyOf(16))

    fun profileName(owner: String, profiles: List<SyncedProfile>): String? =
        (profiles.firstOrNull { it.syncId == owner } ?: profiles.firstOrNull { (it.loginsOwner ?: it.syncId) == owner })?.name?.takeIf(LoginOrigin::isProfileName)

    fun valid(row: IndexRow): Boolean {
        val origin = LoginOrigin.parse(row.origin) ?: return false
        if (origin.serialized != row.origin) return false
        if (!OWNER.matches(row.owner) || !ID.matches(row.id) || row.id != recordId(row.owner, row.origin, row.username)) return false
        if (!LoginOrigin.isUsername(row.username) || utf8Bytes(row.username) > LONGEST_USERNAME_BYTES) return false
        if (row.profile != null && !LoginOrigin.isProfileName(row.profile)) return false
        return isSeal(row.sealed)
    }

    fun eligible(owners: List<SyncedLoginOwner>, profiles: List<SyncedProfile>, truncatedUpstream: Boolean): EligibleLogins {
        val rows = ArrayList<IndexRow>()
        val seen = HashSet<String>()
        var bytes = 0L
        var truncated = truncatedUpstream
        for (owner in owners.distinctBy { it.owner }.sortedBy { it.owner }) {
            if (!OWNER.matches(owner.owner)) continue
            val profile = profileName(owner.owner, profiles)
            for (login in owner.logins.sortedWith(compareBy({ it.origin }, { it.username }))) {
                val row = IndexRow(recordId(owner.owner, login.origin, login.username), owner.owner, profile, login.origin, login.username, login.sealed)
                if (!valid(row) || !seen.add(row.id)) continue
                val cost = charge(row)
                if (rows.size >= MOST_LOGINS || bytes + cost > MOST_LOGIN_BYTES) {
                    truncated = true
                    continue
                }
                bytes += cost
                rows += row
            }
        }
        return EligibleLogins(rows, truncated)
    }

    fun within(rows: List<IndexRow>): Boolean {
        if (rows.size > MOST_LOGINS) return false
        var bytes = 0L
        val ids = HashSet<String>()
        for (row in rows) {
            if (!valid(row) || !ids.add(row.id)) return false
            bytes += charge(row)
            if (bytes > MOST_LOGIN_BYTES) return false
        }
        return true
    }

    fun digest(rows: List<IndexRow>): String {
        val sha = MessageDigest.getInstance("SHA-256")
        for (row in rows) sha.update(lengthPrefixed("ardia-login-row/1", row.id, row.owner, row.profile ?: "", row.origin, row.username, row.sealed))
        return Base64.getUrlEncoder().withoutPadding().encodeToString(sha.digest())
    }

    fun binding(activation: String, connection: String): ByteArray = sha256(lengthPrefixed("ardia-login-key/1", activation, connection))

    private fun sha256(bytes: ByteArray): ByteArray = MessageDigest.getInstance("SHA-256").digest(bytes)

    private fun lengthPrefixed(vararg parts: String): ByteArray {
        val out = java.io.ByteArrayOutputStream()
        for (part in parts) {
            val bytes = part.toByteArray(Charsets.UTF_8)
            out.write(ByteBuffer.allocate(4).putInt(bytes.size).array())
            out.write(bytes)
        }
        return out.toByteArray()
    }
}

open class LoginFiles(val directory: File) {
    private val json = Json { ignoreUnknownKeys = false; explicitNulls = false; encodeDefaults = true }

    fun readState(): Read<StateFile> = read(STATE, MOST_SMALL_BYTES) { json.decodeFromString(StateFile.serializer(), it) }

    fun readKey(): Read<KeyFile> = read(KEY, MOST_SMALL_BYTES) { json.decodeFromString(KeyFile.serializer(), it) }

    fun readIndex(): Read<IndexFile> = read(INDEX, MOST_INDEX_BYTES) { json.decodeFromString(IndexFile.serializer(), it) }

    fun writeState(state: StateFile): Boolean = write(STATE, json.encodeToString(StateFile.serializer(), state))

    fun writeKey(key: KeyFile): Boolean = write(KEY, json.encodeToString(KeyFile.serializer(), key))

    fun writeIndex(index: IndexFile): Boolean = write(INDEX, json.encodeToString(IndexFile.serializer(), index))

    fun leftovers(): Boolean? = try {
        val names = directory.list() ?: if (directory.exists()) null else emptyArray()
        names?.isNotEmpty()
    } catch (error: SecurityException) {
        null
    }

    open fun deleteAll(): Boolean {
        val gone = listOf(STATE, KEY, INDEX).map { name -> delete(File(directory, name)) }.all { it }
        val others = (directory.listFiles() ?: emptyArray()).map(::delete).all { it }
        val synced = syncDirectory()
        return gone && others && synced && (directory.list()?.isEmpty() ?: !directory.exists())
    }

    protected open fun delete(file: File): Boolean = try {
        if (file.isDirectory) file.deleteRecursively() else !file.exists() || file.delete()
    } catch (error: SecurityException) {
        false
    }

    protected open fun writeBytes(target: File, bytes: ByteArray): Boolean {
        val partial = File(directory, "${target.name}.partial")
        return try {
            if (!directory.isDirectory && !directory.mkdirs()) return false
            FileOutputStream(partial).use { out ->
                out.write(bytes)
                out.fd.sync()
            }
            if (partial.renameTo(target)) syncDirectory() else partial.delete().let { false }
        } catch (error: java.io.IOException) {
            partial.delete()
            false
        }
    }

    private fun write(name: String, text: String): Boolean = writeBytes(File(directory, name), text.toByteArray(Charsets.UTF_8))

    private fun syncDirectory(): Boolean = try {
        if (directory.isDirectory) FileChannel.open(directory.toPath(), StandardOpenOption.READ).use { it.force(true) }
        true
    } catch (error: java.io.IOException) {
        false
    }

    protected open fun readBytes(file: File, most: Long): ByteArray? {
        val length = file.length()
        if (length > most) return null
        return file.readBytes().takeIf { it.size <= most }
    }

    private fun <T> read(name: String, most: Long, decode: (String) -> T): Read<T> {
        val file = File(directory, name)
        val bytes = try {
            if (!file.exists()) return Read.Absent
            readBytes(file, most) ?: return Read.Malformed
        } catch (missing: FileNotFoundException) {
            return Read.Absent
        } catch (error: java.io.IOException) {
            return Read.Unreadable
        } catch (error: SecurityException) {
            return Read.Unreadable
        }
        return try {
            Read.Present(decode(bytes.toString(Charsets.UTF_8)))
        } catch (error: Exception) {
            Read.Malformed
        }
    }

    companion object {
        const val STATE = "state"
        const val KEY = "key"
        const val INDEX = "index"
        const val MOST_SMALL_BYTES = 16L * 1024
        const val MOST_INDEX_BYTES = 32L * 1024 * 1024
    }
}
