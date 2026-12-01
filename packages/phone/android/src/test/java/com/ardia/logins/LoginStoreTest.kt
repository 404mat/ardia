package com.ardia.logins

import com.ardia.sync.SyncedLogin
import java.io.File
import java.nio.file.Files
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LoginStoreTest {
    private fun ready(rig: Rig = Rig()): Rig {
        assertFalse(rig.store.session(connection("s1")))
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse"), rig.replica.login("https://bank.example:8443", "luke", "hunter2")))
        assertEquals(2, rig.store.count)
        return rig
    }

    private fun holdsNothing(rig: Rig) {
        assertEquals(0, rig.store.count)
        assertEquals(emptyList<String>(), rig.onDisk())
        assertEquals(emptyList<String>(), rig.keys.activations())
    }

    @Test
    fun theRuleTableDecidesEveryInput() {
        val base = LoginInputs(confirmed = true, connected = true, stored = StoredBinding.BOUND_HERE, leftovers = false, switchOn = true, lock = Readiness.READY, key = Readiness.READY, view = ViewState.CHANGED)
        val rows = listOf(
            base.copy(confirmed = false, connected = false) to Decision.HOLD,
            base.copy(confirmed = false, connected = false, switchOn = false, lock = Readiness.NOT_READY) to Decision.HOLD,
            base.copy(connected = false) to Decision.REVOKE,
            base.copy(connected = false, lock = Readiness.UNKNOWN, stored = StoredBinding.UNREADABLE) to Decision.REVOKE,
            base.copy(stored = StoredBinding.BOUND_ELSEWHERE) to Decision.REVOKE,
            base.copy(switchOn = false) to Decision.REVOKE,
            base.copy(lock = Readiness.NOT_READY) to Decision.REVOKE,
            base.copy(key = Readiness.NOT_READY) to Decision.REVOKE,
            base.copy(lock = Readiness.UNKNOWN) to Decision.HOLD,
            base.copy(key = Readiness.UNKNOWN) to Decision.HOLD,
            base.copy(stored = StoredBinding.UNREADABLE) to Decision.HOLD,
            base.copy(stored = StoredBinding.NONE, leftovers = null) to Decision.HOLD,
            base.copy(stored = StoredBinding.NONE, leftovers = true) to Decision.REVOKE,
            base.copy(view = ViewState.UNREAD) to Decision.HOLD,
            base.copy(view = ViewState.SAME) to Decision.HOLD,
            base to Decision.ACTIVATE,
            base.copy(stored = StoredBinding.NONE, view = ViewState.CHANGED) to Decision.ACTIVATE,
            base.copy(stored = StoredBinding.NONE, view = ViewState.UNREAD) to Decision.HOLD,
        )
        for ((inputs, expected) in rows) assertEquals(inputs.toString(), expected, LoginRules.decide(inputs))
    }

    @Test
    fun theStoreFollowsTheTable() {
        data class Row(val name: String, val act: (Rig) -> Unit, val held: Boolean)
        val rows = listOf(
            Row("no connection revokes", { it.store.session(null) }, false),
            Row("another connection revokes before its first view", { it.store.session(connection("s2", 2)) }, false),
            Row("switch off revokes on the observation itself", { it.conditions.on = false; it.store.reconcile() }, false),
            Row("lock gone revokes", { it.conditions.lock = Readiness.NOT_READY; it.store.reconcile() }, false),
            Row("key gone revokes", { it.keys.invalidated += it.keys.pairs.keys; it.store.reconcile() }, false),
            Row("lock unknown changes nothing", { it.conditions.lock = Readiness.UNKNOWN; it.view(owner("p1")) }, true),
            Row("key unknown changes nothing", { it.keys.unknown = true; it.view(owner("p1")) }, true),
            Row("an unread view changes nothing", { it.view(owner("p1"), current = false) }, true),
            Row("a view for an older serial changes nothing", { it.view(owner("p1"), session = connection("s1", 0)) }, true),
        )
        for (row in rows) {
            val rig = ready()
            row.act(rig)
            if (row.held) {
                assertEquals(row.name, listOf(LoginFiles.INDEX, LoginFiles.KEY, LoginFiles.STATE), rig.onDisk())
                assertEquals(row.name, 1, rig.keys.activations()!!.size)
            } else {
                holdsNothing(rig)
            }
        }
    }

    @Test
    fun anUnchangedViewKeepsItsActivationAndAChangeMakesANewOne() {
        val rig = ready()
        val first = rig.store.activation
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse"), rig.replica.login("https://bank.example:8443", "luke", "hunter2")))
        assertEquals(first, rig.store.activation)
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse")))
        assertNotEquals(first, rig.store.activation)
        assertEquals(listOf(rig.store.activation), rig.keys.activations())
        assertEquals("correct horse", rig.password(rig.offered("https://shop.example").single()))
        assertTrue(rig.offered("https://bank.example:8443").isEmpty())
    }

    @Test
    fun aCrashAtAnyStepOfActivationLeavesNothingFillable() {
        for (step in listOf(LoginFiles.KEY, LoginFiles.INDEX, LoginFiles.STATE)) {
            val rig = ready()
            val before = rig.offered("https://shop.example").single()
            val cipher = rig.authorize(before)
            rig.files.crashOn = step
            try {
                rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "new password")))
                error("the pass should have died at $step")
            } catch (crash: Crash) {
            }
            val restarted = rig.fresh()
            assertEquals(step, 0, restarted.store.count)
            assertNull(step, restarted.store.dispatch(before, cipher) { String(it) })
            assertTrue(step, restarted.store.session(connection("s1")).not())
            assertEquals(step, 0, restarted.store.count)
            holdsNothing(restarted)
            restarted.view(owner("p1", restarted.replica.login("https://shop.example", "ada", "new password")))
            assertEquals(step, "new password", restarted.password(restarted.offered("https://shop.example").single()))
        }
    }

    @Test
    fun aFailedActivationMeansNoPasswordsNotThePreviousList() {
        for (fail in listOf<(Rig) -> Unit>({ it.keys.creatable = false }, { it.files.failOn = LoginFiles.INDEX }, { it.files.failOn = LoginFiles.STATE })) {
            val rig = ready()
            val old = rig.offered("https://bank.example:8443").single()
            val cipher = rig.authorize(old)
            fail(rig)
            rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse")))
            assertEquals(0, rig.store.count)
            assertTrue(rig.offered("https://bank.example:8443").isEmpty())
            assertNull(rig.store.dispatch(old, cipher) { String(it) })
            holdsNothing(rig)
            assertTrue(rig.counted.contains("passwords_store_failed" to 1))
        }
    }

    @Test
    fun aViewThatRemovesALoginWhileActivationFailsLeavesNothingFillable() {
        val rig = ready()
        val removed = rig.offered("https://bank.example:8443").single()
        val cipher = rig.authorize(removed)
        rig.keys.creatable = false
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse")))
        assertNull(rig.store.dispatch(removed, cipher) { String(it) })
        assertTrue(rig.offered("https://shop.example").isEmpty())
        holdsNothing(rig)
    }

    @Test
    fun revokeLeavesNoKeyPairAndNoFiles() {
        val rig = ready()
        File(rig.directory, "logins.json").writeText("{}")
        assertTrue(rig.store.revoke())
        holdsNothing(rig)
        assertFalse(rig.store.revokeFailed)
    }

    @Test
    fun aReaderThatReconcilesOnEveryChangeSettlesAfterStopSyncing() {
        val rig = ready()
        var seen = LoginStore.changes.value
        assertTrue(rig.store.session(null))
        var rounds = 0
        while (LoginStore.changes.value != seen && rounds < 20) {
            seen = LoginStore.changes.value
            assertFalse(rig.store.reconcile())
            rounds += 1
        }
        assertTrue("a reader reconciled $rounds times", rounds <= 2)
        assertEquals(1, rig.lab.count { it.startsWith("revoked") })
        holdsNothing(rig)
        assertFalse(rig.store.revokeFailed)
    }

    @Test
    fun aRevokeThatCantFinishSaysSoAndStillLeavesNothingFillable() {
        for (fault in listOf<(Rig) -> Unit>({ it.keys.stuck = true }, { it.keys.unreadable = true }, { it.files.stuckDelete = true })) {
            val rig = ready()
            val entry = rig.offered("https://shop.example").single()
            val cipher = rig.authorize(entry)
            fault(rig)
            assertFalse(rig.store.revoke())
            assertTrue(rig.store.revokeFailed)
            assertEquals(0, rig.store.count)
            assertNull(rig.store.dispatch(entry, cipher) { String(it) })
            assertTrue(rig.counted.contains("passwords_store_failed" to 1))
            if (!rig.files.stuckDelete) assertFalse(File(rig.directory, LoginFiles.STATE).exists())
            rig.keys.stuck = false
            rig.keys.unreadable = false
            rig.files.stuckDelete = false
            rig.store.reconcile()
            holdsNothing(rig)
            assertFalse(rig.store.revokeFailed)
        }
    }

    @Test
    fun aTransientReadErrorDeletesNothing() {
        val rig = ready()
        rig.files.unreadable = true
        assertFalse(rig.store.session(connection("s1", 2)))
        rig.view(owner("p1"), session = connection("s1", 2))
        assertEquals(listOf(LoginFiles.INDEX, LoginFiles.KEY, LoginFiles.STATE), rig.onDisk())
        assertEquals(1, rig.keys.activations()!!.size)
        assertEquals(0, rig.store.count)
        rig.files.unreadable = false
        assertTrue(rig.store.reconcile())
        assertEquals(2, rig.store.count)
    }

    @Test
    fun aPickFromAnOlderActivationIsRefused() {
        val rig = ready()
        val old = rig.offered("https://shop.example").single()
        val cipher = rig.authorize(old)
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse")))
        assertNull(rig.store.dispatch(old, cipher) { String(it) })
        assertNull(rig.store.dispatch(old.copy(activation = rig.store.activation!!), cipher) { String(it) })
        assertEquals("correct horse", rig.password(rig.offered("https://shop.example").single()))
    }

    @Test
    fun aDeletedThenRecreatedIdenticalLoginRefusesTheOldPick() {
        val rig = ready()
        val shop = rig.replica.login("https://shop.example", "ada", "correct horse")
        val bank = rig.replica.login("https://bank.example:8443", "luke", "hunter2")
        val old = rig.offered("https://shop.example").single()
        val cipher = rig.authorize(old)
        rig.view(owner("p1", bank))
        rig.view(owner("p1", shop, bank))
        val fresh = rig.offered("https://shop.example").single()
        assertEquals(old.id, fresh.id)
        assertNotEquals(old.activation, fresh.activation)
        assertNull(rig.store.dispatch(old, cipher) { String(it) })
        assertEquals("correct horse", rig.password(fresh))
    }

    @Test
    fun aWrappedKeyFromOneActivationWithAnIndexFromAnotherIsRefused() {
        val rig = ready()
        val keyA = File(rig.directory, LoginFiles.KEY).readText()
        val activationA = rig.store.activation!!
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse")))
        val entryB = rig.offered("https://shop.example").single()
        val keyB = File(rig.directory, LoginFiles.KEY).readText()
        File(rig.directory, LoginFiles.KEY).writeText(keyA)
        assertNull(rig.password(entryB))
        File(rig.directory, LoginFiles.KEY).writeText(keyA.replace(activationA, entryB.activation))
        assertNull(rig.password(entryB))
        File(rig.directory, LoginFiles.KEY).writeText(keyB)
        assertEquals("correct horse", rig.password(entryB))
    }

    @Test
    fun aKeyWrappedForAnotherConnectionIsRefused() {
        val rig = ready()
        val entry = rig.offered("https://shop.example").single()
        val other = rig.replica.keys.wrapPasswordKey(rig.keys.pairs[entry.activation]!!.public, LoginRows.binding(entry.activation, "s9"))
        val key = File(rig.directory, LoginFiles.KEY).readText()
        val wrapped = Regex("\"wrapped\":\"([^\"]+)\"").find(key)!!.groupValues[1]
        File(rig.directory, LoginFiles.KEY).writeText(key.replace(wrapped, java.util.Base64.getEncoder().encodeToString(other)))
        assertNull(rig.password(entry))
    }

    @Test
    fun aFillPausedBeforeDispatchNeverCompletesAfterRevokeReturns() {
        val rig = ready()
        val entry = rig.offered("https://shop.example").single()
        val cipher = rig.authorize(entry)
        val inside = CountDownLatch(1)
        val release = CountDownLatch(1)
        val delivered = AtomicLong(0)
        val revoked = AtomicLong(0)
        val filler = Thread {
            rig.store.dispatch(entry, cipher) {
                inside.countDown()
                release.await(5, TimeUnit.SECONDS)
                delivered.set(System.nanoTime())
                true
            }
        }
        filler.start()
        assertTrue(inside.await(5, TimeUnit.SECONDS))
        val revoker = Thread {
            rig.store.revoke()
            revoked.set(System.nanoTime())
        }
        revoker.start()
        Thread.sleep(200)
        assertEquals(0, revoked.get())
        release.countDown()
        filler.join(5_000)
        revoker.join(5_000)
        assertTrue(delivered.get() in 1 until revoked.get())
        assertNull(rig.store.dispatch(entry, cipher) { true })
    }

    @Test
    fun theDeliveredPasswordIsWipedAfterTheHandoff() {
        val rig = ready()
        var seen: CharArray? = null
        assertEquals(true, rig.store.dispatch(rig.offered("https://shop.example").single(), rig.authorize(rig.offered("https://shop.example").single())) { seen = it; String(it) == "correct horse" })
        assertTrue(seen!!.all { it == '\u0000' })
    }

    @Test
    fun noFillWhileTheSwitchOrLockIsntReady() {
        for (change in listOf<(Rig) -> Unit>({ it.conditions.on = false }, { it.conditions.lock = Readiness.NOT_READY }, { it.conditions.lock = Readiness.UNKNOWN })) {
            val rig = ready()
            val entry = rig.offered("https://shop.example").single()
            val cipher = rig.authorize(entry)
            change(rig)
            assertNull(rig.store.dispatch(entry, cipher) { String(it) })
        }
    }

    @Test
    fun startupOffersNothingUntilTheConnectionIsConfirmedAndThenItsOwnIndex() {
        val rig = ready()
        val restarted = rig.fresh()
        assertEquals(0, restarted.store.count)
        restarted.view(owner("p1"))
        assertEquals(0, restarted.store.count)
        assertTrue(restarted.store.session(connection("s1")))
        assertEquals(2, restarted.store.count)
        val other = rig.fresh()
        other.store.session(connection("s2"))
        holdsNothing(other)
    }

    @Test
    fun beforeSyncNamesItsConnectionAtLaunchNothingIsOfferedAndNothingDeleted() {
        val rig = ready()
        val activation = rig.store.activation
        val restarted = rig.fresh()
        assertFalse(restarted.store.reconcile())
        restarted.view(owner("p1"))
        assertEquals(0, restarted.store.count)
        assertEquals(listOf(LoginFiles.INDEX, LoginFiles.KEY, LoginFiles.STATE), restarted.onDisk())
        assertEquals(listOf(activation), restarted.keys.activations())
        assertTrue(restarted.store.session(connection("s1")))
        assertEquals(activation, restarted.store.activation)
        assertEquals(2, restarted.store.count)
    }

    @Test
    fun aTamperedIndexOffersNothing() {
        val rig = ready()
        val index = File(rig.directory, LoginFiles.INDEX)
        index.writeText(index.readText().replace("bank.example", "evil.example"))
        val restarted = rig.fresh()
        restarted.store.session(connection("s1"))
        assertTrue(restarted.offered("https://evil.example:8443").isEmpty())
        assertEquals(0, restarted.store.count)
    }

    @Test
    fun aPassFromAnOlderConnectionSerialDoesNothingEvenWithTheSameId() {
        val rig = ready()
        assertTrue(rig.store.session(null))
        assertFalse(rig.store.session(connection("s1", 2)))
        assertFalse(rig.store.session(connection("s1", 1)))
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse")), session = connection("s1", 1))
        assertEquals(0, rig.store.count)
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse")), session = connection("s1", 2))
        assertEquals(1, rig.store.count)
    }

    @Test
    fun twoOwnersWithTheSameLoginKeepTwoEntriesToldApartByProfile() {
        val rig = Rig()
        rig.store.session(connection("s1"))
        val same = rig.replica.login("https://shop.example", "ada", "same")
        rig.view(owner("p1", same), owner("p2", same))
        assertEquals(setOf("Personal", "Work"), rig.offered("https://shop.example").map { it.profile }.toSet())
    }

    @Test
    fun aSealThatWontOpenIsCountedAtFillTimeAndFillsNothing() {
        val rig = Rig()
        rig.store.session(connection("s1"))
        val other = Replica(seed = 7)
        rig.view(owner("p1", other.login("https://shop.example", "ada", "elsewhere")))
        val entry = rig.offered("https://shop.example").single()
        assertNull(rig.password(entry))
        assertTrue(rig.counted.contains("passwords_open_failed" to 1))
    }

    @Test
    fun hostileRecordsNeverReachTheIndex() {
        val rig = Rig()
        rig.store.session(connection("s1"))
        val hostile = SharedFixtures.hostile.flatMap { (_, value) ->
            listOf(SyncedLogin(value, "ada", "c2VhbGVk"), SyncedLogin("https://$value", "ada", "c2VhbGVk"), SyncedLogin("https://shop.example", "ada$value", "c2VhbGVk"), SyncedLogin("https://shop.example", "ada", value))
        }
        rig.view(owner("p1", *hostile.toTypedArray()), owner("bad owner\n", SyncedLogin("https://evil.example", "x", "c2VhbGVk")))
        val index = File(rig.directory, LoginFiles.INDEX).readText()
        val rows = org.json.JSONObject(index).getJSONArray("rows")
        for (i in 0 until rows.length()) {
            val row = rows.getJSONObject(i)
            assertEquals(row.getString("origin"), LoginOrigin.parse(row.getString("origin"))?.serialized)
            assertTrue(LoginOrigin.isUsername(row.getString("username")))
            assertTrue(LoginRows.isSeal(row.getString("sealed")))
        }
        assertTrue(rig.offered("https://evil.example").isEmpty())
    }

    @Test
    fun aPassWhoseGenerationMovedWhileItReadTheViewIsDropped() {
        val rig = ready()
        val before = rig.store.activation
        var fired = false
        val owners = object : java.util.AbstractList<com.ardia.sync.SyncedLoginOwner>() {
            private val real = listOf(owner("p1", rig.replica.login("https://shop.example", "ada", "stale")))

            override val size: Int get() = real.size

            override fun get(index: Int): com.ardia.sync.SyncedLoginOwner {
                if (!fired) {
                    fired = true
                    rig.conditions.on = false
                    rig.store.revoke()
                    rig.conditions.on = true
                }
                return real[index]
            }
        }
        rig.store.mirror(connection("s1"), owners, false, rig.profiles, true, rig.replica.wrapper)
        assertTrue(fired)
        assertEquals(0, rig.store.count)
        holdsNothing(rig)
        assertTrue(rig.lab.any { it.startsWith("pass dropped") })
        assertNotEquals(before, rig.store.activation)
    }

    @Test
    fun aRevokeThatCantTakeTheLockDeniesAtOnceAndFinishesLater() {
        val rig = ready()
        val entry = rig.offered("https://shop.example").single()
        val cipher = rig.authorize(entry)
        val inside = CountDownLatch(1)
        val release = CountDownLatch(1)
        val holder = Thread {
            rig.store.dispatch(entry, cipher) {
                inside.countDown()
                release.await(5, TimeUnit.SECONDS)
                true
            }
        }
        holder.start()
        assertTrue(inside.await(5, TimeUnit.SECONDS))
        assertFalse(rig.store.revoke())
        assertTrue(rig.store.revokePending)
        assertTrue(rig.store.revokeFailed)
        assertEquals(0, rig.store.count)
        assertFalse(File(rig.directory, LoginFiles.STATE).exists())
        assertEquals(emptyList<String>(), rig.keys.activations())
        release.countDown()
        holder.join(5_000)
        assertEquals(0, rig.owedDone)
        rig.store.reconcile()
        assertFalse(rig.store.revokePending)
        assertFalse(rig.store.revokeFailed)
        assertEquals(1, rig.owedDone)
        holdsNothing(rig)
    }

    @Test
    fun countsAreNeverSentWhileTheLockIsHeld() {
        val rig = ready()
        rig.keys.creatable = false
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "x")))
        rig.keys.creatable = true
        rig.view(owner("p1", Replica(seed = 3).login("https://shop.example", "ada", "x")))
        assertNull(rig.password(rig.offered("https://shop.example").single()))
        assertTrue(rig.counted.contains("passwords_store_failed" to 1))
        assertTrue(rig.counted.contains("passwords_open_failed" to 1))
        assertFalse(rig.countedUnderLock)
    }

    @Test
    fun theWorstCaseListTheCompanionCanEmitFitsTheIndexAndReadsBack() {
        val rig = Rig(directory = Files.createTempDirectory("worst").toFile())
        val ownerId = "o".repeat(128)
        val profileName = "\"".repeat(120)
        val profiles = listOf(profile(ownerId, profileName))
        val username = "\"".repeat(LoginRows.LONGEST_USERNAME_BYTES / 2)
        val logins = (0 until LoginRows.MOST_LOGINS).map { i ->
            val host = "h$i-" + "x".repeat(55) + "." + "y".repeat(60) + "." + "z".repeat(60) + ".example"
            com.ardia.sync.SyncedLogin("https://$host", username, "////")
        }
        val eligible = LoginRows.eligible(listOf(owner(ownerId, *logins.toTypedArray())), profiles, false)
        assertEquals(LoginRows.MOST_LOGINS, eligible.rows.size)
        assertFalse(eligible.truncated)
        assertTrue(eligible.rows.sumOf { LoginRows.charge(it).toLong() } <= LoginRows.MOST_LOGIN_BYTES)
        rig.store.session(connection("s1"))
        rig.store.mirror(connection("s1"), listOf(owner(ownerId, *logins.toTypedArray())), false, profiles, true, rig.replica.wrapper)
        assertEquals(LoginRows.MOST_LOGINS, rig.store.count)
        assertTrue(File(rig.directory, LoginFiles.INDEX).length() <= LoginRows.MOST_INDEX_BYTES)
        val restarted = rig.fresh()
        restarted.store.session(connection("s1"))
        assertEquals(LoginRows.MOST_LOGINS, restarted.store.count)
    }

    @Test
    fun aStrandedPartialIsRemovedWhenAnActivationStartsAndOnRevoke() {
        val rig = ready()
        File(rig.directory, "index.partial").writeText("half")
        rig.view(owner("p1", rig.replica.login("https://shop.example", "ada", "correct horse")))
        assertFalse(File(rig.directory, "index.partial").exists())
        File(rig.directory, "state.partial").writeText("half")
        rig.store.revoke()
        holdsNothing(rig)
    }

    @Test
    fun aSymlinkInPlaceOfAFileIsNeverFollowed() {
        val rig = ready()
        val elsewhere = File(rig.directory.parentFile, "elsewhere-${System.nanoTime()}")
        File(rig.directory, LoginFiles.STATE).renameTo(elsewhere)
        java.nio.file.Files.createSymbolicLink(File(rig.directory, LoginFiles.STATE).toPath(), elsewhere.toPath())
        assertEquals(Read.Malformed, rig.files.readState())
        val restarted = rig.fresh()
        restarted.store.session(connection("s1"))
        assertEquals(0, restarted.store.count)
        assertTrue(elsewhere.exists())
        elsewhere.delete()
    }
}
