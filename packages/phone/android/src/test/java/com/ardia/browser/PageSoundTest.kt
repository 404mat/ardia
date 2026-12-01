package com.ardia.browser

import java.io.File
import java.util.concurrent.TimeUnit
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PageSoundTest {
    private val told = mutableListOf<Pair<String, String>>()
    private var changes = 0
    private val sound = PageSound<String>({ frame, text -> told += frame to text }) { changes++ }

    @Test
    fun aPageSoundsWhileAnyOfItsFramesSaysItPlays() {
        assertTrue(sound.heard("sound:1", "top"))
        assertTrue(sound.heard("sound:1", "ad"))
        assertTrue(sound.isSounding)
        assertTrue(sound.heard("sound:0", "top"))
        assertTrue(sound.isSounding)
        assertTrue(sound.heard("sound:0", "ad"))
        assertFalse(sound.isSounding)
        assertEquals(2, changes)
    }

    @Test
    fun pauseIsToldOnlyToFramesThatPlay() {
        sound.heard("sound:1", "top")
        sound.heard("sound:1", "ad")
        sound.heard("sound:0", "ad")
        sound.pause()
        assertEquals(listOf("top" to "sound:pause"), told)
        assertFalse(sound.isSounding)
        sound.play()
        sound.play()
        assertEquals(listOf("top" to "sound:pause", "top" to "sound:play"), told)
    }

    @Test
    fun forgottenPausesAreNotResumed() {
        sound.heard("sound:1", "top")
        sound.pause()
        assertTrue(sound.canResume)
        sound.forgetPaused()
        assertFalse(sound.canResume)
        sound.play()
        assertEquals(listOf("top" to "sound:pause"), told)
    }

    @Test
    fun aFrameThatKeepsPlayingAfterPauseIsHeardAgain() {
        sound.heard("sound:1", "top")
        sound.pause()
        sound.heard("sound:1", "top")
        assertTrue(sound.isSounding)
    }

    @Test
    fun aPauseThePageUndoesItselfIsNotOfferedAgain() {
        sound.heard("sound:1", "top")
        sound.pause()
        sound.heard("sound:resumable", "top")
        assertTrue(sound.canResume)
        sound.heard("sound:1", "top")
        sound.heard("sound:0", "top")
        assertFalse(sound.canResume)
        sound.play()
        assertEquals(listOf("top" to "sound:pause"), told)
    }

    @Test
    fun aReportSentBeforeThePauseLandedKeepsItResumable() {
        sound.heard("sound:1", "top")
        sound.pause()
        sound.heard("sound:1", "top")
        sound.heard("sound:resumable", "top")
        assertFalse(sound.isSounding)
        assertTrue(sound.canResume)
    }

    @Test
    fun aFrameCannotOfferPlayForAPauseItWasNeverSent() {
        sound.heard("sound:resumable", "top")
        assertFalse(sound.canResume)
        assertEquals(0, changes)
    }

    @Test
    fun losingWhatCanResumeIsAChange() {
        sound.heard("sound:1", "top")
        sound.pause()
        sound.heard("sound:resumable", "top")
        val before = changes
        sound.heard("sound:0", "top")
        assertEquals(before + 1, changes)
    }

    @Test
    fun closingAPausedPageTakesBackItsPlay() {
        sound.heard("sound:1", "top")
        sound.pause()
        sound.heard("sound:resumable", "top")
        val before = changes
        sound.reset()
        assertFalse(sound.canResume)
        assertEquals(before + 1, changes)
        sound.reset()
        assertEquals(before + 1, changes)
    }

    @Test
    fun framesBeyondTheCapAreNotKept() {
        for (index in 0 until PageSound.MOST_FRAMES + 10) sound.heard("sound:1", "frame$index")
        for (index in 0 until PageSound.MOST_FRAMES) sound.heard("sound:0", "frame$index")
        assertFalse(sound.isSounding)
        sound.heard("sound:1", "frame${PageSound.MOST_FRAMES + 3}")
        assertTrue(sound.isSounding)
    }

    @Test
    fun aClosedPageForgetsItsFramesAndSaysSoOnce() {
        sound.heard("sound:1", "top")
        sound.reset()
        sound.reset()
        assertFalse(sound.isSounding)
        assertEquals(2, changes)
    }

    @Test
    fun everySharedHostileValueLeavesThePageQuiet() {
        val hostile = sharedHostileStrings()
        assertTrue("the shared list loaded", hostile.size > 50)
        for ((id, value) in hostile) {
            sound.heard(value, id)
            sound.heard("sound:$value", id)
            sound.heard("sound:1$value", id)
        }
        assertFalse(sound.isSounding)
        assertEquals(0, changes)
        assertFalse(sound.heard("blob:1", "top"))
        assertFalse(sound.heard(null, "top"))
    }

    private fun sharedHostileStrings(): List<Pair<String, String>> {
        var root: File? = File("").absoluteFile
        while (root != null && !File(root, "scripts/security/hostile-inputs.mjs").exists()) root = root.parentFile
        val module = File(root ?: error("the repo root was not found"), "scripts/security/hostile-inputs.mjs")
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
