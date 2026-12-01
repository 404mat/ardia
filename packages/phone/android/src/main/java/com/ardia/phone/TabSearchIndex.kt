package com.ardia.phone

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ShortcutInfo
import android.content.pm.ShortcutManager
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.Build
import android.os.PersistableBundle
import androidx.annotation.RequiresApi
import com.ardia.appmodel.SystemLink
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

data class IndexedTab(val id: String, val title: String, val url: String, val isArchived: Boolean) {
    val label: String
        get() = title.trim().ifEmpty { Uri.parse(url).host?.removePrefix("www.").orEmpty() }.ifEmpty { url }.take(LABEL_LIMIT)

    val fingerprint: String
        get() = listOf(label, url, if (isArchived) "1" else "0").joinToString("\u0001").hashCode().toString(16)

    companion object {
        const val LABEL_LIMIT = 80
    }
}

class TabSearchIndex(
    private val rows: BrowserRows,
    private val shortcuts: ShortcutManager,
    private val shortcut: (IndexedTab, Int) -> ShortcutInfo,
) {
    fun tabs(limit: Int): List<IndexedTab> {
        if (limit <= 0) return emptyList()
        val found = rows.open { query ->
            query.query("PRAGMA busy_timeout = $BUSY_TIMEOUT_MILLIS", emptyList())
            val open = query.query("SELECT id, title, url FROM tabs WHERE archivedAt IS NULL ORDER BY lastActive DESC", emptyList())
            val archived = query.query("SELECT id, title, url FROM tabs WHERE archivedAt IS NOT NULL ORDER BY archivedAt DESC LIMIT $ARCHIVE_SCAN", emptyList())
            open.map { tab(it, false) } + archived.map { tab(it, true) }
        } ?: return emptyList()
        return found.filter { SystemLink.isTabId(it.id) && PhoneBrowsingSource.isSyncable(it.url) }.distinctBy { it.id }.take(limit)
    }

    @RequiresApi(Build.VERSION_CODES.R)
    fun publish(): Boolean {
        val wanted = tabs(shortcuts.maxShortcutCountPerActivity - shortcuts.manifestShortcuts.size)
        val current = shortcuts.dynamicShortcuts.sortedBy { it.rank }
        if (current.map { it.id to it.extras?.getString(FINGERPRINT) } == wanted.map { it.id to it.fingerprint }) return false
        val gone = current.map { it.id } - wanted.map { it.id }.toSet()
        if (!shortcuts.setDynamicShortcuts(wanted.mapIndexed { rank, tab -> shortcut(tab, rank) })) return false
        if (gone.isNotEmpty()) runCatching { shortcuts.removeLongLivedShortcuts(gone) }
        return true
    }

    private fun tab(row: List<Any?>, archived: Boolean) = IndexedTab(row[0] as? String ?: "", row[1] as? String ?: "", row[2] as? String ?: "", archived)

    companion object {
        const val SOURCE = "systemSearch"
        const val FINGERPRINT = "fingerprint"
        private const val ARCHIVE_SCAN = 500
        private const val BUSY_TIMEOUT_MILLIS = 1_000

        private val worker = Executors.newSingleThreadExecutor { runnable -> Thread(runnable, "ardia-tab-search").apply { isDaemon = true; priority = Thread.MIN_PRIORITY } }
        private val queued = AtomicBoolean(false)

        @RequiresApi(Build.VERSION_CODES.R)
        fun shortcutFor(context: Context, target: ComponentName, openIcon: Int, archivedIcon: Int, tab: IndexedTab, rank: Int): ShortcutInfo {
            val intent = Intent(Intent.ACTION_VIEW, Uri.parse(SystemLink.Tab(tab.id).uri)).setComponent(target).putExtra(PhoneSystemLinks.SOURCE_EXTRA, SOURCE)
            return ShortcutInfo.Builder(context, tab.id)
                .setShortLabel(tab.label)
                .setLongLabel(tab.label)
                .setIcon(Icon.createWithResource(context, if (tab.isArchived) archivedIcon else openIcon))
                .setIntent(intent)
                .setExtras(PersistableBundle().apply { putString(FINGERPRINT, tab.fingerprint) })
                .setRank(rank)
                .setLongLived(true)
                .build()
        }

        fun update(context: Context, target: ComponentName, openIcon: Int, archivedIcon: Int) {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return
            val app = context.applicationContext ?: context
            if (!queued.compareAndSet(false, true)) return
            worker.execute {
                queued.set(false)
                runCatching {
                    if (UpgradeGate.pending(app)) return@runCatching
                    val manager = app.getSystemService(ShortcutManager::class.java) ?: return@runCatching
                    val rows = ExpoSqliteBrowserRows(File(File(app.filesDir, "SQLite"), "browser.db"))
                    TabSearchIndex(rows, manager) { tab, rank -> shortcutFor(app, target, openIcon, archivedIcon, tab, rank) }.publish()
                }
            }
        }
    }
}
