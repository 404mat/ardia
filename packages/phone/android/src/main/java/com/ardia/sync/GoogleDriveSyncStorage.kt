package com.ardia.sync

import com.ardia.sync.core.Base32
import com.ardia.sync.core.SyncKeys
import com.ardia.sync.core.SyncReadDeferred
import com.ardia.sync.core.SyncStorage
import com.ardia.sync.core.SyncStorageUnavailable
import java.io.IOException

internal class GoogleDriveSyncStorage(
    private val drive: GoogleDriveClient,
    private val now: () -> Long = System::currentTimeMillis,
    private val readsPerCycle: Int = 24,
) : SyncStorage, CoordinatedStorage {
    override val name = "Google Drive"
    override var timedOut = false
        private set
    private val scopes = mutableMapOf<List<String>, Map<String, List<GoogleDriveClient.Entry>>>()
    private var root: Set<String>? = null
    private val lastRead = mutableMapOf<List<String>, String>()
    private val unreadableCopies = mutableMapOf<List<String>, MutableSet<String>>()
    private var reads = 0
    private var bytes = 0L

    override fun resume() {
        drive.resume()
        scopes.clear()
        root = null
        reads = 0
        bytes = 0
        timedOut = false
    }

    override fun cancelAll() = drive.cancel()

    override fun names(path: List<String>): List<String>? = usingDrive {
        when (path.size) {
            0 -> chains().sorted()
            1 -> if (!isDirectory(path)) null else drive.list("${key(path)}.", prefix = true)
                .filter { it.name.endsWith(".scope") && it.size == 0L }
                .map { it.name.removePrefix("${key(path)}.").removeSuffix(".scope") }
                .distinct().sorted()
            2 -> {
                val entries = scope(path, refresh = true)
                if (!entries.containsKey(SCOPE_MARKER) && entries.isEmpty()) null
                else entries.keys.filter { it != SCOPE_MARKER }.sorted()
            }
            else -> null
        }
    }

    override fun isDirectory(path: List<String>): Boolean = usingDrive {
        when (path.size) {
            0 -> true
            1 -> path.single() in chains()
            2 -> isDirectory(path.take(1)) && scope(path).isNotEmpty()
            else -> false
        }
    }

    override fun makeDirectory(path: List<String>) = usingDrive {
        if (path.isEmpty()) return@usingDrive
        require(path.size <= 2)
        val chain = path.take(1)
        if (path.size == 1) {
            if (drive.list(rootMarker(chain.single(), "deleted"), prefix = false).any { it.size == 0L }) throw unavailableChain()
            if (!isDirectory(chain)) {
                drive.create(rootMarker(chain.single(), "chain"), byteArrayOf())
                root = null
            }
        } else {
            if (!isDirectory(chain)) throw unavailableChain()
            if (scope(path)[SCOPE_MARKER].isNullOrEmpty()) {
                drive.create("${key(path)}.scope", byteArrayOf())
                scopes.remove(path)
            }
        }
    }

    override fun removeTree(path: List<String>) = usingDrive {
        require(path.size in 1..2)
        val prefix = "${key(path)}."
        val entries = drive.list(prefix, prefix = true)
        if (path.size == 1) {
            val deleted = rootMarker(path.single(), "deleted")
            if (drive.list(deleted, prefix = false).none { it.size == 0L }) drive.create(deleted, byteArrayOf())
        }
        entries.sortedBy { if (it.name.endsWith(".scope")) 1 else 0 }.forEach(drive::delete)
        if (path.size == 1) drive.list(rootMarker(path.single(), "chain"), prefix = false).forEach(drive::delete)
        root = null
        scopes.keys.removeAll { it.take(path.size) == path }
        Unit
    }

    override fun readOrder(path: List<String>, names: List<String>): List<String> {
        val ordered = names.sorted()
        val last = lastRead[path] ?: return ordered
        val start = ordered.indexOfFirst { it > last }
        return if (start <= 0) ordered else ordered.drop(start) + ordered.take(start)
    }

    override fun read(path: List<String>): ByteArray = readOpened(path) { it }

    override fun <T> readOpened(path: List<String>, open: (ByteArray) -> T): T = usingDrive {
        if (reads >= readsPerCycle || bytes >= GoogleDriveClient.MAX_MEDIA_BYTES || !drive.hasReadTime()) throw SyncReadDeferred()
        reads++
        val name = fileKey(path)
        val parent = path.dropLast(1)
        lastRead[parent] = path.last()
        val candidates = scope(parent)[path.last()].orEmpty()
        val tried = unreadableCopies.getOrPut(path) { hashSetOf() }
        for (entries in sequenceOf(candidates, null)) {
            if (!drive.hasReadTime()) throw SyncReadDeferred()
            for (entry in entries ?: drive.list(name, prefix = false)) {
                if (entry.id in tried) continue
                if (!drive.hasReadTime()) throw SyncReadDeferred()
                val bytes = drive.download(entry)
                if (bytes != null) {
                    try {
                        val payload = open(bytes)
                        this.bytes += bytes.size
                        unreadableCopies.remove(path)
                        return@usingDrive payload
                    } catch (error: SyncKeys.Failure) {
                    }
                }
                tried.add(entry.id)
            }
        }
        unreadableCopies.remove(path)
        throw IOException("The sealed Google Drive file couldn't be opened.")
    }

    override fun write(path: List<String>, bytes: ByteArray) = usingDrive {
        val name = fileKey(path)
        if (!isDirectory(path.take(1))) throw unavailableChain()
        drive.create(name, bytes)
        scopes.remove(path.dropLast(1))
        Unit
    }

    override fun remove(path: List<String>): Boolean = usingDrive {
        if (!isFile(path)) return@usingDrive false
        val entries = drive.list(fileKey(path), prefix = false)
        entries.forEach(drive::delete)
        scopes.remove(path.dropLast(1))
        entries.isNotEmpty()
    }

    override fun ageMillis(path: List<String>): Long? = usingDrive {
        if (!isFile(path)) return@usingDrive null
        drive.list(fileKey(path), prefix = false).maxOfOrNull { it.modifiedAt }?.let { (now() - it).coerceAtLeast(0L) }
    }

    private fun chains(): Set<String> = root ?: run {
        val markers = drive.list(GoogleDriveClient.ROOT, prefix = true)
            .filter { it.size == 0L }
        val deleted = markers.filter { it.name.endsWith(".deleted") }.mapTo(hashSetOf()) { chainTag(it.name) }
        markers.asSequence().filter { it.name.endsWith(".chain") }.map { chainTag(it.name) }
            .filterNot { it in deleted }.toSet().also { root = it }
    }

    private fun chainTag(name: String): String = name.removePrefix(GoogleDriveClient.ROOT).substringBefore('.')

    private fun rootMarker(chain: String, kind: String): String {
        require(Base32.isTag(chain))
        return "${GoogleDriveClient.ROOT}$chain.$kind"
    }

    private fun scope(path: List<String>, refresh: Boolean = false): Map<String, List<GoogleDriveClient.Entry>> {
        require(path.size == 2)
        if (!refresh) scopes[path]?.let { return it }
        val prefix = "${key(path)}."
        return drive.list(prefix, prefix = true).filter { it.name.endsWith(".nns") || it.name == prefix + SCOPE_MARKER && it.size == 0L }
            .groupBy { it.name.removePrefix(prefix) }.also { scopes[path] = it }
    }

    private fun key(path: List<String>): String {
        require(path.size in 1..2 && path.all(Base32::isTag))
        return GoogleDriveClient.PREFIX + path.joinToString(".")
    }

    private fun fileKey(path: List<String>): String {
        require(isFile(path))
        return "${key(path.take(2))}.${path.last()}"
    }

    private fun isFile(path: List<String>): Boolean = path.size == 3 && path.take(2).all(Base32::isTag) &&
        path[2].endsWith(".nns") && Base32.isTag(path[2].removeSuffix(".nns"))

    private inline fun <T> usingDrive(block: () -> T): T = try {
        block()
    } catch (problem: SyncStorageUnavailable) {
        timedOut = true
        throw problem
    }

    private fun unavailableChain() = SyncStorageUnavailable("The Google Drive sync chain is unavailable.")

    private companion object {
        const val SCOPE_MARKER = "scope"
    }
}
