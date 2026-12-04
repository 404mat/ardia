package com.ardia.logins

import com.ardia.browser.SharedHostileInputs
import com.ardia.phone.PendingCounts
import com.ardia.sync.PreparedLogin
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
    private val owner = "owner-1"

    private fun message(username: String, password: String, id: String = submit, document: String = token) =
        "loginSubmit:{\"t\":\"$document\",\"s\":\"$id\",\"u\":${JSONObject.quote(username)},\"p\":${JSONObject.quote(password)}}"

    private inner class Rig(isPrivate: Boolean = false) {
        var eligible = true
        var current = true
        val rows = HashMap<String, List<StoredSeal>?>()
        var visible = true
        var now = 1_000L
        var saveResult: Boolean? = true
        var neverSaves = true
        val counted = ArrayList<String>()
        val saved = ArrayList<Triple<String, String, String>>()
        val nevers = ArrayList<String>()
        val posted = ArrayList<String>()
        var failures = 0
        var eligibleAsked = 0
        val sealedFrom = ArrayList<CharArray>()
        val timers = ArrayList<Pair<Long, () -> Unit>>()
        val host = object : LoginSaveHost {
            override fun eligible(origin: String): Boolean {
                eligibleAsked++
                return eligible
            }

            override fun prepare(origin: String, username: String, password: CharArray, done: (PreparedLogin?) -> Unit) {
                sealedFrom += password
                done(PreparedLogin(keys.sealPasswordChars(password, origin, username), "p1", owner, Any(), null))
            }

            override fun stored(origin: PageOrigin, owner: String) = rows[owner] ?: emptyList()

            override fun current(prepared: PreparedLogin) = current

            override fun save(origin: String, username: String, prepared: PreparedLogin, done: (Boolean?) -> Unit) {
                saved += Triple(origin, username, prepared.sealed)
                done(saveResult)
            }

            override fun never(origin: String, done: (Boolean) -> Unit) {
                nevers += origin
                done(neverSaves)
            }

            override fun count(field: String) {
                counted += field
            }

            override fun failed() {
                failures++
            }
        }
        val saves = PageLoginSaves(isPrivate, { "$shop/login" }, host, { visible }, { now }, { delay, work -> timers += delay to work })

        fun hello(document: String = token) = saves.heard("loginSaveHello:{\"t\":\"$document\"}", shop, true, null) { posted += it }

        fun submitted(username: String = "ada", password: String = "hunter2", frame: String = shop, document: String = token) =
            saves.heard(message(username, password, document = document), frame, true, null) { posted += it }

        fun asked(username: String = "ada", password: String = "hunter2"): PageLoginSaves.Ask? {
            hello()
            submitted(username, password)
            commit()
            return saves.ask.value
        }

        fun commit(url: String = "$shop/home") {
            saves.committed(null, url)
            saves.loaded()
            settle()
        }

        fun settle() {
            val due = timers.filter { it.first != PageLoginSaves.WINDOW_MILLIS }
            timers.removeAll(due)
            due.forEach { it.second() }
        }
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
    fun theDestinationOwnersRowsDecideSaveUpdateOrNothing() {
        val sealed = keys.sealPassword("hunter2", shop, "ada")
        assertEquals(SaveKind.SAVE, LoginSaving.decide("ada", sealed, null))
        assertEquals(SaveKind.SAVE, LoginSaving.decide("ada", sealed, listOf(StoredSeal("bob", sealed))))
        assertEquals(SaveKind.UPDATE, LoginSaving.decide("ada", sealed, listOf(StoredSeal("ada", keys.sealPassword("old", shop, "ada")))))
        assertNull(LoginSaving.decide("ada", sealed, listOf(StoredSeal("ada", sealed))))

        val same = Rig().apply { rows[owner] = listOf(StoredSeal("ada", sealed)) }
        assertNull(same.asked())
        assertTrue(same.counted.isEmpty())
        val otherOwner = Rig().apply { rows["owner-2"] = listOf(StoredSeal("ada", sealed)) }
        assertEquals(SaveKind.SAVE, otherOwner.asked()!!.kind)
        val changed = Rig().apply { rows[owner] = listOf(StoredSeal("ada", keys.sealPassword("old", shop, "ada"))) }
        assertEquals(SaveKind.UPDATE, changed.asked()!!.kind)
    }

    @Test
    fun aSubmissionThenACommitAsksOnceAndWipesThePassword() {
        val rig = Rig()
        rig.hello()
        assertEquals(listOf("loginSaveArm:{\"t\":\"$token\"}"), rig.posted)
        rig.hello()
        assertEquals(1, rig.posted.size)
        rig.submitted()
        assertTrue(rig.saves.holdsPassword)
        assertNull(rig.saves.ask.value)
        rig.commit()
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
        rig.commit()
        assertNull(rig.saves.ask.value)

        val failed = Rig()
        failed.hello()
        failed.submitted()
        failed.saves.committed(null, "$shop/login")
        assertTrue(failed.saves.holdsPassword)
        assertNull(failed.saves.ask.value)
        failed.hello("abcdefabcdefabcdefabcdefabcdefab")
        assertFalse(failed.saves.holdsPassword)
        failed.saves.loaded()
        failed.settle()
        assertNull(failed.saves.ask.value)

        val sso = Rig()
        sso.hello()
        sso.submitted()
        sso.saves.committed(null, "https://sso.example/callback")
        assertEquals(SaveKind.SAVE, sso.saves.ask.value!!.kind)

    @Test
    fun neverAStaleSaveAndAFailedSaveAreCountedHonestly() {
        val never = Rig()
        never.saves.answer(never.asked()!!, SaveAnswer.NEVER)
        assertEquals(listOf(shop), never.nevers)
        assertEquals(listOf(PendingCounts.PASSWORDS_SAVE_NEVER), never.counted)

        val neverUnsaved = Rig().apply { neverSaves = false }
        neverUnsaved.saves.answer(neverUnsaved.asked()!!, SaveAnswer.NEVER)
        assertTrue(neverUnsaved.counted.isEmpty())

        val stale = Rig().apply { saveResult = null }
        stale.saves.answer(stale.asked()!!, SaveAnswer.SAVE)
        assertTrue(stale.counted.isEmpty())
        assertEquals(0, stale.failures)

        val failing = Rig().apply { saveResult = false }
        failing.saves.answer(failing.asked()!!, SaveAnswer.SAVE)
        assertEquals(listOf(PendingCounts.PASSWORDS_SAVE_FAILED), failing.counted)
        assertEquals(1, failing.failures)
    }

    @Test
    fun privateTabsSwitchedOffAndNeverSitesAreNotWatched() {
        val private = Rig(isPrivate = true)
        private.hello()
        assertTrue(private.submitted())
        assertFalse(private.saves.holdsPassword)
        assertTrue(private.posted.isEmpty())
        assertEquals(0, private.eligibleAsked)

        val off = Rig().apply { eligible = false }
        off.hello()
        assertTrue(off.posted.isEmpty())
        off.submitted()
        assertFalse(off.saves.holdsPassword)

        val unarmed = Rig()
        unarmed.submitted()
        assertFalse(unarmed.saves.holdsPassword)

        val turnedOffLater = Rig()
        turnedOffLater.hello()
        turnedOffLater.submitted()
        turnedOffLater.eligible = false
        turnedOffLater.saves.recheck()
        assertEquals("loginSaveDisarm:{\"t\":\"$token\"}", turnedOffLater.posted.last())
        assertFalse(turnedOffLater.saves.holdsPassword)
        turnedOffLater.eligible = true
        turnedOffLater.submitted()
        assertFalse(turnedOffLater.saves.holdsPassword)

        val syncMoved = Rig()
        syncMoved.asked()!!
        syncMoved.current = false
        syncMoved.saves.recheck()
        assertNull(syncMoved.saves.ask.value)
    }

    @Test
    fun onlyTheShownTabsOwnFrameAskAndOnlyWithinAMinute() {
        val otherFrame = Rig()
        otherFrame.hello()
        otherFrame.submitted(frame = "https://ads.example")
        assertFalse(otherFrame.saves.holdsPassword)
        assertTrue(otherFrame.saves.heard(message("ada", "hunter2"), shop, false, null) {})
        assertFalse(otherFrame.saves.holdsPassword)

        val late = Rig()
        late.hello()
        late.submitted()
        late.now += PageLoginSaves.WINDOW_MILLIS + 1
        late.commit()
        assertNull(late.saves.ask.value)

        val expired = Rig()
        expired.hello()
        expired.submitted()
        expired.timers.single().let { (delay, work) ->
            assertEquals(PageLoginSaves.WINDOW_MILLIS, delay)
            work()
        }
        assertFalse(expired.saves.holdsPassword)

        val hidden = Rig()
        hidden.hello()
        hidden.submitted()
        hidden.visible = false
        hidden.commit()
        assertNull(hidden.saves.ask.value)
        assertFalse(hidden.saves.holdsPassword)
    }

    @Test
    fun aFieldThatGoesAwayAsksForItsOwnSubmissionOnlyAndChargesNothing() {
        val rig = Rig()
        rig.hello()
        rig.submitted()
        repeat(10) { rig.saves.heard("loginSubmitGone:{\"t\":\"$token\",\"s\":\"${"0".repeat(32)}\"}", shop, true, null) {} }
        assertNull(rig.saves.ask.value)
        assertTrue(rig.saves.holdsPassword)
        rig.saves.heard("loginSubmitGone:{\"t\":\"$token\",\"s\":\"$submit\"}", shop, true, null) {}
        assertEquals(SaveKind.SAVE, rig.saves.ask.value!!.kind)
        rig.saves.dropAsk()
        assertNull(rig.saves.ask.value)
    }

    @Test
    fun theLatestSubmissionWinsAndARejectedOneWipesTheOlder() {
        val rig = Rig()
        rig.hello()
        rig.submitted(password = "first")
        rig.submitted(password = "second")
        assertTrue(rig.sealedFrom.isEmpty())
        rig.commit()
        rig.saves.answer(rig.saves.ask.value!!, SaveAnswer.SAVE)
        assertEquals(keys.sealPassword("second", shop, "ada"), rig.saved.single().third)

        val flood = Rig()
        flood.hello()
        repeat(5) { flood.submitted(password = "wrong$it") }
        assertTrue(flood.saves.holdsPassword)
        flood.submitted(password = "right")
        assertFalse(flood.saves.holdsPassword)
        flood.commit()
        assertNull(flood.saves.ask.value)
        flood.now += 10_001
        flood.submitted(password = "later")
        assertTrue(flood.saves.holdsPassword)

        val nextDocument = Rig()
        nextDocument.hello()
        repeat(5) { nextDocument.submitted(password = "wrong$it") }
        val other = "abcdefabcdefabcdefabcdefabcdefab"
        nextDocument.hello(other)
        nextDocument.submitted(password = "right", document = other)
        assertTrue(nextDocument.saves.holdsPassword)
    }

    @Test
    fun aSubmissionIsOnlyItsTokenIdAndTwoStrings() {
        val parsed = LoginSubmits.parse(message("ada@shop.example", "p\"a\\s/s\n\u2028🔑"))!!
        assertEquals(token, parsed.token)
        assertEquals(submit, parsed.id)
        assertEquals("ada@shop.example", parsed.username)
        assertEquals("p\"a\\s/s\n\u2028🔑", String(parsed.password))
        assertEquals("", LoginSubmits.parse(message("", "x"))!!.username)
        assertEquals(2_048, LoginSubmits.parse(message("ada", "é".repeat(2_048)))!!.password.size)
        assertEquals("a\u200Db", LoginSubmits.parse(message("a\u200Db", "x"))!!.username)
        assertEquals("A", String(LoginSubmits.parse("loginSubmit:{\"t\":\"$token\",\"s\":\"$submit\",\"u\":\"\",\"p\":\"\\u0041\"}")!!.password))
        for (bad in listOf(
            message("ada", ""),
            message("ada", "x".repeat(LoginSubmits.LONGEST_PASSWORD + 1)),
            message("ada", "é".repeat(2_049)),
            "loginSubmit:{\"t\":\"$token\",\"s\":\"$submit\",\"u\":\"a\",\"p\":\"\\u\u0661\u0662\u0663\u0664\"}",
            message("a".repeat(513), "x"),
            message("ada", "\ud800"),
            message("\udc00", "x"),
            message("a\u200Eb", "x"),
            message("a\uE000b", "x"),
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
            val fits = value.isNotEmpty() && value.length <= 512 && LoginSubmits.usernameFits(value) && !SharedHostileInputs.hasLoneSurrogate(value)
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
