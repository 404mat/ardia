package com.ardia.browser

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PageMediaEpochTest {
    private class Bench {
        var now = 1_000L
        val posted = ArrayList<Pair<String, JSONObject>>()
        val shown = ArrayList<Map<String, Any?>>()
        val page = PageMediaPublisher<String>(
            pageId = "page",
            isPrivate = false,
            clock = { now },
            wallClock = { now.toDouble() },
            timers = { _, _ -> },
            post = { reply, message -> posted += reply to JSONObject(message.removePrefix(PageMediaScript.PREFIX)); true },
            heardBy = { _, _ -> },
            emit = { if (it["name"] == PageMediaPublisher.EVENT) shown += it },
        )
        private val issued = HashMap<String, Int>()

        fun hello(frame: String, token: String, isMainFrame: Boolean = false): Int {
            now += PageMediaEvents.INTERVAL_MS
            page.heard(PageMediaScript.PREFIX + JSONObject().put("type", "hello").put("token", token), frame, page.currentGeneration, isMainFrame)
            val sync = posted.last { it.first == frame && it.second.getString("name") == PageMediaFrames.SYNC_COMMAND }.second
            return sync.getInt("stamp").also { issued[frame] = it }
        }

        fun send(frame: String, body: JSONObject, epoch: Int? = issued[frame]): Boolean {
            now += PageMediaEvents.INTERVAL_MS
            return page.heard(PageMediaScript.PREFIX + (if (epoch == null) body else body.put("epoch", epoch)), frame, page.currentGeneration)
        }

        fun report(frame: String, token: String, title: String = "Song", epoch: Int? = issued[frame]) =
            send(frame, JSONObject().put("type", "media").put("token", token).put("state", "playing").put("plays", 1).put("duration", 900).put("position", 5).put("title", title), epoch)

        fun gone(frame: String, token: String) = send(frame, JSONObject().put("type", "gone").put("token", token))

        val lastTitle: Any? get() = shown.lastOrNull()?.get("title")
        val lastState: Any? get() = shown.lastOrNull()?.get("state")

        fun pauses(): List<String> {
            posted.clear()
            page.command("pause", null)
            return posted.filter { it.second.getString("name") == "pause" }.map { it.second.getString("token") }
        }

        fun navigate(helloFirst: Boolean = false, frame: String = "top", token: String): Int {
            if (helloFirst) return hello(frame, token, isMainFrame = true).also { now += 5; page.documentChanged() }
            page.documentChanged()
            now += 5
            return hello(frame, token, isMainFrame = true)
        }
    }

    @Test
    fun anOldDocumentsFirstReportAfterTheChangeIsRefusedEvenWithATokenNativeNeverKnew() {
        val bench = Bench()
        bench.navigate(token = "oldframe")
        bench.report("top", "oldframe", "Old song")
        bench.page.documentChanged()
        bench.report("top", "brandnew", "Old song")
        assertEquals(PageMediaState.None.wire, bench.lastState)
        assertEquals(emptyList<String>(), bench.pauses())
        bench.now += 5
        bench.hello("top", "newframe", isMainFrame = true)
        bench.report("top", "newframe", "New song")
        assertEquals("New song", bench.lastTitle)
        assertEquals(listOf("newframe"), bench.pauses())
    }

    @Test
    fun aTokenDroppedBeforeTheNavigationGoneReplacedOrEvictedCannotReportAfterIt() {
        val bench = Bench()
        bench.navigate(token = "toptoken")
        bench.hello("gone", "gonetokn")
        bench.report("gone", "gonetokn")
        bench.gone("gone", "gonetokn")
        bench.hello("swapped", "firsttkn")
        bench.hello("swapped", "secondtk")
        bench.hello("evicted", "evictedt")
        for (index in 0 until PageMediaFrames.KNOWN_FRAMES) bench.hello("filler$index", "filler${index.toString().padStart(2, '0')}")
        val old = bench.page.currentEpoch
        bench.navigate(token = "newtoken")
        for ((frame, token) in listOf("gone" to "gonetokn", "swapped" to "firsttkn", "evicted" to "evictedt")) {
            bench.report(frame, token, "Stale", epoch = old)
            assertEquals(PageMediaState.None.wire, bench.lastState)
            assertEquals(emptyList<String>(), bench.pauses())
        }
    }

    @Test
    fun aDocumentSeventyNavigationsAgoStillCannotReportOnceTheRetiredSetWouldHaveOverflowed() {
        val bench = Bench()
        val first = bench.navigate(token = "doc00000")
        bench.report("top", "doc00000")
        for (index in 1..70) bench.navigate(token = "doc${index.toString().padStart(5, '0')}")
        bench.report("ancient", "doc00000", "Ancient", epoch = first)
        bench.report("ancient", "unseen00", "Ancient", epoch = first)
        assertEquals(PageMediaState.None.wire, bench.lastState)
        assertEquals(emptyList<String>(), bench.pauses())
    }

    @Test
    fun aDocumentRestoredFromTheBackForwardCacheIsHeardUnderItsNewEpochInEitherOrder() {
        for (helloFirst in listOf(false, true)) {
            val bench = Bench()
            val asA = bench.navigate(token = "pageaaaa")
            bench.report("top", "pageaaaa", "A")
            val asB = bench.navigate(helloFirst, token = "pagebbbb")
            bench.report("top", "pagebbbb", "B")
            val restored = bench.navigate(helloFirst, token = "pageaaaa")
            assertTrue(restored != asA && restored != asB)
            bench.report("top", "pagebbbb", "B late", epoch = asB)
            bench.report("top", "pageaaaa", "A before", epoch = asA)
            assertEquals(PageMediaState.None.wire, bench.lastState)
            bench.report("top", "pageaaaa", "A again")
            assertEquals("A again", bench.lastTitle)
            assertEquals(listOf("pageaaaa"), bench.pauses())
        }
    }

    @Test
    fun aNewDocumentWhoseHelloArrivesBeforeThePageStartKeepsItsEpochAndTheOldOneIsStillRefused() {
        val bench = Bench()
        val old = bench.navigate(token = "oldframe")
        bench.report("top", "oldframe", "Old")
        val fresh = bench.navigate(helloFirst = true, token = "newframe")
        bench.report("top", "oldframe", "Old late", epoch = old)
        assertEquals(PageMediaState.None.wire, bench.lastState)
        bench.report("top", "newframe", "New", epoch = fresh)
        assertEquals("New", bench.lastTitle)
        bench.hello("player", "iframeaa")
        bench.report("player", "iframeaa", "Embedded")
        assertEquals(fresh, bench.page.currentEpoch)
    }

    @Test
    fun aHelloNoPageStartFollowsIsUnmatchedAfterTheWindowSoALaterNavigationStillClosesItsEpoch() {
        val bench = Bench()
        bench.navigate(token = "pageaaaa")
        bench.now += 5
        val restored = bench.hello("top", "pageaaaa", isMainFrame = true)
        bench.now += PageMediaPublisher.DOCUMENT_MATCH_MS + 1
        bench.page.documentChanged()
        bench.report("top", "pageaaaa", "Late", epoch = restored)
        assertEquals(emptyList<String>(), bench.pauses())
    }

    @Test
    fun aPageStartWhoseDocumentNeverSaidHelloDoesNotSwallowTheNextDocumentsEarlyHello() {
        val bench = Bench()
        bench.navigate(token = "oldframe")
        bench.page.documentChanged()
        bench.now += PageMediaPublisher.DOCUMENT_MATCH_MS + 1
        val fresh = bench.navigate(helloFirst = true, token = "newframe")
        bench.report("top", "newframe", "New", epoch = fresh)
        assertEquals("New", bench.lastTitle)
    }

    @Test
    fun aHostileFrameReplayingAnotherDocumentsEpochOrAnotherFramesTokenChangesNothing() {
        val bench = Bench()
        val old = bench.navigate(token = "oldframe")
        bench.now += PageMediaPublisher.DOCUMENT_MATCH_MS
        val current = bench.navigate(token = "topframe")
        bench.report("top", "topframe", "Real")
        bench.hello("intruder", "intruder")
        bench.report("intruder", "faketokn", "Forged", epoch = old)
        bench.report("intruder", "oldframe", "Forged", epoch = old)
        bench.report("intruder", "topframe", "Forged", epoch = current)
        bench.report("intruder", "topframe", "Forged", epoch = current + 1)
        bench.report("intruder", "faketokn", "Forged", epoch = null)
        assertEquals("Real", bench.lastTitle)
        assertEquals(current, bench.page.currentEpoch)
        assertEquals(listOf("topframe"), bench.pauses())
    }

    @Test
    fun aNewDocumentStopsThePagesSoundBeforeItSaysNothingPlaysWhicheverSignalStartedIt() {
        for (helloFirst in listOf(false, true)) {
            val steps = ArrayList<String>()
            val page = PageMediaPublisher<String>(
                pageId = "page",
                isPrivate = false,
                clock = { 5_000L },
                wallClock = { 5_000.0 },
                timers = { _, _ -> },
                post = { _, _ -> true },
                heardBy = { _, _ -> },
                emit = { if (it["name"] == PageMediaPublisher.EVENT) steps += "media ${it["state"]}" },
                documentStarting = { steps += "sound reset" },
            )
            page.documentChanged()
            page.hears(PageMediaScript.PREFIX + """{"type":"hello","token":"oldframe"}""", "top", page.currentGeneration, isMainFrame = true)
            page.hears(PageMediaScript.PREFIX + """{"type":"media","token":"oldframe","state":"playing","plays":1,"duration":900,"position":5}""", "top", page.currentGeneration)
            steps.clear()
            if (helloFirst) page.hears(PageMediaScript.PREFIX + """{"type":"hello","token":"newframe"}""", "top", page.currentGeneration, isMainFrame = true)
            page.documentChanged()
            assertEquals(listOf("sound reset", "media none"), steps)
        }
    }

    @Test
    fun onlyTheMainFramesHelloStartsADocumentAndTearingDownAlwaysDoes() {
        val bench = Bench()
        val first = bench.navigate(token = "topframe")
        bench.hello("player", "iframeaa")
        assertEquals(first, bench.page.currentEpoch)
        bench.page.ended()
        assertFalse(bench.page.currentEpoch == first)
    }
}
