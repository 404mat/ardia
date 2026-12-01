package com.ardia.logins

import com.ardia.sync.SyncedLogin
import com.ardia.sync.SyncedLoginOwner
import com.ardia.sync.SyncedProfile

typealias LoginSealer = (generation: Long, id: String, owner: String, origin: String, username: String, profile: String?, version: String, password: CharArray) -> SealedEntry?

object LoginPlan {
    class Result(
        val next: Map<String, SealedEntry>,
        val opened: Set<String>,
        val failed: List<Pair<String, String>>,
        val added: Int,
        val removed: Int,
        val refused: Int,
    )

    private const val ENTRY_OVERHEAD = 160L

    fun size(entry: SealedEntry): Long =
        ENTRY_OVERHEAD + entry.id.length + entry.owner.length + entry.origin.length + entry.username.length * 6 + (entry.profile?.length ?: 0) * 6 + entry.version.length + entry.wrapped.length + entry.box.length

    fun ownerName(owner: String, profiles: List<SyncedProfile>): String? =
        (profiles.firstOrNull { it.syncId == owner } ?: profiles.firstOrNull { (it.loginsOwner ?: it.syncId) == owner })?.name?.takeIf(LoginOrigin::isProfileName)

    fun make(
        stored: Map<String, SealedEntry>,
        owners: List<SyncedLoginOwner>,
        profiles: List<SyncedProfile>,
        generation: Long,
        open: (SyncedLogin) -> CharArray?,
        seal: LoginSealer,
        failures: Map<String, Pair<String, Long>>,
        now: Long,
        mostRecords: Int = LoginVault.MOST_RECORDS,
        mostBytes: Long = LoginVault.MOST_STORE_BYTES - 64 * 1024,
    ): Result {
        val next = LinkedHashMap(stored)
        val seenOwners = HashSet<String>()
        var removed = 0
        var refused = 0
        var added = 0
        val opened = HashSet<String>()
        val failed = ArrayList<Pair<String, String>>()
        val additions = ArrayList<Pair<String, SealedEntry>>()
        for (group in owners) {
            if (!LoginVault.OWNER.matches(group.owner) || !seenOwners.add(group.owner)) continue
            val owner = group.owner
            if (group.complete) {
                val present = group.present.mapTo(HashSet()) { it.origin to it.username }
                group.logins.forEach { present += it.origin to it.username }
                val gone = next.values.filter { it.owner == owner && (it.origin to it.username) !in present }.map { it.id }
                gone.forEach { next.remove(it) }
                removed += gone.size
            }
            val name = ownerName(owner, profiles)
            val seenKeys = HashSet<Pair<String, String>>()
            for (login in group.logins) {
                if (LoginOrigin.parse(login.origin) == null || !LoginOrigin.isUsername(login.username) || !seenKeys.add(login.origin to login.username)) {
                    refused++
                    continue
                }
                val id = LoginVault.recordId(owner, login.origin, login.username)
                val old = next[id]
                if (login.sealed.isEmpty() || login.sealed.length > LoginVault.MOST_SEALED) {
                    refused++
                    continue
                }
                val version = LoginVault.digest(login.sealed)
                if (old != null && old.version == version) {
                    if (old.profile != name) next[id] = old.copy(profile = name)
                    continue
                }
                val waiting = failures[id]
                if (waiting != null && waiting.first == version && now < waiting.second) continue
                val password = runCatching { open(login) }.getOrNull()
                if (password == null) {
                    failed += id to version
                    continue
                }
                val sealed = try {
                    seal(generation, id, owner, login.origin, login.username, name, version, password)
                } finally {
                    password.fill('\u0000')
                }
                opened += id
                if (sealed == null) {
                    refused++
                    continue
                }
                if (old != null) next[id] = sealed else additions += id to sealed
            }
        }
        var bytes = next.values.sumOf(::size)
        if (bytes > mostBytes) {
            val replaced = next.filter { (id, entry) -> stored[id] !== entry }.keys
            for (id in replaced) {
                val previous = stored[id] ?: continue
                bytes += size(previous) - size(next.getValue(id))
                next[id] = previous
                refused++
            }
        }
        for ((id, entry) in additions) {
            val size = size(entry)
            if (next.size >= mostRecords || bytes + size > mostBytes) {
                refused++
                continue
            }
            next[id] = entry
            bytes += size
            added++
        }
        return Result(next, opened, failed, added, removed, refused)
    }
}
