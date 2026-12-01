package com.ardia.phone

import android.content.ComponentName
import android.content.Intent
import android.content.pm.ShortcutManager
import android.net.Uri
import com.ardia.appmodel.SystemLink
import java.sql.DriverManager
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class TabSearchIndexTest {
    private val now = 1_800_000_000_000L
    private val app = RuntimeEnvironment.getApplication()
    private val manager = app.getSystemService(ShortcutManager::class.java)
    private val target = ComponentName(app, "com.ardia.browser.android.system.ShortcutActivity")

    private fun index(file: java.io.File) = TabSearchIndex(JdbcRows(file), manager) { tab, rank ->
        TabSearchIndex.shortcutFor(app, target, android.R.drawable.ic_menu_search, android.R.drawable.ic_menu_save, tab, rank)
    }

    private fun indexed() = manager.dynamicShortcuts.sortedBy { it.rank }.map { it.id to it.shortLabel.toString() }

    @After
    fun forget() = PhoneSystemLinks.forgetForTests()

    @Test
    fun openTabsComeFirstThenArchivedOnesAndOnlyWebPagesAreIndexed() {
        val file = PhoneTestDatabase.database { db ->
            db.tab("older", "https://older.example/", now - 2_000)
            db.tab("newer", "https://newer.example/", now - 1_000)
            db.tab("start", "ardia://start", now)
            db.tab("archived", "https://archived.example/", now - 5_000, archived = now - 500)
        }
        assertTrue(index(file).publish())
        assertEquals(listOf("newer" to "Title newer", "older" to "Title older", "archived" to "Title archived"), indexed())
        val opened = manager.dynamicShortcuts.first { it.id == "archived" }.intent!!
        assertEquals("ardia://tab/archived", opened.dataString)
        assertEquals(target, opened.component)
        assertEquals(mapOf("kind" to "tab", "id" to "archived", "source" to "systemSearch"), PhoneSystemLinks.link(opened))
    }

    @Test
    fun aClosedTabLeavesTheIndexAndAnUnchangedListIsNotWrittenAgain() {
        val file = PhoneTestDatabase.database { db ->
            db.tab("kept", "https://kept.example/", now)
            db.tab("closed", "https://closed.example/", now - 1_000)
        }
        assertTrue(index(file).publish())
        assertEquals(listOf("kept", "closed"), indexed().map { it.first })
        assertFalse(index(file).publish())
        DriverManager.getConnection("jdbc:sqlite:${file.path}").use { it.createStatement().execute("DELETE FROM tabs WHERE id = 'closed'") }
        assertTrue(index(file).publish())
        assertEquals(listOf("kept"), indexed().map { it.first })
    }

    @Test
    fun clearedTabsEmptyTheIndex() {
        val file = PhoneTestDatabase.database { db -> db.tab("a", "https://a.example/", now) }
        index(file).publish()
        DriverManager.getConnection("jdbc:sqlite:${file.path}").use { it.createStatement().execute("DELETE FROM tabs") }
        assertTrue(index(file).publish())
        assertEquals(emptyList<Pair<String, String>>(), indexed())
        file.delete()
        assertFalse(index(file).publish())
    }

    @Test
    fun theIndexKeepsToTheLaunchersShortcutBudget() {
        val budget = manager.maxShortcutCountPerActivity - manager.manifestShortcuts.size
        val file = PhoneTestDatabase.database { db -> repeat(budget + 4) { db.tab("t$it", "https://t$it.example/", now - it) } }
        index(file).publish()
        assertEquals(budget, manager.dynamicShortcuts.size)
        assertEquals("t0", indexed().first().first)
    }

    @Test
    fun aSearchResultCarriesOnlyATabIdAndHostileIdsOpenNothing() {
        val hostile = listOf("", "../t1", "t1/../x", "a b", "a\nb", "a\rb", "a\u0000b", "﻿t1", "t1?url=https://evil.example", "javascript:alert(1)", "x".repeat(65), "%2e%2e", "t1#x", "\uD800")
        for (id in hostile) {
            val intent = Intent(Intent.ACTION_VIEW, Uri.parse("ardia://tab/" + Uri.encode(id))).putExtra(PhoneSystemLinks.SOURCE_EXTRA, TabSearchIndex.SOURCE)
            val payload = PhoneSystemLinks.link(intent)
            assertTrue("$id gave $payload", payload == null || (payload["kind"] == "tab" && SystemLink.isTabId(payload["id"] as String)))
            assertFalse(SystemLink.isTabId(id))
        }
        assertNull(SystemLink.parse("ardia://tab/a%20b"))
        val notATab = Intent(Intent.ACTION_VIEW, Uri.parse("ardia://open?url=https%3A%2F%2Fexample.com%2F")).putExtra(PhoneSystemLinks.SOURCE_EXTRA, TabSearchIndex.SOURCE)
        assertEquals("system", PhoneSystemLinks.link(notATab)?.get("source"))
        val uuid = "0f8fad5b-d9cb-469f-a165-70867728950e"
        assertEquals(mapOf("kind" to "tab", "id" to uuid, "source" to "systemSearch"), PhoneSystemLinks.link(Intent(Intent.ACTION_VIEW, Uri.parse("ardia://tab/$uuid")).putExtra(PhoneSystemLinks.SOURCE_EXTRA, TabSearchIndex.SOURCE)))
    }
}
