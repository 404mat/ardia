package com.ardia.android.system

import android.content.Context
import android.graphics.Bitmap
import com.ardia.android.sync.SyncState
import com.ardia.browser.BrowserUrl
import com.ardia.design.FaviconAnswer
import com.ardia.design.FaviconPixels
import com.ardia.design.HttpFaviconFetcher
import com.ardia.design.ProfileLook
import com.ardia.mobile.DeviceKind
import com.ardia.mobile.SyncView
import com.ardia.mobile.ViewDevice
import com.ardia.mobile.ViewProfile
import com.ardia.mobile.sharedAppIcon
import java.io.ByteArrayOutputStream
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

object SystemSnapshots {
    private const val SHARE_SPACE_LIMIT = 64

    fun kindOf(kind: DeviceKind): String = if (kind == DeviceKind.MAC) SystemDevice.MAC else SystemDevice.PHONE

    fun receivers(view: SyncView, profileSyncId: String?): List<ViewDevice> {
        val profile = view.profiles.firstOrNull { it.syncId == profileSyncId } ?: return emptyList()
        return profile.sendTargets.mapNotNull { id -> view.devices.firstOrNull { it.id == id && it.canReceiveTabs && !it.isCurrent } }
    }

    fun selectedProfile(view: SyncView, currentSpaceId: String?): ViewProfile? =
        view.profiles.firstOrNull { it.syncId == currentSpaceId } ?: view.profiles.firstOrNull { it.isDefault } ?: view.profiles.firstOrNull()

    fun of(sync: SyncState, currentSpaceId: String?, colorChoice: String?): SystemSnapshot {
        val view = sync.view
        val profile = view?.let { selectedProfile(it, currentSpaceId) }
        if (!sync.isEnabled || view == null || profile == null) return SystemSnapshot(isSyncEnabled = sync.isEnabled, color = colorChoice)
        val current = view.devices.filter { it.isCurrent }.map { it.id }.toSet()
        val lastSeen = view.devices.groupBy { it.id }.mapValues { (_, group) -> group.maxOf { it.lastSeen ?: Long.MIN_VALUE } }
        val macs = profile.deviceTabs
            .filter { it.kind == DeviceKind.MAC && it.deviceId !in current }
            .sortedByDescending { lastSeen[it.deviceId] ?: Long.MIN_VALUE }
            .map { group ->
                SystemDeviceTabs(
                    device = SystemDevice(group.deviceId, group.deviceName, SystemDevice.MAC),
                    tabs = group.tabs
                        .filter { BrowserUrl.isWeb(it.url) }
                        .take(SystemSnapshot.TAB_LIMIT_PER_DEVICE)
                        .map { tab -> SystemTab(tab.title, tab.url, (sharedAppIcon(tab.url) ?: BrowserUrl.host(tab.url))?.let(SystemStore::faviconName)) },
                )
            }
        fun devices(syncId: String) = receivers(view, syncId).map { SystemDevice(it.id, it.name, kindOf(it.kind)) }
        val shareSpaces = (listOf(profile) + view.profiles.filter { it.syncId != profile.syncId })
            .asSequence()
            .map { space -> SystemShareSpace(space.syncId, space.name, devices(space.syncId)) }
            .filter { it.id == profile.syncId || it.targets.isNotEmpty() }
            .take(SHARE_SPACE_LIMIT)
            .toList()
        return SystemSnapshot(
            isSyncEnabled = true,
            macTabs = macs,
            sendTargets = devices(profile.syncId),
            gradient = if (colorChoice == null) profile.theme?.colors.orEmpty() else emptyList(),
            darkGradient = if (colorChoice == null) profile.theme?.darkColors else null,
            color = colorChoice ?: profile.color,
            selectedSpaceId = profile.syncId,
            shareSpaces = shareSpaces,
            phoneSpaces = view.profiles.asSequence().map { SystemPhoneSpace(it.syncId, it.name) }.take(SHARE_SPACE_LIMIT).toList(),
        )
    }
}

class SystemSnapshotExporter(
    private val store: SystemStore,
    private val refreshMacTabs: suspend () -> Unit,
    private val refreshSearch: suspend () -> Unit,
    private val fetchIcon: suspend (String) -> FaviconAnswer = { FaviconFetcher.png(it, FAVICON_SIDE) },
) {
    constructor(context: Context, store: SystemStore) : this(store, { ArdiaWidgets.refreshMacTabs(context) }, { ArdiaWidgets.refreshSearch(context) })

    private var last: SystemSnapshot? = null
    private var publishedLook: ProfileLook? = null
    private var widgetIsBehind = true
    private val sourcesWithoutIcon = HashSet<String>()
    private val attempts = HashMap<String, Int>()

    suspend fun export(snapshot: SystemSnapshot) {
        val previous = last ?: withContext(Dispatchers.IO) { store.loadSnapshot() }
        if (last == null) {
            last = previous
            publishedLook = previous.look
        }
        if (!publish(snapshot, previous)) return
        if (snapshot.look != publishedLook) {
            refreshSearch()
            publishedLook = snapshot.look
        }
        fetchFavicons(snapshot)
        publish(snapshot, checkNotNull(last))
    }

    private suspend fun publish(snapshot: SystemSnapshot, previous: SystemSnapshot): Boolean {
        val saved = withContext(Dispatchers.IO) { save(snapshot.keepingIcons(previous, store::hasFavicon), previous) }
        if (saved && widgetIsBehind) {
            refreshMacTabs()
            widgetIsBehind = false
        }
        return saved
    }

    private fun save(shown: SystemSnapshot, previous: SystemSnapshot): Boolean {
        if (shown == previous) return true
        if (!store.save(shown)) return false
        last = shown
        widgetIsBehind = true
        return true
    }

    private suspend fun fetchFavicons(snapshot: SystemSnapshot) = withContext(Dispatchers.IO) {
        val sources = LinkedHashMap<String, String>()
        for (tab in snapshot.macTabs.flatMap { it.tabs }) {
            val source = sharedAppIcon(tab.url) ?: tab.host ?: continue
            val name = tab.favicon ?: continue
            if (store.hasFavicon(name) || source in sourcesWithoutIcon || source in sources) continue
            sources[source] = name
        }
        for ((source, name) in sources.entries.sortedBy { attempts[it.key] ?: 0 }.take(FAVICON_BUDGET)) {
            attempts.merge(source, 1, Int::plus)
            when (val answer = fetchIcon(source)) {
                is FaviconAnswer.Found -> if (store.saveFavicon(answer.bytes, name)) widgetIsBehind = true
                FaviconAnswer.Gone -> sourcesWithoutIcon.add(source)
                FaviconAnswer.Unreachable -> Unit
            }
        }
    }

    companion object {
        const val FAVICON_SIDE = 64
        const val FAVICON_BUDGET = 24
    }
}

object FaviconFetcher {
    private val fetcher = HttpFaviconFetcher()

    suspend fun png(source: String, side: Int): FaviconAnswer = firstIcon(source, fetcher::answer) { bytes ->
        FaviconPixels.decode(bytes, side)?.let { render(it, side) }
    }

    internal suspend fun firstIcon(source: String, answer: suspend (String) -> FaviconAnswer, picture: (ByteArray) -> ByteArray?): FaviconAnswer {
        val addresses = if ("://" in source) listOf(source) else listOf("https://$source/apple-touch-icon.png", "https://$source/favicon.ico")
        var failure: FaviconAnswer = FaviconAnswer.Gone
        for (address in addresses) {
            when (val found = answer(address)) {
                is FaviconAnswer.Found -> picture(found.bytes)?.let { return FaviconAnswer.Found(it) }
                FaviconAnswer.Gone -> Unit
                FaviconAnswer.Unreachable -> failure = FaviconAnswer.Unreachable
            }
        }
        return failure
    }

    private fun render(bitmap: Bitmap, side: Int): ByteArray {
        val scaled = Bitmap.createScaledBitmap(bitmap, side, side, true)
        return ByteArrayOutputStream().use { out ->
            scaled.compress(Bitmap.CompressFormat.PNG, 100, out)
            out.toByteArray()
        }
    }
}
