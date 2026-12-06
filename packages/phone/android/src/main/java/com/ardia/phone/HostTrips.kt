package com.ardia.phone

object HostTrips {
    @Volatile
    var awaitingResult = false
        private set

    fun <T> forResult(start: () -> T): T {
        awaitingResult = true
        return try {
            start()
        } catch (failure: Throwable) {
            awaitingResult = false
            throw failure
        }
    }

    fun returned() {
        awaitingResult = false
    }
}
