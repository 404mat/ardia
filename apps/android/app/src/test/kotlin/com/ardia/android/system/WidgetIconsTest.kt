package com.ardia.android.system

import android.app.Application
import com.ardia.design.FaviconAnswer
import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class WidgetIconsTest {
    @get:Rule
    val folder = TemporaryFolder()

    private lateinit var store: SystemStore
    private var answer: suspend (String) -> FaviconAnswer = { FaviconAnswer.Unreachable }
    private val asked = mutableListOf<String>()
    private var refreshes = 0
    private var whileRefreshing: suspend () -> Unit = {}
    private val tabs = snapshot("one.example")

    @Before
    fun openStore() {
        store = SystemStore(folder.root)
    }

    private fun snapshot(vararg hosts: String, name: (String) -> String = SystemStore::faviconName) = SystemSnapshot(
        isSyncEnabled = true,
        macTabs = listOf(SystemDeviceTabs(SystemDevice("mac", "Mac", SystemDevice.MAC), hosts.map { SystemTab(it, "https://$it/", name(it)) })),
    )

    private fun startArdia() = SystemSnapshotExporter(store, { whileRefreshing(); refreshes += 1 }, {}) { source ->
        asked += source
        answer(source)
    }

    private fun found(text: String): suspend (String) -> FaviconAnswer = { FaviconAnswer.Found(text.toByteArray()) }

    private fun shownIcon(host: String): String? =
        store.loadSnapshot().macTabs.flatMap { it.tabs }.first { it.title == host }.favicon?.let(store::favicon)?.takeIf { it.isFile }?.readText()

    @Test
    fun aSiteThatCouldNotBeReachedIsTriedAgainWithTheSameTabs() = runBlocking {
        val ardia = startArdia()
        ardia.export(tabs)
        assertEquals(null, shownIcon("one.example"))
        answer = found("icon")
        val before = refreshes
        ardia.export(tabs)
        assertEquals("icon", shownIcon("one.example"))
        assertEquals(before + 1, refreshes)
    }

    @Test
    fun aMissingIconIsFetchedAfterARestartWithTheSameTabs() = runBlocking {
        startArdia().export(tabs)
        answer = found("icon")
        startArdia().export(tabs)
        assertEquals("icon", shownIcon("one.example"))
    }

    @Test
    fun aSiteWithoutAnIconIsAskedOnceUntilARestart() = runBlocking {
        answer = { FaviconAnswer.Gone }
        val ardia = startArdia()
        repeat(3) { ardia.export(tabs) }
        assertEquals(listOf("one.example"), asked)
        startArdia().export(tabs)
        assertEquals(listOf("one.example", "one.example"), asked)
    }

    @Test
    fun nothingIsFetchedOrRefreshedWhileEveryIconIsThere() = runBlocking {
        answer = found("icon")
        val ardia = startArdia()
        ardia.export(tabs)
        val before = refreshes
        repeat(3) { ardia.export(tabs) }
        assertEquals(listOf("one.example"), asked)
        assertEquals(before, refreshes)
    }

    @Test
    fun anIconSavedBeforeAnInterruptionIsShownNextTime() = runBlocking {
        val two = snapshot("one.example", "two.example")
        val waiting = CompletableDeferred<Unit>()
        answer = { source ->
            if (source == "one.example") FaviconAnswer.Found("icon".toByteArray()) else {
                waiting.complete(Unit)
                awaitCancellation()
            }
        }
        val ardia = startArdia()
        val export = launch(start = CoroutineStart.UNDISPATCHED) { ardia.export(two) }
        waiting.await()
        export.cancelAndJoin()
        answer = { FaviconAnswer.Gone }
        for (next in listOf(ardia, startArdia())) {
            val before = refreshes
            next.export(two)
            assertEquals(before + 1, refreshes)
        }
        assertEquals("icon", shownIcon("one.example"))
    }

    @Test
    fun anIconStaysUntilTheOneWithItsNewNameIsSaved() = runBlocking {
        answer = found("old")
        startArdia().export(snapshot("one.example") { "old-name.png" })
        answer = { FaviconAnswer.Unreachable }
        val ardia = startArdia()
        repeat(2) {
            ardia.export(tabs)
            assertEquals("old", shownIcon("one.example"))
        }
        answer = found("new")
        ardia.export(tabs)
        assertEquals("new", shownIcon("one.example"))
        assertFalse("the replaced icon stayed on disk", store.hasFavicon("old-name.png"))
    }

    @Test
    fun sitesThatNeverAnswerDoNotKeepTheOthersWaiting() = runBlocking {
        val silent = List(SystemSnapshotExporter.FAVICON_BUDGET) { "silent$it.example" }
        val all = snapshot(*silent.toTypedArray(), "one.example")
        answer = { if (it == "one.example") FaviconAnswer.Found("icon".toByteArray()) else FaviconAnswer.Unreachable }
        val ardia = startArdia()
        repeat(2) { ardia.export(all) }
        assertEquals("icon", shownIcon("one.example"))
    }

    @Test
    fun everySiteThatDidNotAnswerGetsAnotherTurn() = runBlocking {
        val hosts = List(SystemSnapshotExporter.FAVICON_BUDGET + 1) { "silent$it.example" }
        val ardia = startArdia()
        repeat(2) { ardia.export(snapshot(*hosts.toTypedArray())) }
        asked.clear()
        ardia.export(snapshot(*hosts.toTypedArray()))
        assertTrue("the last site was left out of the retries", hosts.last() in asked)
    }

    @Test
    fun aSavedIconIsShownBeforeOtherSitesAreAsked() = runBlocking {
        val two = snapshot("one.example", "two.example")
        store.save(two)
        store.saveFavicon("icon".toByteArray(), SystemStore.faviconName("one.example"))
        var refreshesWhenAsked = 0
        answer = {
            refreshesWhenAsked = refreshes
            FaviconAnswer.Unreachable
        }
        startArdia().export(two)
        assertEquals(listOf("two.example"), asked)
        assertEquals(1, refreshesWhenAsked)
    }

    @Test
    fun aTabListWhoseRefreshWasInterruptedIsShownNextTime() = runBlocking {
        answer = { FaviconAnswer.Gone }
        val ardia = startArdia()
        ardia.export(tabs)
        val next = snapshot("two.example")
        val refreshing = CompletableDeferred<Unit>()
        whileRefreshing = {
            refreshing.complete(Unit)
            awaitCancellation()
        }
        val export = launch(start = CoroutineStart.UNDISPATCHED) { ardia.export(next) }
        refreshing.await()
        export.cancelAndJoin()
        whileRefreshing = {}
        val before = refreshes
        ardia.export(next)
        assertEquals(before + 1, refreshes)
    }

    @Test
    fun anIconIsGoneOnlyWhenNoAddressCouldStillHaveOne() = runBlocking {
        val gone = FaviconAnswer.Gone
        val unreachable = FaviconAnswer.Unreachable
        val picture = FaviconAnswer.Found("png".toByteArray())
        suspend fun answers(first: FaviconAnswer, second: FaviconAnswer, decodes: Boolean = true): FaviconAnswer {
            val rest = ArrayDeque(listOf(first, second))
            return FaviconFetcher.firstIcon("one.example", { rest.removeFirst() }) { bytes -> bytes.takeIf { decodes } }
        }
        assertEquals(gone, answers(gone, gone))
        assertEquals(gone, answers(picture, gone, decodes = false))
        assertEquals(unreachable, answers(unreachable, gone))
        assertEquals(unreachable, answers(gone, unreachable))
        for (first in listOf(gone, unreachable)) assertArrayEquals(picture.bytes, (answers(first, picture) as FaviconAnswer.Found).bytes)
    }

    @Test
    fun comingBackToArdiaLooksForMissingIcons() {
        val watch = File("src/main/kotlin/com/ardia/android/system/SystemEntryPoints.kt").readText()
        assertTrue("override fun onStart(owner: LifecycleOwner) = returns.update { it + 1 }" in watch)
        assertTrue(watch.indexOf(".distinctUntilChanged()\n                .combine(returns)") > 0)
    }
}
