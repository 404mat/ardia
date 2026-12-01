package com.ardia.talk

import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.InputStream
import java.nio.file.Files
import java.nio.file.LinkOption
import java.security.MessageDigest
import java.util.UUID

object TalkVoiceFolder {
    data class Pinned(val path: String, val bytes: Long, val sha256: String)

    const val MARKER = "voice.sha256"
    private const val READY_PREFIX = "voice-"
    private const val INCOMING_PREFIX = "incoming-"

    val VOICES = listOf("Harper", "Juniper", "Miles", "Preston", "Maeve", "Hugh")

    val VOICE_SHA256 = mapOf(
        "Harper" to "007d6468bcc85bad68590a567d2bc6ab37b14730ba302eba2b0b6152c263ad77",
        "Juniper" to "0cde0e23b22e64f39a8f6fb00444c0cb979a6a268078d0a4830c15dfd11bb491",
        "Miles" to "ec7785c2747f7360797cfdfcf440aa06685dc9de7f7c781491ef46647d6be17f",
        "Preston" to "a29262436888526ed283292cdc86cd74c53bae7b522df495aeec25907cc9a014",
        "Maeve" to "5cf22b2ee74b2033180bb3fc14af79c58bbc02f0f0fa0db10f70172915c21599",
        "Hugh" to "ad1a4c6cdc5a1bed165b6aa6e28ce9d1deb1a9e1ab3d4d6b1aa3442292464d2b",
    )

    val FILES: List<Pinned> = listOf(
        Pinned("config.json", 4_634, "b5d0f88353638370d94035b7d73d7d6577c0554d78f8d7ecfd40490aae39ae85"),
        Pinned("tokenizer.json", 277_967, "691a00068fa7b989f2f3e5ae5daa2d1a5bb319f2d5360deafcfb19a8bb6e7936"),
        Pinned("model.q8.gguf", 64_512_352, "a7d9aad2cd6dc66473f24a08bc6d2939030ef4d751ef82349361fbef3272dbae"),
    ) + VOICES.map { Pinned("voices/$it.safetensors", 256_080, VOICE_SHA256.getValue(it)) }

    fun voiceName(name: String?): String? = VOICES.firstOrNull { it == name }

    fun key(files: List<Pinned> = FILES): String =
        hex(MessageDigest.getInstance("SHA-256").digest(files.joinToString("\n") { "${it.path}\t${it.bytes}\t${it.sha256}" }.toByteArray())).take(16)

    fun staged(store: File, files: List<Pinned> = FILES): File? {
        val ready = File(store, READY_PREFIX + key(files))
        val marker = File(ready, MARKER)
        if (!Files.isRegularFile(marker.toPath(), LinkOption.NOFOLLOW_LINKS)) return null
        if (runCatching { marker.readText() }.getOrNull() != key(files)) return null
        if (layoutProblem(ready, files, extra = setOf(MARKER)) != null) return null
        return ready
    }

    fun install(store: File, files: List<Pinned> = FILES, open: (Pinned) -> InputStream): File {
        staged(store, files)?.let { return it }
        val key = key(files)
        if (!store.isDirectory && !store.mkdirs()) throw IllegalStateException("the voice store can't be made")
        val incoming = File(store, INCOMING_PREFIX + UUID.randomUUID())
        try {
            for (pinned in files) copyChecked(pinned, File(incoming, pinned.path), open)
            File(incoming, MARKER).writeText(key)
            val ready = File(store, READY_PREFIX + key)
            if (ready.exists() && !ready.deleteRecursively()) throw IllegalStateException("an old voice copy can't be removed")
            if (!incoming.renameTo(ready)) throw IllegalStateException("the voice can't be moved into place")
            store.listFiles()?.filter { it.name != ready.name && (it.name.startsWith(READY_PREFIX) || it.name.startsWith(INCOMING_PREFIX)) }
                ?.forEach { it.deleteRecursively() }
            return ready
        } finally {
            if (incoming.exists()) incoming.deleteRecursively()
        }
    }

    fun installFrom(source: File, allowedRoots: List<File>, store: File, files: List<Pinned> = FILES): File {
        staged(store, files)?.let { return it }
        check(source, allowedRoots, files)?.let { throw IllegalStateException(it) }
        val root = source.canonicalFile
        return install(store, files) { pinned -> FileInputStream(File(root, pinned.path)) }
    }

    fun check(folder: File?, allowedRoots: List<File>, files: List<Pinned> = FILES): String? {
        if (folder == null || folder.path.isEmpty() || folder.path.length > 1024 || folder.path.any { it.code < 0x20 }) return "no voice folder"
        val roots = allowedRoots.mapNotNull { root -> runCatching { root.canonicalFile }.getOrNull() }
        val canonical = runCatching { folder.canonicalFile }.getOrNull() ?: return "the voice folder can't be read"
        if (roots.none { root -> canonical.path.startsWith(root.path + File.separator) }) return "the voice folder is outside the app's own storage"
        if (!Files.isDirectory(canonical.toPath(), LinkOption.NOFOLLOW_LINKS)) return "the voice folder is missing"
        return layoutProblem(canonical, files, extra = emptySet())
    }

    private fun layoutProblem(folder: File, files: List<Pinned>, extra: Set<String>): String? {
        val expected = files.associateBy { it.path }
        val directories = expected.keys.mapNotNull { it.substringBeforeLast('/', "").takeIf(String::isNotEmpty) }.toSet()
        val found = mutableSetOf<String>()
        val walk = ArrayDeque(listOf(folder to ""))
        while (walk.isNotEmpty()) {
            val (dir, prefix) = walk.removeFirst()
            val entries = dir.listFiles() ?: return "the voice folder can't be listed"
            if (entries.size > files.size + directories.size + extra.size) return "the voice folder holds more than the voice"
            for (entry in entries) {
                val relative = prefix + entry.name
                val path = entry.toPath()
                when {
                    Files.isSymbolicLink(path) -> return "the voice folder holds a link: $relative"
                    Files.isDirectory(path, LinkOption.NOFOLLOW_LINKS) && relative in directories -> walk.addLast(entry to "$relative/")
                    Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS) && (relative in expected || relative in extra) -> found += relative
                    else -> return "the voice folder holds something it shouldn't: $relative"
                }
            }
        }
        for (pinned in files) {
            if (pinned.path !in found) return "the voice folder is missing ${pinned.path}"
            val size = File(folder, pinned.path).length()
            if (size != pinned.bytes) return "${pinned.path} is $size bytes, not ${pinned.bytes}"
        }
        return null
    }

    private fun copyChecked(pinned: Pinned, target: File, open: (Pinned) -> InputStream) {
        target.parentFile?.mkdirs()
        val digest = MessageDigest.getInstance("SHA-256")
        var size = 0L
        open(pinned).use { input ->
            FileOutputStream(target).use { output ->
                val buffer = ByteArray(1 shl 20)
                while (true) {
                    val read = input.read(buffer)
                    if (read < 0) break
                    size += read
                    if (size > pinned.bytes) throw IllegalStateException("${pinned.path} is longer than the pinned file")
                    digest.update(buffer, 0, read)
                    output.write(buffer, 0, read)
                }
                output.fd.sync()
            }
        }
        if (size != pinned.bytes) throw IllegalStateException("${pinned.path} is $size bytes, not ${pinned.bytes}")
        if (hex(digest.digest()) != pinned.sha256) throw IllegalStateException("${pinned.path} isn't the pinned file")
    }

    private fun hex(bytes: ByteArray): String = bytes.joinToString("") { "%02x".format(it) }
}
