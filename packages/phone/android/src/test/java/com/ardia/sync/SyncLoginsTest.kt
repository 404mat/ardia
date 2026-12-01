package com.ardia.sync

import java.util.concurrent.Executor
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SyncLoginsTest {
    private class RecordingSink(val calls: MutableList<String>) : LoginSink {
        override fun session(connection: LoginConnection?): Boolean {
            calls += "session ${connection?.id}"
            return true
        }

        override fun mirror(connection: LoginConnection, owners: List<SyncedLoginOwner>?, truncated: Boolean, profiles: List<SyncedProfile>, current: Boolean, wrapper: PasswordKeyWrapper) {
            calls += "mirror"
        }

        override fun revoke(): Boolean {
            calls += "revoke"
            return true
        }
    }

    private class HeldExecutor : Executor {
        val waiting = ArrayList<Runnable>()

        override fun execute(command: Runnable) {
            synchronized(waiting) { waiting += command }
        }

        fun runAll() {
            while (true) {
                val next = synchronized(waiting) { waiting.removeFirstOrNull() } ?: return
                next.run()
            }
        }
    }

    private fun rig(): Triple<FakeDevice, HeldExecutor, SyncController> {
        val device = FakeDevice()
        val held = HeldExecutor()
        val controller = SyncController(makeDevice = { device }, timers = ManualTimers(), executor = held, logins = RecordingSink(device.calls))
        held.runAll()
        device.calls.clear()
        return Triple(device, held, controller)
    }

    @Test
    fun stopSyncingEndsTheLoginSessionBeforeWaitingForTheSyncThread() = runBlocking {
        val (device, held, controller) = rig()
        val stopping = launch { controller.stopSyncing() }
        yield()
        assertEquals(listOf("requestStop", "session null"), device.calls.toList())
        assertFalse(stopping.isCompleted)
        held.runAll()
        stopping.join()
        assertTrue(device.calls.indexOf("session null") < device.calls.indexOf("stop"))
    }

    @Test
    fun connectingEndsTheOldSessionFirstAndNamesTheNewOneOnlyAfterTheEngineConnected() = runBlocking {
        val (device, held, controller) = rig()
        val connecting = launch { controller.connect("words", SyncFolderPick.Tree("content://tree")) }
        yield()
        assertEquals(listOf("session null"), device.calls.toList())
        held.runAll()
        connecting.join()
        val connected = device.calls.indexOfFirst { it.startsWith("connect") }
        assertTrue(device.calls.toString(), connected > 0)
        assertTrue(device.calls.toString(), device.calls.indexOf("session connection-1") > connected)
    }

    @Test
    fun changingTheFolderEndsTheLoginSessionFirstAndNamesANewOneAfter() = runBlocking {
        val (device, held, controller) = rig()
        val changing = launch { controller.changeFolder(SyncFolderPick.Tree("content://other")) }
        yield()
        assertEquals(listOf("session null"), device.calls.toList())
        held.runAll()
        changing.join()
        val changed = device.calls.indexOf("changeFolder")
        assertTrue(device.calls.toString(), changed > 0)
        assertTrue(device.calls.toString(), device.calls.indexOf("session connection-1") > changed)
    }

    @Test
    fun acknowledgingAResetEndsTheLoginSessionBeforeTheSyncThreadRuns() = runBlocking {
        val (device, held, controller) = rig()
        val acknowledging = launch { controller.acknowledgeReset() }
        yield()
        assertEquals(listOf("session null"), device.calls.toList())
        held.runAll()
        acknowledging.join()
        assertTrue(device.calls.indexOf("session null") < device.calls.indexOf("acknowledgeReset"))
    }

    @Test
    fun aSnapshotFromAnOlderCacheHasUnknownLogins() {
        val old = syncJson.decodeFromString(SyncSnapshot.serializer(), """{"profiles":[{"syncId":"p1","name":"Personal","isDefault":true}]}""")
        assertNull(old.logins)
        assertNull(old.profiles.single().loginsOwner)
        val roundTwo = syncJson.decodeFromString(SyncSnapshot.serializer(), """{"logins":[{"owner":"p1","complete":true,"present":[{"origin":"https://shop.example","username":"ada"}],"logins":[]}]}""")
        assertEquals(SyncedLoginOwner("p1", emptyList()), roundTwo.logins!!.single())
        val current = syncJson.decodeFromString(SyncSnapshot.serializer(), """{"profiles":[{"syncId":"p1","name":"Personal","isDefault":true,"loginsOwner":"p1"}],"logins":[{"owner":"p1","logins":[{"origin":"https://shop.example","username":"ada","sealed":"c2VhbGVk"}]}],"loginsTruncated":true}""")
        assertEquals(SyncedLoginOwner("p1", listOf(SyncedLogin("https://shop.example", "ada", "c2VhbGVk"))), current.logins!!.single())
        assertTrue(current.loginsTruncated)
    }

    @Test
    fun aCycleThatBringsNoNewViewStillMakesTheHeldViewCurrentButOnlyForItsOwnConnection() {
        val held = SyncSnapshot(profiles = listOf(SyncedProfile(syncId = "p1", name = "Personal", isDefault = true)))
        assertTrue(SyncService.viewIsCurrentAfter(cycleView = null, held = held, before = false, sameConnection = true))
        assertTrue(SyncService.viewIsCurrentAfter(cycleView = held, held = held, before = false, sameConnection = true))
        assertFalse(SyncService.viewIsCurrentAfter(cycleView = null, held = SyncSnapshot.empty, before = false, sameConnection = true))
        assertFalse(SyncService.viewIsCurrentAfter(cycleView = held, held = held, before = false, sameConnection = false))
        assertFalse(SyncService.viewIsCurrentAfter(cycleView = null, held = held, before = false, sameConnection = false))
    }
}
