package com.ardia.logins

import com.ardia.browser.SharedHostileInputs
import com.ardia.phone.PendingCounts
import com.ardia.sync.core.SyncKeys
import java.io.File
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LoginSavesTest {
    private val token = "0123456789abcdef0123456789abcdef"
    private val submit = "fedcba9876543210fedcba9876543210"
    private val keys = SyncKeys(ByteArray(32) { it.toByte() })
    private val shop = "https://shop.example"

    private fun message(username: String, password: String, id: String = submit) =
        "loginSubmit:{\"t\":\"$token\",\"s\":\"$id\",\"u\":${JSONObject.quote(username)},\"p\":${JSONObject.quote(password)}}"

    private inner class Rig(isPrivate: Boolean = false) {
        var offering = true
        var stored: List<StoredSeal>? = emptyList()
        var visible = true
        var now = 1_000L
        var saveWorks = true
        val counted = ArrayList<String>()
        val saved = ArrayList<Triple<String, String, String>>()
        val nevers = ArrayList<String>()
        var failures = 0
        var offeringAsked = 0
        val sealedFrom = ArrayList<CharArray>()
        val timers = ArrayList<Pair<Long, () -> Unit>>()
        val host = object : LoginSaveHost {
            override fun offering(origin: String): Boolean {
                offeringAsked++
                return offering
            }

            override fun seal(origin: String, username: String, password: CharArray): String {
                sealedFrom += password
                return keys.sealPasswordChars(password, origin, username)
            }

            override fun stored(origin: PageOrigin) = stored

            override fun save(origin: String, username: String, sealed: String, done: (Boolean) -> Unit) {
                saved += Triple(origin, username, sealed)
                done(saveWorks)
            }

            override fun never(origin: String) {
                nevers += origin
            }

            override fun count(field: String) {
                counted += field
            }

            override fun failed() {
                failures++
            }
        }
        val saves = PageLoginSaves(isPrivate, { "$shop/login" }, host, { visible }, { now }, { delay, work -> timers += delay to work })

        fun submitted(username: String = "ada", password: String = "hunter2", frame: String = shop) = saves.heard(message(username, password), frame, true, null)
    }

    @Test
    fun theSealIsTheSameForCharsAndTextAndForTheSameLogin() {
        for (password in listOf("hunter2", "pässwörd🔑", "a\u0000b", "")) {
            val chars = password.toCharArray()
            assertEquals(keys.sealPassword(password, shop, "ada"), keys.sealPasswordChars(chars, shop, "ada"))
            assertEquals(password, keys.openPassword(keys.sealPasswordChars(chars, shop, "ada"), shop, "ada"))
        }
        assertFalse(keys.sealPassword("hunter2", shop, "ada") == keys.sealPassword("hunter2", shop, "bob"))
    }

    @Test
    fun theIndexDecidesSaveUpdateOrNothing() {
        val sealed = keys.sealPassword("hunter2", shop, "ada")
        assertEquals(SaveKind.SAVE, LoginSaving.decide("ada", sealed, null))
        assertEquals(SaveKind.SAVE, LoginSaving.decide("ada", sealed, emptyList()))
        assertEquals(SaveKind.SAVE, LoginSaving.decide("ada", sealed, listOf(StoredSeal("bob", sealed))))
        assertEquals(SaveKind.UPDATE, LoginSaving.decide("ada", sealed, listOf(StoredSeal("ada", keys.sealPassword("old", shop, "ada")))))
        assertNull(LoginSaving.decide("ada", sealed, listOf(StoredSeal("ada", sealed))))
        assertEquals(SaveKind.SAVE, LoginSaving.decide("", sealed, listOf(StoredSeal("ada", sealed))))
    }

    @Test
    fun aSubmissionThenACommitAsksOnceAndWipesThePassword() {
        val rig = Rig()
        assertTrue(rig.submitted())
        assertTrue(rig.saves.holdsPassword)
        assertNull(rig.saves.ask.value)
        rig.saves.committed(null)
        val ask = rig.saves.ask.value!!
        assertEquals(SaveKind.SAVE, ask.kind)
        assertEquals(shop, ask.origin)
        assertEquals("ada", ask.username)
        assertFalse(rig.saves.holdsPassword)
        assertTrue(rig.sealedFrom.single().all { it == '\u0000' })
        rig.saves.shown(ask)
        rig.saves.shown(ask)
        rig.saves.answer(ask, SaveAnswer.SAVE)
        assertEquals(listOf(Triple(shop, "ada", keys.sealPassword("hunter2", shop, "ada"))), rig.saved)
        assertEquals(listOf(PendingCounts.PASSWORDS_SAVE_OFFERED, PendingCounts.PASSWORDS_SAVED), rig.counted)
        assertNull(rig.saves.ask.value)
        rig.saves.committed(null)
        assertNull(rig.saves.ask.value)
    }

    @Test
    fun theSameSealAsksNothingAndAChangedOneAsksToUpdate() {
        val same = Rig().apply { stored = listOf(StoredSeal("ada", keys.sealPassword("hunter2", shop, "ada"))) }
        same.submitted()
        same.saves.committed(null)
        assertNull(same.saves.ask.value)
        assertTrue(same.counted.isEmpty())

        val changed = Rig().apply { stored = listOf(StoredSeal("ada", keys.sealPassword("old", shop, "ada"))) }
        changed.submitted()
        changed.saves.committed(null)
        val ask = changed.saves.ask.value!!
        assertEquals(SaveKind.UPDATE, ask.kind)
        changed.saves.answer(ask, SaveAnswer.NEVER)
        assertTrue(changed.nevers.isEmpty())
        assertTrue(changed.saved.isEmpty())
    }

    @Test
    fun neverAndAFailedSaveAreCountedAndAFailureIsShown() {
        val never = Rig()
        never.submitted()
        never.saves.committed(null)
        never.saves.answer(never.saves.ask.value!!, SaveAnswer.NEVER)
        assertEquals(listOf(shop), never.nevers)
        assertEquals(listOf(PendingCounts.PASSWORDS_SAVE_NEVER), never.counted)

        val failing = Rig().apply { saveWorks = false }
        failing.submitted()
        failing.saves.committed(null)
        failing.saves.answer(failing.saves.ask.value!!, SaveAnswer.SAVE)
        assertEquals(listOf(PendingCounts.PASSWORDS_SAVE_FAILED), failing.counted)
        assertEquals(1, failing.failures)
    }

    @Test
    fun privateTabsSwitchedOffAndNeverSitesAreNotWatched() {
        val private = Rig(isPrivate = true)
        assertTrue(private.submitted())
        assertFalse(private.saves.holdsPassword)
        assertEquals(0, private.offeringAsked)

        val off = Rig().apply { offering = false }
        off.submitted()
        assertFalse(off.saves.holdsPassword)
        off.saves.committed(null)
        assertNull(off.saves.ask.value)

        val turnedOffLater = Rig()
        turnedOffLater.submitted()
        turnedOffLater.offering = false
        turnedOffLater.saves.committed(null)
        assertNull(turnedOffLater.saves.ask.value)
        assertFalse(turnedOffLater.saves.holdsPassword)
    }

    @Test
    fun onlyTheShownTabsOwnFrameAskAndOnlyWithinAMinute() {
        val otherFrame = Rig()
        otherFrame.submitted(frame = "https://ads.example")
        assertFalse(otherFrame.saves.holdsPassword)
        assertTrue(otherFrame.saves.heard(message("ada", "hunter2"), shop, false, null))
        assertFalse(otherFrame.saves.holdsPassword)

        val late = Rig()
        late.submitted()
        late.now += PageLoginSaves.WINDOW_MILLIS + 1
        late.saves.committed(null)
        assertNull(late.saves.ask.value)

        val expired = Rig()
        expired.submitted()
        expired.timers.single().let { (delay, work) ->
            assertEquals(PageLoginSaves.WINDOW_MILLIS, delay)
            work()
        }
        assertFalse(expired.saves.holdsPassword)

        val hidden = Rig()
        hidden.submitted()
        hidden.visible = false
        hidden.saves.committed(null)
        assertNull(hidden.saves.ask.value)
        assertFalse(hidden.saves.holdsPassword)
    }

    @Test
    fun aFieldThatGoesAwayAsksForItsOwnSubmissionOnly() {
        val rig = Rig()
        rig.submitted()
        rig.saves.heard("loginSubmitGone:{\"t\":\"$token\",\"s\":\"${"0".repeat(32)}\"}", shop, true, null)
        assertNull(rig.saves.ask.value)
        rig.saves.heard("loginSubmitGone:{\"t\":\"$token\",\"s\":\"$submit\"}", shop, true, null)
        assertEquals(SaveKind.SAVE, rig.saves.ask.value!!.kind)
        rig.saves.dropAsk()
        assertNull(rig.saves.ask.value)
    }

    @Test
    fun theLatestSubmissionWinsAndFloodsAreCapped() {
        val rig = Rig()
        rig.submitted(password = "first")
        rig.submitted(password = "second")
        assertTrue(rig.sealedFrom.isEmpty())
        rig.saves.committed(null)
        rig.saves.answer(rig.saves.ask.value!!, SaveAnswer.SAVE)
        assertEquals(keys.sealPassword("second", shop, "ada"), rig.saved.single().third)

        val flood = Rig()
        repeat(5) { flood.submitted(password = "p$it") }
        flood.saves.forget()
        flood.submitted(password = "sixth")
        assertFalse(flood.saves.holdsPassword)
        flood.now += 10_001
        flood.submitted(password = "later")
        assertTrue(flood.saves.holdsPassword)
    }

    @Test
    fun theNeverListKeepsTheNewest500AndTheSwitchReadsOffWhenItCantBeSaved() {
        val stored = HashMap<String, String>()
        var offersStored = true
        var writes = true
        fun write(key: String, value: String?): Boolean {
            if (!writes) return false
            if (value == null) stored.remove(key) else stored[key] = value
            return true
        }
        fun writeOffers(on: Boolean): Boolean {
            if (!writes) return false
            offersStored = on
            return true
        }
        val settings = LoginSaveSettings({ stored[it] }, ::write, { offersStored }, ::writeOffers)
        assertTrue(settings.offers())
        repeat(501) { settings.addNever("https://s$it.example") }
        settings.addNever("https://s1.example")
        val never = settings.never()
        assertEquals(500, never.size)
        assertFalse("https://s0.example" in never)
        assertEquals("https://s1.example", never.last())
        writes = false
        assertFalse(settings.setOffers(false))
        assertFalse(settings.offers())
        assertFalse(settings.addNever("https://new.example"))
        assertTrue(settings.isNever("https://new.example"))
        assertFalse(settings.clearNever())
        writes = true
        assertTrue(settings.clearNever())
        assertEquals(emptyList<String>(), settings.never())
        assertTrue(settings.setOffers(true))
        assertTrue(settings.offers())
        assertEquals(listOf(shop), LoginSaving.neverRead("$shop\nhttp://plain.example\n\nhttps://Shop.example\n$shop"))
    }

    @Test
    fun aSubmissionIsOnlyItsTokenIdAndTwoStrings() {
        val parsed = LoginSubmits.parse(message("ada@shop.example", "p\"a\\s/s\n\u2028🔑"))!!
        assertEquals(token, parsed.token)
        assertEquals(submit, parsed.id)
        assertEquals("ada@shop.example", parsed.username)
        assertEquals("p\"a\\s/s\n\u2028🔑", String(parsed.password))
        assertEquals("", LoginSubmits.parse(message("", "x"))!!.username)
        for (bad in listOf(
            message("ada", ""),
            message("ada", "x".repeat(LoginSubmits.LONGEST_PASSWORD + 1)),
            message("a".repeat(513), "x"),
            message("ada", "\ud800"),
            message("\udc00", "x"),
            message("ada", "x") + " ",
            message("ada", "x").replace("\"s\"", "\"S\""),
            "loginSubmit:{\"s\":\"$submit\",\"t\":\"$token\",\"u\":\"ada\",\"p\":\"x\"}",
            "loginSubmit:{\"t\":\"$token\",\"s\":\"$submit\",\"u\":\"ada\",\"p\":\"x\",\"o\":\"$shop\"}",
            "loginSubmit:{\"t\":\"$token\",\"s\":\"$submit\",\"u\":\"a\u0001\",\"p\":\"x\"}",
            "loginSubmit:{\"t\":\"$token\",\"s\":\"$submit\",\"u\":\"a\\x41\",\"p\":\"x\"}",
            "loginSubmit:{\"t\":\"$token\",\"s\":\"$submit\",\"u\":\"a\",\"p\":\"\\u12\"}",
            "loginSubmit:{\"t\":\"$token\",\"s\":\"$submit\",\"u\":\"a\",\"p\":\"x",
            "loginSubmitGone:{\"t\":\"$token\",\"s\":\"$submit\"}",
            null,
        )) {
            assertNull(bad, LoginSubmits.parse(bad))
        }
        assertEquals(LoginSubmitGone(token, submit), LoginSubmits.gone("loginSubmitGone:{\"t\":\"$token\",\"s\":\"$submit\"}"))
        assertNull(LoginSubmits.gone("loginSubmitGone:{\"t\":\"$token\",\"s\":\"$submit\",\"x\":1}"))
    }

    @Test
    fun hostileSubmissionsParseExactlyOrNotAtAll() {
        val root = File(System.getProperty("ardia.syncFixtures") ?: error("ardia.syncFixtures isn't set")).parentFile.parentFile.parentFile.parentFile
        val module = File(root, "scripts/security/hostile-inputs.mjs").toURI().toString()
        val script = "import(process.argv[1]).then((m) => process.stdout.write(JSON.stringify(m.HOSTILE_STRINGS.map((e) => [e.id, e.value, 'loginSubmit:' + JSON.stringify({ t: process.argv[2], s: process.argv[3], u: e.value, p: e.value })]))))"
        val rows = JSONArray(SharedFixtures.runNode(listOf("-e", script, module, token, submit)))
        assertTrue(rows.length() > 50)
        for (index in 0 until rows.length()) {
            val row = rows.getJSONArray(index)
            val id = row.getString(0)
            val value = row.getString(1)
            val fits = value.isNotEmpty() && value.length <= 512 && LoginRows.escapedBytes(value) <= 512 && !SharedHostileInputs.hasLoneSurrogate(value)
            val parsed = LoginSubmits.parse(row.getString(2))
            if (fits) {
                assertEquals(id, value, parsed?.username)
                assertEquals(id, value, parsed?.password?.let(::String))
            } else {
                assertNull(id, parsed)
            }
            for (candidate in listOf(value, "loginSubmit:$value", "loginSubmitGone:$value", message("ada", "x").replace(token, value), message("ada", "x").replace(submit, value), message("ada", "x") + value)) {
                LoginSubmits.parse(candidate)?.let { found ->
                    assertTrue(id, found.token == token && found.id == submit)
                    assertTrue(id, found.username == "ada" && String(found.password) == "x")
                }
                LoginSubmits.gone(candidate)?.let { found -> assertTrue(id, found.token.length == 32 && found.id.length == 32) }
            }
        }
    }
}
