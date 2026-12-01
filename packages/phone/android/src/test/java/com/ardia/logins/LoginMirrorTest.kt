package com.ardia.logins

import com.ardia.sync.SyncedLogin
import com.ardia.sync.SyncedLoginKey
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LoginMirrorTest {
    private val shopAda = "https://shop.example" to "ada"

    private fun ready(rig: Rig = Rig()): Rig {
        assertTrue(rig.mirror.session(connection("s1")))
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse"), rig.replica.login("https://bank.example:8443", "luke", "hunter2")))
        assertEquals(2, rig.mirror.offerable)
        return rig
    }

    private fun holdsNothing(rig: Rig) {
        assertEquals(0, rig.mirror.offerable)
        assertFalse(rig.storeFile.exists())
        assertEquals(LoginKeyState.MISSING, rig.keys.state())
    }

    @Test
    fun theRuleTableDecidesEveryPass() {
        data class Row(val name: String, val setup: (Rig) -> Unit, val expectHeld: Boolean)
        val rows = listOf(
            Row("a: no connection revokes", { it.mirror.session(null) }, false),
            Row("a: another connection revokes before its first view", { it.mirror.session(connection("s2", 2)) }, false),
            Row("b: switch off revokes", { it.conditions.on = false; it.view(owner("p1")) }, false),
            Row("b: lock not ready revokes", { it.conditions.ready = false; it.view(owner("p1")) }, false),
            Row("b: switch off revokes on reconcile without a view", { it.conditions.on = false; it.mirror.reconcile() }, false),
            Row("c: an unread view changes nothing", { it.view(owner("p1"), current = false) }, true),
            Row("c: a view without logins changes nothing", { it.mirror.mirror(connection("s1"), null, it.profiles, true, it.replica.open, true) }, true),
            Row("c: a view for another session changes nothing", { it.view(owner("p1"), session = connection("s9")) }, true),
            Row("d: a current view reconciles", { it.view(owner("p1", it.replica.login("https://shop.example", "ada", "correct horse"))) }, true),
        )
        for (row in rows) {
            val rig = ready()
            row.setup(rig)
            if (row.expectHeld) assertTrue(row.name, rig.mirror.offerable > 0) else holdsNothing(rig)
        }
    }

    @Test
    fun startupOffersNothingUntilTheSessionIsConfirmedAndThenOnlyItsOwnStore() {
        val rig = ready()
        val restarted = rig.fresh()
        assertEquals(0, restarted.mirror.offerable)
        restarted.view(owner("p1"), current = false)
        assertEquals(0, restarted.mirror.offerable)
        assertTrue(restarted.mirror.session(connection("s1")))
        assertEquals(2, restarted.mirror.offerable)
        val other = rig.fresh()
        assertTrue(other.mirror.session(connection("s2", 2)))
        holdsNothing(other)
    }

    @Test
    fun aCurrentViewWithNoOwnersChangesNoOwnerButACompleteEmptyOwnerEmptiesIt() {
        val rig = ready()
        rig.view()
        assertEquals(2, rig.mirror.offerable)
        rig.view(owner("p1"))
        assertEquals(0, rig.mirror.offerable)
    }

    @Test
    fun onlyACompletePresenceSetRemovesAndAnOwnerLeftOutIsUntouched() {
        val rig = ready()
        val work = rig.replica.login("https://work.example", "ada", "w")
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse"), rig.replica.login("https://bank.example:8443", "luke", "hunter2")), owner("p2", work))
        assertEquals(3, rig.mirror.offerable)
        rig.view(owner("p1", complete = false, present = emptyList()))
        assertEquals(3, rig.mirror.offerable)
        rig.view(owner("p2", work))
        assertEquals(3, rig.mirror.offerable)
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse")), owner("p2", work))
        assertEquals(listOf("ada"), rig.offered("https://shop.example").map { it.username })
        assertTrue(rig.offered("https://bank.example:8443").isEmpty())
    }

    @Test
    fun aPresentLoginWithAnUnusableSealKeepsItsGoodEntry() {
        val rig = ready()
        rig.view(SyncedLoginOwnerOf("p1", present = listOf(shopAda, "https://bank.example:8443" to "luke"), logins = listOf(SyncedLogin("https://shop.example", "ada", ""), SyncedLogin("https://bank.example:8443", "luke", "x".repeat(20_000)))))
        assertEquals(2, rig.mirror.offerable)
        assertEquals("correct horse", rig.password(rig.offered("https://shop.example").single()))
    }

    @Test
    fun aFailedOpenKeepsOnlyThatLoginAndDeletionsStillApply() {
        val rig = ready()
        val changed = rig.replica.login("https://shop.example", "ada", "a new password")
        rig.view(owner("p1", changed), open = { if (it == changed) null else rig.replica.open(it) })
        assertEquals("correct horse", rig.password(rig.offered("https://shop.example").single()))
        assertTrue(rig.offered("https://bank.example:8443").isEmpty())
        assertEquals(listOf("passwords_open_failed" to 1), rig.counted)
    }

    @Test
    fun aFailedOpenIsRetriedLaterOnAnUnchangedViewAndCountedOnce() {
        val rig = ready()
        val changed = rig.replica.login("https://shop.example", "ada", "a new password")
        var opens = true
        val flaky = { login: SyncedLogin -> if (login == changed && opens) null else rig.replica.open(login) }
        rig.view(owner("p1", changed), open = flaky)
        rig.view(owner("p1", changed), open = flaky)
        assertEquals(1, rig.counted.size)
        opens = false
        rig.clock += 10 * 60_000
        rig.view(owner("p1", changed), open = flaky)
        assertEquals("a new password", rig.password(rig.offered("https://shop.example").single()))
    }

    @Test
    fun aRevokeFromReconcileForgetsTheLastPassSoTheMirrorRebuilds() {
        val rig = ready()
        val view = owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse"), rig.replica.login("https://bank.example:8443", "luke", "hunter2"))
        rig.conditions.ready = false
        rig.mirror.reconcile()
        holdsNothing(rig)
        rig.conditions.ready = true
        rig.view(view)
        assertEquals(2, rig.mirror.offerable)
    }

    @Test
    fun aRevokeDuringARunningPassDropsThatPass() {
        val rig = ready()
        val fresh = rig.replica.login("https://new.example", "ada", "n")
        rig.view(owner("p1", fresh, rig.replica.login("https://shop.example", "ada", "correct horse")), open = { login ->
            if (login == fresh) {
                rig.mirror.revoke()
                rig.keys.create()
            }
            rig.replica.open(login)
        })
        assertEquals(0, rig.mirror.offerable)
        assertFalse(rig.storeFile.exists())
    }

    @Test
    fun anAuthorizedFillAfterARevokeDeliversNothing() {
        val rig = ready()
        val entry = rig.offered("https://shop.example").single()
        val cipher = rig.keys.decrypter()
        rig.mirror.revoke()
        var delivered: CharArray? = null
        assertNull(rig.mirror.dispatch(entry, cipher) { delivered = it; true })
        assertNull(delivered)
    }

    @Test
    fun theDeliveredPasswordIsWipedAfterTheHandoff() {
        val rig = ready()
        var seen: CharArray? = null
        assertEquals(true, rig.mirror.dispatch(rig.offered("https://shop.example").single(), rig.keys.decrypter()) { seen = it; String(it) == "correct horse" })
        assertTrue(seen!!.all { it == '\u0000' })
    }

    @Test
    fun aRevokeThatCantDeleteIsReturnedCountedAndShown() {
        val rig = ready()
        rig.keys.stuck = true
        assertFalse(rig.mirror.revoke())
        assertTrue(rig.mirror.revokeFailed)
        assertEquals(0, rig.mirror.offerable)
        assertTrue(rig.counted.contains("passwords_store_failed" to 1))
        rig.keys.stuck = false
        assertTrue(rig.mirror.revoke())
        assertFalse(rig.mirror.revokeFailed)
    }

    @Test
    fun anInvalidatedKeyIsRevokedAndTheMirrorRebuiltFromTheView() {
        val rig = ready()
        val before = rig.offered("https://shop.example").single()
        rig.keys.invalidated = true
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse")), force = true)
        val after = rig.offered("https://shop.example").single()
        assertTrue(after.generation > before.generation)
        assertEquals("correct horse", rig.password(after))
        assertEquals(2, rig.keys.made)
    }

    @Test
    fun noLockScreenMeansNoMirror() {
        val rig = Rig()
        rig.keys.creatable = false
        assertTrue(rig.mirror.session(connection("s1")))
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "x")))
        holdsNothing(rig)
    }

    @Test
    fun twoOwnersWithTheSameLoginKeepTwoEntriesToldApartByProfile() {
        val rig = Rig()
        rig.mirror.session(connection("s1"))
        val same = rig.replica.login("https://shop.example", "ada", "same")
        rig.view(owner("p1", same), owner("p2", same))
        assertEquals(setOf("Personal", "Work"), rig.offered("https://shop.example").map { it.profile }.toSet())
    }

    @Test
    fun theCapAndBudgetHoldOnPublicationAndDeletionsStillApply() {
        val rig = ready()
        val many = (0 until LoginVault.MOST_RECORDS + 3).map { SyncedLogin("https://s$it.example", "u", "x") }
        rig.view(owner("p1", *many.toTypedArray(), complete = false), open = { "pw".toCharArray() })
        assertEquals(LoginVault.MOST_RECORDS, rig.mirror.offerable)
        rig.view(owner("p1", *many.drop(10).toTypedArray()), open = { "pw".toCharArray() })
        assertTrue(rig.mirror.offerable <= LoginVault.MOST_RECORDS)
        assertTrue(rig.offered("https://shop.example").isEmpty())
    }

    @Test
    fun anEmptyPasswordIsNeverPublished() {
        val rig = Rig()
        rig.mirror.session(connection("s1"))
        rig.view(owner("p1", SyncedLogin("https://shop.example", "ada", "s")), open = { CharArray(0) })
        assertEquals(0, rig.mirror.offerable)
    }

    @Test
    fun hostileRecordsNeverReachTheIndex() {
        val rig = Rig()
        rig.mirror.session(connection("s1"))
        val hostile = SharedFixtures.hostile.flatMap { (_, value) ->
            listOf(SyncedLogin(value, "ada", "s"), SyncedLogin("https://$value", "ada", "s"), SyncedLogin("https://shop.example", value, "s"), SyncedLogin("https://shop.example", "ada$value", "s"))
        }
        rig.view(owner("p1", *hostile.toTypedArray(), complete = false), open = { "pw".toCharArray() })
        rig.view(owner("bad owner\n", SyncedLogin("https://evil.example", "x", "s")), open = { "pw".toCharArray() })
        for (fine in SharedFixtures.fineOrigins) rig.offered(fine)
        val all = SharedFixtures.fineOrigins.flatMap { rig.offered(it) }
        assertTrue(all.all { LoginOrigin.parse(it.origin.serialized)?.serialized == it.origin.serialized && LoginOrigin.isUsername(it.username) })
        assertTrue(rig.offered("https://evil.example").isEmpty())
    }

    private fun SyncedLoginOwnerOf(owner: String, present: List<Pair<String, String>>, logins: List<SyncedLogin>) =
        com.ardia.sync.SyncedLoginOwner(owner, true, present.map { SyncedLoginKey(it.first, it.second) }, logins)

    @Test
    fun aPassFromAnOlderConnectionSerialDoesNothingEvenWithTheSameId() {
        val rig = ready()
        assertTrue(rig.mirror.session(null))
        assertTrue(rig.mirror.session(connection("s1", 2)))
        assertFalse(rig.mirror.session(connection("s1", 1)))
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse")), session = connection("s1", 1))
        assertEquals(0, rig.mirror.offerable)
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse")), session = connection("s1", 2))
        assertEquals(1, rig.mirror.offerable)
    }
}
