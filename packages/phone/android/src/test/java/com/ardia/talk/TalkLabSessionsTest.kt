package com.ardia.talk

import java.io.File
import java.nio.file.Files
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TalkLabSessionsTest {
    private class FakeSpeaker(private val recordFails: Boolean = false) : TalkLabSessions.Speaker {
        val recorded = mutableListOf<File>()
        var finished = 0
        var closed = 0

        override fun record(file: File): Result<Unit> {
            if (recordFails) return Result.failure(IllegalStateException("can't open"))
            recorded += file
            file.writeText("wav")
            return Result.success(Unit)
        }
        override fun finishRecording(): Result<Unit> {
            finished += 1
            return Result.success(Unit)
        }
        override fun close() {
            closed += 1
        }
    }

    private val root: File = Files.createTempDirectory("talk-lab").toFile().canonicalFile
    private var clock = 0L
    private val reports = mutableListOf<String>()
    private val sessions = TalkLabSessions(now = { clock }, report = { reports += it })
    private val outputs = TalkLabSessions.outputs(File(root, "run.wav").path, listOf(root))!!

    @After
    fun cleanUp() {
        root.deleteRecursively()
    }

    @Test
    fun aRunThatEndsClosesItsSpeakerOnceAndWritesItsBlockLog() {
        val session = sessions.begin(outputs)
        val speaker = FakeSpeaker()
        assertTrue(session.attach(speaker))
        clock = 1_500
        session.noteBlock(0, "Hello.")
        session.end()
        session.end()
        assertEquals(1, speaker.closed)
        assertEquals(1, speaker.finished)
        assertEquals("1.500\t0\tHello.\n", outputs.blockLog.readText())
        assertFalse(session.isLive)
        assertNull(sessions.current)
    }

    @Test
    fun aSessionReplacedBeforeItRecordedLeavesAnEarlierBlockLogAlone() {
        outputs.blockLog.writeText("an earlier run")
        val first = sessions.begin(outputs)
        val second = sessions.begin(null)
        assertFalse(first.isLive)
        assertTrue(second.isLive)
        assertEquals("an earlier run", outputs.blockLog.readText())
        assertEquals(listOf("lab: a newer launch replaces session ${first.id}"), reports)
    }

    @Test
    fun aRecordingThatCouldNotOpenWritesNoBlockLogButTheSpeakerStillCloses() {
        outputs.blockLog.writeText("an earlier run")
        val session = sessions.begin(outputs)
        val speaker = FakeSpeaker(recordFails = true)
        assertTrue(session.attach(speaker))
        session.noteBlock(0, "Hello.")
        session.end()
        assertEquals("an earlier run", outputs.blockLog.readText())
        assertEquals(0, speaker.finished)
        assertEquals(1, speaker.closed)
    }

    @Test
    fun aSessionReplacedMidAnswerFinishesItsRecordingAndClosesItsSpeaker() {
        val first = sessions.begin(outputs)
        val speaker = FakeSpeaker()
        first.attach(speaker)
        first.noteBlock(0, "Hello.")
        sessions.begin(null)
        assertEquals(1, speaker.finished)
        assertEquals(1, speaker.closed)
        assertTrue(outputs.blockLog.readText().endsWith("\t0\tHello.\n"))
    }

    @Test
    fun aSpeakerThatLoadsAfterANewerLaunchIsClosedWithoutRecording() {
        val first = sessions.begin(outputs)
        val second = sessions.begin(null)
        val late = FakeSpeaker()
        assertFalse(first.attach(late))
        assertEquals(1, late.closed)
        assertTrue(late.recorded.isEmpty())
        assertTrue(second.isLive)
    }

    @Test
    fun theRecordingAndItsBlockLogMustBeTwoFilesInsideTheAllowedRoots() {
        assertNotNull(TalkLabSessions.outputs(File(root, "ok.wav").path, listOf(root)))
        val wav = File(root, "same.wav").apply { writeText("wav") }
        Files.createSymbolicLink(File(root, "same.wav.txt").toPath(), wav.toPath())
        assertNull(TalkLabSessions.outputs(wav.path, listOf(root)))
        val linked = File(root, "linked.wav").apply { writeText("wav") }
        Files.createLink(File(root, "linked.wav.txt").toPath(), linked.toPath())
        assertNull(TalkLabSessions.outputs(linked.path, listOf(root)))
        val outside = Files.createTempDirectory("talk-lab-outside").toFile()
        assertNull(TalkLabSessions.outputs(File(outside, "out.wav").path, listOf(root)))
        Files.createSymbolicLink(File(root, "away.wav.txt").toPath(), File(outside, "log.txt").toPath())
        assertNull(TalkLabSessions.outputs(File(root, "away.wav").path, listOf(root)))
        outside.deleteRecursively()
    }
}
