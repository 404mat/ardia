package com.ardia.talk

import java.io.File
import java.nio.file.Files
import java.security.MessageDigest
import java.util.concurrent.TimeUnit
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TalkVoiceFolderTest {
    private val repo: File by lazy {
        var root: File? = File("").absoluteFile
        while (root != null && !File(root, "scripts/security/hostile-inputs.mjs").exists()) root = root.parentFile
        root ?: error("the repo root was not found")
    }

    @Test
    fun theVoicesAreIphonesVoicesTsv() {
        val rows = File(repo, "apps/phone/ios/TalkToMe/voices.tsv").readLines().filter { it.isNotBlank() }.map { it.split('\t') }
        assertEquals(rows.map { it[0] }, TalkVoiceFolder.VOICES)
        assertEquals(rows.associate { it[0] to it[1] }, TalkVoiceFolder.VOICE_SHA256)
    }

    @Test
    fun onlyTheExactPinnedFilesInsideTheAppsStoragePass() {
        val root = Files.createTempDirectory("talk-root").toFile()
        val folder = File(root, "TalkToMe")
        val contents = mapOf("config.json" to "{}", "model.q8.gguf" to "weights", "voices/Harper.safetensors" to "harper")
        val pinned = contents.map { (path, text) -> TalkVoiceFolder.Pinned(path, text.length.toLong(), sha256(text)) }
        fun lay() {
            folder.deleteRecursively()
            contents.forEach { (path, text) -> File(folder, path).apply { parentFile!!.mkdirs() }.writeText(text) }
        }
        lay()
        assertNull(TalkVoiceFolder.check(folder, listOf(root), pinned))
        assertEquals(folder.canonicalFile, TalkVoiceFolder.verified(folder, listOf(root), pinned))

        val outside = Files.createTempDirectory("talk-elsewhere").toFile()
        assertNotNull(TalkVoiceFolder.check(folder, listOf(outside), pinned))

        File(folder, "voices/Evil.safetensors").writeText("x")
        assertNotNull(TalkVoiceFolder.check(folder, listOf(root), pinned))
        lay()
        File(folder, "default-voice.safetensors").writeText("x")
        assertNotNull(TalkVoiceFolder.check(folder, listOf(root), pinned))
        lay()
        File(folder, "model.q8.gguf").writeText("weightz")
        assertNotNull(TalkVoiceFolder.check(folder, listOf(root), pinned))
        lay()
        File(folder, "model.q8.gguf").writeText("weights!")
        assertNotNull(TalkVoiceFolder.check(folder, listOf(root), pinned))
        lay()
        File(folder, "config.json").delete()
        assertNotNull(TalkVoiceFolder.check(folder, listOf(root), pinned))
        lay()
        File(folder, "config.json").delete()
        Files.createSymbolicLink(File(folder, "config.json").toPath(), File(outside, "config.json").apply { writeText("{}") }.toPath())
        assertNotNull(TalkVoiceFolder.check(folder, listOf(root), pinned))
        lay()
        assertNotNull(TalkVoiceFolder.check(File(folder, "../TalkToMe/../../"), listOf(root), pinned))
        assertNull(TalkVoiceFolder.check(File(root, "./TalkToMe"), listOf(root), pinned))
        root.deleteRecursively()
        outside.deleteRecursively()
    }

    @Test
    fun everySharedHostileValueIsRefusedAsAFolderAndAVoice() {
        val hostile = sharedHostileStrings()
        assertTrue("the shared list loaded", hostile.size > 50)
        val root = Files.createTempDirectory("talk-hostile").toFile()
        for ((id, value) in hostile) {
            assertNull(id, TalkVoiceFolder.voiceName(value))
            assertNotNull(id, TalkVoiceFolder.check(File(value), listOf(root)))
            assertNotNull(id, TalkVoiceFolder.check(File(root, value), listOf(root)))
            assertFalse(id, Phonon.plain(value).contains(0.toByte()))
            assertFalse(id, Phonon.names(Phonon.plain(value) + byteArrayOf(0, 0)).any { it.isEmpty() || it.contains('\u0000') })
        }
        assertEquals("Harper", TalkVoiceFolder.voiceName("Harper"))
        root.deleteRecursively()
    }

    private fun sha256(text: String) = MessageDigest.getInstance("SHA-256").digest(text.toByteArray()).joinToString("") { "%02x".format(it) }

    private fun sharedHostileStrings(): List<Pair<String, String>> {
        val module = File(repo, "scripts/security/hostile-inputs.mjs")
        val process = ProcessBuilder(
            "node",
            "--input-type=module",
            "-e",
            "const m = await import(process.argv[1]); console.log(JSON.stringify(m.HOSTILE_STRINGS.map((v) => [v.id, v.value])))",
            module.toURI().toString(),
        ).redirectErrorStream(true).start()
        val output = process.inputStream.bufferedReader().readText()
        assertTrue("node finished", process.waitFor(30, TimeUnit.SECONDS))
        assertEquals(output, 0, process.exitValue())
        val rows = JSONArray(output.trim())
        return (0 until rows.length()).map { rows.getJSONArray(it).let { row -> row.getString(0) to row.getString(1) } }
    }
}
