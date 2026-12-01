package com.ardia.browser

class PageMediaSettler(
    private val keeper: PageMediaKeeper,
    private val roster: LivePageRoster<*>,
    private val clock: () -> Long,
    private val scheduleAt: (Long?) -> Unit,
    private val parkAll: (now: Long) -> Unit,
    private val refresh: (id: String) -> Unit,
    private val catchUp: (ids: Set<String>) -> Unit,
) {
    private var checkedUpTo = Long.MIN_VALUE

    fun settle() {
        val now = clock()
        val crossed = keeper.deadlinesCrossed(checkedUpTo, now)
        checkedUpTo = now
        if (crossed.isNotEmpty()) catchUp(crossed)
        roster.retrim()
        parkAll(now)
        for (id in keeper.refreshDue(now)) {
            keeper.refreshed(id, now)
            refresh(id)
        }
        scheduleAt(keeper.nextCheckAt(now))
    }
}
