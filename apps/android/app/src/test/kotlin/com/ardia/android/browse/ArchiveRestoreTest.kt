package com.ardia.android.browse

import com.ardia.android.core.CoreStore
import com.ardia.android.core.ExpoDatabase
import com.ardia.android.core.ExpoUpgradeReport
import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.OpenRequest
import com.ardia.mobile.TabAction
import com.ardia.mobile.TabOrigin
import java.io.File
import java.util.concurrent.Executors
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

@OptIn(ExperimentalCoroutinesApi::class)
class ArchiveRestoreTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val main = Executors.newSingleThreadExecutor().asCoroutineDispatcher()
    private val scope = CoroutineScope(SupervisorJob())
    private val archiveOpen = MutableStateFlow(false)
    private val shown = mutableListOf<String>()
    private lateinit var core: Core
    private lateinit var store: CoreStore
    private lateinit var restores: ArchiveRestore
    private var fetch: suspend (String) -> Boolean = { store.fetchArchived(it) }
    private lateinit var archived: String
    private lateinit var other: String
    private lateinit var current: String

    @Before
    fun archiveATab() = runBlocking {
        Dispatchers.setMain(main)
        core = Core.open(
            CoreConfig(
                dataDir = File(folder.root, "core").absolutePath,
                appGroupDir = File(folder.root, "group").apply { mkdirs() }.absolutePath,
                legacyExpoDb = null,
                workerThreads = 2u,
                checkIntegrity = true,
            ),
        )
        store = CoreStore(core, scope, ExpoUpgradeReport(ExpoDatabase.NoExpoData, 0, 0))
        archived = open("https://archived.example/")
        other = open("https://other.example/")
        current = open("https://current.example/")
        store.apply(TabAction.Archive(listOf(archived, other), false))
        restores = ArchiveRestore(store, archiveOpen, { shown += it }) { fetch(it) }
        restores.openArchive()
    }

    @After
    fun close() = runBlocking {
        core.shutdown()
        scope.cancel()
        Dispatchers.resetMain()
        main.close()
    }

    private fun open(url: String): String {
        val request = OpenRequest(url = url, title = null, origin = TabOrigin.TYPED, isPrivate = false, after = null, selecting = true, spaceId = null, received = null, pinnedKey = null)
        return checkNotNull(store.apply(TabAction.Open(request))?.opened).id
    }

    private fun restore(slowly: suspend (String) -> Boolean = store::fetchArchived) = runBlocking {
        fetch = slowly
        restores.restore(archived)
    }

    private fun tapBoth(first: String, second: String, arrivals: List<Int>, between: () -> Unit = {}) = runBlocking {
        val gates = List(2) { CompletableDeferred<Unit>() }
        val waiting = ArrayDeque(gates)
        fetch = { id ->
            waiting.removeFirst().await()
            store.fetchArchived(id)
        }
        val taps = listOf(first, second).map { launch(start = CoroutineStart.UNDISPATCHED) { restores.restore(it) } }
        gates[arrivals.first()].complete(Unit)
        taps[arrivals.first()].join()
        between()
        gates[arrivals.last()].complete(Unit)
        taps[arrivals.last()].join()
    }

    private val openIds get() = store.snapshot.value.open.map { it.id }.toSet()

    @Test
    fun aFailedFetchLeavesTheArchiveOpenAndTheTabsAlone() {
        val idTheCoreRefuses = ""
        restore { store.fetchArchived(idTheCoreRefuses) }
        assertTrue("the archive closed after a failed fetch", archiveOpen.value)
        assertEquals(emptyList<String>(), shown)
        assertEquals(setOf(current), openIds)
        assertEquals(current, store.snapshot.value.selectedId)
    }

    @Test
    fun aTabThatIsNoLongerArchivedClosesTheArchiveAndShowsNothing() {
        store.apply(TabAction.DeleteArchived(listOf(archived)))
        restore()
        assertFalse(archiveOpen.value)
        assertEquals("a tab that isn't open was shown", emptyList<String>(), shown)
        assertEquals(setOf(current), openIds)
        assertEquals(current, store.snapshot.value.selectedId)
    }

    @Test
    fun aRestoredTabIsShownAndTheArchiveCloses() {
        restore()
        assertFalse(archiveOpen.value)
        assertEquals(listOf(archived), shown)
        assertEquals(archived, store.snapshot.value.selectedId)
    }

    @Test
    fun aTabRestoredAfterThePersonMovedOnIsNotShown() {
        restore { id -> store.fetchArchived(id).also { archiveOpen.value = false } }
        assertEquals(emptyList<String>(), shown)
        assertEquals(setOf(archived, current), openIds)
        assertEquals(current, store.snapshot.value.selectedId)
    }

    @Test
    fun aTabRestoredAfterTheArchiveWasClosedAndOpenedAgainLeavesItOpen() {
        restore { id ->
            store.fetchArchived(id).also {
                archiveOpen.value = false
                restores.openArchive()
            }
        }
        assertTrue("the archive the person opened again was closed", archiveOpen.value)
        assertEquals(emptyList<String>(), shown)
        assertEquals(setOf(archived, current), openIds)
        assertEquals(current, store.snapshot.value.selectedId)
    }

    @Test
    fun ofTwoTappedTabsTheLastIsShownWhenTheFirstArrivesFirst() {
        tapBoth(archived, other, arrivals = listOf(0, 1)) {
            assertTrue("the archive closed before the last tapped tab arrived", archiveOpen.value)
            assertEquals(emptyList<String>(), shown)
            assertEquals(current, store.snapshot.value.selectedId)
        }
        assertLandedOn(other)
    }

    @Test
    fun ofTwoTappedTabsTheLastIsShownWhenItArrivesFirst() {
        tapBoth(archived, other, arrivals = listOf(1, 0)) { assertEquals(listOf(other), shown) }
        assertLandedOn(other)
    }

    private fun assertLandedOn(id: String) {
        assertEquals(listOf(id), shown)
        assertFalse(archiveOpen.value)
        assertEquals(setOf(archived, other, current), openIds)
        assertEquals(id, store.snapshot.value.selectedId)
    }

    @Test
    fun theSameTabTappedTwiceIsShown() {
        tapBoth(archived, archived, arrivals = listOf(0, 1))
        assertEquals(listOf(archived), shown)
        assertFalse(archiveOpen.value)
        assertEquals(setOf(archived, current), openIds)
    }
}
