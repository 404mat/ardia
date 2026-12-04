package com.ardia.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageMediaDocumentTest {
    private class Browser {
        var now = 0L
        val posted = mutableListOf<Pair<Any, String>>()
        val evaluations = mutableListOf<String>()
        var shownFrame: String? = null
        val sound = PageSound<Any>({ _, _ -> }, { now }, {})
        val media = PageMediaPublisher<Any>(
            pageId = "page",
            isPrivate = false,
            clock = { now },
            wallClock = { now.toDouble() },
            timers = { _, _ -> },
            post = { reply, message -> posted += reply to message; true },
            heardBy = { _, report -> shownFrame = report.frame?.report?.token },
            emit = {},
            documentStarting = sound::reset,
        )
        val document = PageMediaDocument<Any>(
            evaluate = { evaluations += it.substringAfter("('").substringBefore("')") },
            post = { reply, message -> posted += reply to message },
            later = {},
            changed = media::documentChanged,
            receive = { reply, data -> if (!media.heard(data, reply, media.currentGeneration)) sound.heard(data, reply) },
        )

        fun start() {
            now += 1_001
            document.started()
        }

        fun commit(top: Any) {
            document.committed()
            val nonce = evaluations.last()
            document.heard(top, true, "ardiaMediaDocument:main:$nonce")
        }

        fun admitFrame(frame: Any) {
            document.heard(frame, false, "ardiaMediaDocument:frame:" + evaluations.last())
        }

        fun report(sender: Any, token: String, top: Boolean = true) {
            document.heard(sender, top, PageMediaScript.PREFIX + """{"type":"media","token":"$token","state":"playing","plays":1,"hasVideo":true}""")
        }
    }

    @Test
    fun aRedirectCannotAcceptThePreviousDocumentsFirstReport() {
        val browser = Browser()
        val previous = Any()
        val current = Any()
        browser.start()
        browser.commit(previous)
        browser.start()
        browser.report(previous, "previous")
        assertNull(browser.shownFrame)
        browser.commit(current)
        browser.report(previous, "previous")
        assertNull(browser.shownFrame)
        browser.report(current, "current1")
        assertEquals("current1", browser.shownFrame)
    }

    @Test
    fun aSubframeThatAlreadySaidGoneCannotReportFromThePreviousPage() {
        val browser = Browser()
        val previous = Any()
        val player = Any()
        val current = Any()
        browser.start()
        browser.commit(previous)
        browser.report(player, "subframe", top = false)
        browser.admitFrame(player)
        browser.report(player, "subframe", top = false)
        assertEquals("subframe", browser.shownFrame)
        browser.document.heard(player, false, PageMediaScript.PREFIX + """{"type":"gone","token":"subframe"}""")

        browser.start()
        browser.document.committed()
        val abandonedProof = browser.evaluations.last()
        browser.start()
        browser.document.committed()
        browser.document.heard(previous, true, "ardiaMediaDocument:main:$abandonedProof")
        browser.report(player, "subframe", top = false)
        assertNull(browser.shownFrame)
        browser.document.heard(player, false, "ardiaMediaDocument:main:" + browser.evaluations.last())
        browser.commit(current)
        browser.posted.clear()
        browser.document.heard(player, false, "ardiaMediaDocument:frame:$abandonedProof")
        browser.report(player, "subframe", top = false)
        assertNull(browser.shownFrame)
        assertTrue(browser.posted.none { it.first === player })
    }

    @Test
    fun aPreviousDocumentStaysRefusedPastTheOldRetirementLimit() {
        val browser = Browser()
        val oldest = Any()
        browser.start()
        browser.commit(oldest)
        browser.report(oldest, "oldframe")
        for (index in 0..64) {
            val current = Any()
            browser.start()
            browser.commit(current)
            browser.report(current, "frame" + index.toString().padStart(3, '0'))
        }
        browser.start()
        browser.commit(Any())
        browser.report(oldest, "oldframe")
        assertNull(browser.shownFrame)
        assertFalse(browser.media.command("pause", null))
    }

    @Test
    fun aLateSoundReportCannotClaimAnErrorPageOrItsReplacement() {
        val browser = Browser()
        val previous = Any()
        browser.start()
        browser.commit(previous)
        browser.document.heard(previous, true, "sound:1")
        assertTrue(browser.sound.isSounding)

        browser.start()
        browser.document.heard(previous, true, "sound:1")
        assertFalse(browser.sound.isSounding)
        val replacement = Any()
        browser.start()
        browser.commit(replacement)
        browser.document.heard(previous, true, "sound:1")
        assertFalse(browser.sound.isSounding)
        browser.document.heard(replacement, true, "sound:1")
        assertTrue(browser.sound.isSounding)
    }

    @Test
    fun aRestoredDocumentCanUseItsOriginalProxyAndFrameToken() {
        val browser = Browser()
        val restored = Any()
        browser.start()
        browser.commit(restored)
        browser.report(restored, "restored")
        assertEquals("restored", browser.shownFrame)

        browser.start()
        browser.commit(Any())
        browser.report(restored, "restored")
        assertNull(browser.shownFrame)

        browser.start()
        browser.commit(restored)
        browser.report(restored, "restored")
        assertEquals("restored", browser.shownFrame)
        assertTrue(browser.media.command("pause", null))
        assertTrue(browser.posted.last().first === restored)
    }
}
