package com.ardia.talk

import com.ardia.research.EarListening
import com.ardia.research.ListeningOutput
import java.io.ByteArrayInputStream
import java.io.File
import java.nio.file.Files
import java.security.MessageDigest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TalkToMeTest {
    private class FakeSpeaker : TalkToMe.Speaker {
        override var rate = 1f
        override var voice = "Harper"
        override var isSpeaking = false
        override var onFinished: (() -> Unit)? = null
        override var onProgress: ((Double) -> Unit)? = null
        override var onFirstAudio: ((Long) -> Unit)? = null
        override var onFailure: ((String) -> Unit)? = null
        val played = mutableListOf<List<String>>()
        val routes = mutableListOf<ListeningOutput>()
        var paused = false
        var closed = false

        override fun play(blocks: List<String>) {
            played += blocks
            isSpeaking = true
            paused = false
        }
        override fun pause() {
            paused = true
        }
        override fun resume() {
            paused = false
        }
        override fun stop() {
            isSpeaking = false
        }
        override fun close() {
            closed = true
        }
        override fun route(output: ListeningOutput) {
            routes += output
        }
        override fun setVoice(name: String, done: (Result<Unit>) -> Unit) {
            voice = name
            done(Result.success(Unit))
        }
        fun finish() {
            isSpeaking = false
            onFinished?.invoke()
        }
    }

    private inner class Seams : TalkToMe.Seams {
        val saved = mutableMapOf<String, Any>()
        val counts = mutableListOf<String>()
        val routed = mutableListOf<ListeningOutput>()
        var released = 0
        var sensor = false
        var routeWorks = true
        var language: String? = "en"
        var loads = 0
        var loadFails = false
        val speaker = FakeSpeaker()
        override fun flag(key: String) = saved[key] as? Boolean ?: false
        override fun text(key: String) = saved[key] as? String
        override fun number(key: String) = saved[key] as? Double
        override fun save(key: String, value: Any) {
            saved[key] = value
        }
        override fun loadSpeaker(voice: String, done: (Result<TalkToMe.Speaker>) -> Unit) {
            loads++
            if (loadFails) return done(Result.failure(IllegalStateException("no voice")))
            speaker.voice = voice
            done(Result.success(speaker))
        }
        override fun route(output: ListeningOutput): Boolean {
            if (routeWorks) routed += output
            return routeWorks
        }
        override fun releaseAudio() {
            released++
        }
        override fun proximity(on: Boolean) {
            sensor = on
        }
        override fun dominantLanguage(text: String, done: (String?) -> Unit) = done(language)
        override fun count(name: String) {
            counts += name
        }
        override fun log(line: String) {}
    }

    private val root: File = Files.createTempDirectory("talk-to-me").toFile()
    private val store = File(root, "store")
    private val pinned = listOf(TalkVoiceFolder.Pinned("config.json", 2, sha256("{}".toByteArray())))
    private val inline = object : TalkToMeVoice.Seams {
        override fun work(task: () -> Unit) = task()
        override fun main(task: () -> Unit) = task()
        override fun now(): Long = 0
    }
    private var downloads = 0
    private val voice = TalkToMeVoice(store, {
        downloads++
        TalkVoiceDownload(store, File(root, "scratch"), { TalkVoiceDownload.Response(404, null, null, ByteArrayInputStream(ByteArray(0))) }, TalkVoicePack.Pin("https://v.example/p.zip", 10, "0".repeat(64)), pinned) { Long.MAX_VALUE }
    }, inline, 10, pinned)
    private val seams = Seams()
    private val english = "The answer is that bees dance to tell other bees where the flowers are. [1]\n\n- They waggle.\n- They turn."

    private fun talk(ready: Boolean = true, on: Boolean = true): TalkToMe {
        if (ready) TalkVoiceFolder.install(store, pinned) { "{}".byteInputStream() }.close()
        seams.saved[TalkToMe.ON_KEY] = on
        voice.refresh()
        return TalkToMe(seams, voice)
    }

    @After
    fun cleanUp() {
        root.deleteRecursively()
    }

    @Test
    fun theSettingsAreKeptUnderIPhonesNames() {
        val talk = talk(on = false)
        talk.setOn(true)
        talk.setSpeed(1.25)
        talk.setSpeed(3.0)
        talk.sample("Maeve")
        talk.sample("Siri")
        assertEquals(true, seams.saved["ArdiaTalkToMeOn"])
        assertEquals(1.25, seams.saved["ArdiaTalkToMeSpeed"])
        assertEquals("Maeve", seams.saved["ArdiaTalkToMeVoice"])
        val again = TalkToMe(seams, voice)
        assertEquals(TalkToMe.Settings(true, "Maeve", 1.25, voice.state, null), again.settings.value)
    }

    @Test
    fun nothingDownloadsBeforeTheSwitchAndTheSwitchStartsIt() {
        val talk = talk(ready = false, on = false)
        assertEquals(0, downloads)
        assertTrue(talk.settings.value.download is TalkToMeVoice.State.Absent)
        talk.setOn(true)
        assertEquals(1, downloads)
        assertTrue(talk.settings.value.download is TalkToMeVoice.State.Failed)
    }

    @Test
    fun cancellingOrRemovingTheDownloadTurnsTalkToMeOff() {
        val talk = talk()
        talk.removeDownload()
        assertFalse(talk.isOn)
        assertEquals(false, seams.saved[TalkToMe.ON_KEY])
        assertNull(TalkVoiceFolder.staged(store, pinned))
        talk.setOn(true)
        talk.cancelDownload()
        assertFalse(talk.isOn)
        assertTrue(talk.settings.value.download is TalkToMeVoice.State.Absent)
    }

    @Test
    fun tappingAVoiceChoosesItAndPlaysASampleOutLoudThatIsntCounted() {
        val talk = talk()
        talk.sample("Hugh")
        assertEquals("Hugh", talk.settings.value.voice)
        assertEquals("Hugh", talk.settings.value.sampling)
        assertEquals(listOf(ListeningOutput.Speaker), seams.routed)
        assertEquals(listOf(listOf("Hi, I’m Hugh. I’ll read your Browse for Me answers aloud.")), seams.speaker.played)
        seams.speaker.onFirstAudio?.invoke(40)
        seams.speaker.finish()
        assertNull(talk.settings.value.sampling)
        assertTrue(seams.counts.isEmpty())
    }

    @Test
    fun nothingListensOrReadsUntilTheAnswerPageIsOpenWithTheVoiceIn() {
        val off = talk(ready = false)
        off.watch("a", true, english)
        assertFalse(seams.sensor)
        val talk = TalkToMe(seams, voice.also { TalkVoiceFolder.install(store, pinned) { "{}".byteInputStream() }.close(); it.refresh() })
        talk.watch("a", false, "")
        assertTrue("the sensor is on while the page is open", seams.sensor)
        assertFalse(talk.bar.value.shown)
        talk.watch("a", true, english)
        assertTrue(talk.bar.value.shown)
        assertEquals(EarListening.State.Waiting, talk.bar.value.state)
        assertTrue("nothing reads on its own", seams.speaker.played.isEmpty())
        talk.close("a")
        assertFalse(seams.sensor)
        assertFalse(talk.bar.value.shown)
    }

    @Test
    fun raisingThePhoneReadsAtTheEarAndCountsTheAnswerOnce() {
        val talk = talk()
        talk.watch("a", true, english)
        talk.proximityChanged(true)
        assertEquals(listOf(ListeningOutput.Earpiece), seams.routed)
        assertEquals(listOf(ListeningOutput.Earpiece), seams.speaker.routes)
        assertEquals(listOf("The answer is that bees dance to tell other bees where the flowers are.", "They waggle.", "They turn."), seams.speaker.played.single())
        seams.speaker.onFirstAudio?.invoke(80)
        seams.speaker.onFirstAudio?.invoke(80)
        assertEquals(listOf("answers_read", "ear_listens"), seams.counts)
        assertEquals(EarListening.State.Playing(ListeningOutput.Earpiece), talk.bar.value.state)
        talk.proximityChanged(false)
        assertTrue(seams.speaker.paused)
        assertEquals(EarListening.State.Paused(ListeningOutput.Earpiece), talk.bar.value.state)
        talk.proximityChanged(true)
        assertFalse(seams.speaker.paused)
        seams.speaker.onProgress?.invoke(0.5)
        assertEquals(0.5, talk.bar.value.fraction, 0.0)
        seams.speaker.finish()
        assertEquals(EarListening.State.Finished, talk.bar.value.state)
        talk.proximityChanged(false)
        talk.proximityChanged(true)
        assertEquals("after the end, raising it starts over", 2, seams.speaker.played.size)
    }

    @Test
    fun theSpeakerButtonReadsOutLoudThenPausesAndRaisingMovesItToTheEarpiece() {
        val talk = talk()
        talk.watch("a", true, english)
        talk.toggleSpeaker("a")
        assertEquals(EarListening.State.Playing(ListeningOutput.Speaker), talk.bar.value.state)
        assertEquals(ListeningOutput.Speaker, seams.speaker.routes.last())
        seams.speaker.onFirstAudio?.invoke(80)
        assertEquals(listOf("answers_read"), seams.counts)
        talk.proximityChanged(true)
        assertEquals(EarListening.State.Playing(ListeningOutput.Earpiece), talk.bar.value.state)
        assertEquals(ListeningOutput.Earpiece, seams.speaker.routes.last())
        assertEquals("rerouting continues the same reading", 1, seams.speaker.played.size)
        talk.toggleSpeaker("a")
        talk.toggleSpeaker("a")
        assertTrue(seams.speaker.paused)
        assertEquals(EarListening.State.Paused(ListeningOutput.Speaker), talk.bar.value.state)
    }

    @Test
    fun holdingThePhoneUpBeforeTheAnswerIsDoneStartsItWhenItIs() {
        val talk = talk()
        talk.watch("a", false, "The answer is")
        talk.proximityChanged(true)
        assertTrue(seams.speaker.played.isEmpty())
        talk.watch("a", true, english)
        assertEquals(1, seams.speaker.played.size)
        assertEquals(ListeningOutput.Earpiece, seams.speaker.routes.single())
    }

    @Test
    fun anAnswerInAnotherLanguageIsNotOfferedButAShortLatinOneIsWithoutAClassifier() {
        seams.language = "fr"
        val talk = talk()
        talk.watch("a", true, "La réponse est que les abeilles dansent pour indiquer aux autres où sont les fleurs.")
        assertFalse(talk.bar.value.shown)
        assertFalse(seams.sensor)
        talk.watch("a", true, "La réponse est que les abeilles dansent pour indiquer aux autres où sont les fleurs.")
        assertFalse("a declined answer stays declined", seams.sensor)
        seams.language = null
        talk.watch("b", true, "Bees dance.")
        assertTrue(talk.bar.value.shown)
        talk.watch("c", true, "Пчёлы танцуют.")
        assertFalse(talk.bar.value.shown)
    }

    @Test
    fun aCallOrLeavingTheAppPausesItAndLeavingTurnsTheSensorOff() {
        val talk = talk()
        talk.watch("a", true, english)
        talk.toggleSpeaker("a")
        talk.interrupted()
        assertTrue(seams.speaker.paused)
        assertEquals(EarListening.State.Paused(ListeningOutput.Speaker), talk.bar.value.state)
        talk.toggleSpeaker("a")
        talk.wentToBackground()
        assertFalse(seams.sensor)
        assertTrue(seams.speaker.paused)
        talk.cameToForeground()
        assertTrue(seams.sensor)
    }

    @Test
    fun aNewAnswerStopsTheOldReadingAndAFailedRouteNeverPlays() {
        val talk = talk()
        talk.watch("a", true, english)
        talk.toggleSpeaker("a")
        talk.watch("a", true, "$english\n\nMore.")
        assertFalse(seams.speaker.isSpeaking)
        assertEquals(EarListening.State.Waiting, talk.bar.value.state)
        seams.routeWorks = false
        talk.toggleSpeaker("a")
        assertEquals(1, seams.speaker.played.size)
        assertEquals(EarListening.State.Paused(ListeningOutput.Speaker), talk.bar.value.state)
    }

    @Test
    fun aVoiceThatWontLoadIsCountedAsAFailure() {
        seams.loadFails = true
        val talk = talk()
        talk.watch("a", true, english)
        talk.toggleSpeaker("a")
        assertTrue("failed" in seams.counts)
        assertEquals(EarListening.State.Paused(ListeningOutput.Speaker), talk.bar.value.state)
    }

    @Test
    fun theBarSaysTheSixLinesIPhoneSaysWithPhoneForIPhone() {
        assertEquals(
            listOf(
                "Hold your phone to your ear to listen",
                "Reading at your ear",
                "Reading out loud",
                "Paused. Hold it to your ear to keep listening",
                "Paused",
                "Hold it to your ear to hear it again",
            ),
            listOf(
                EarListening.State.Waiting,
                EarListening.State.Playing(ListeningOutput.Earpiece),
                EarListening.State.Playing(ListeningOutput.Speaker),
                EarListening.State.Paused(ListeningOutput.Earpiece),
                EarListening.State.Paused(ListeningOutput.Speaker),
                EarListening.State.Finished,
            ).map(TalkToMe::line),
        )
    }

    private fun sha256(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
}
