package com.ardia.talk

class TalkForeground(private val left: () -> Unit, private val came: () -> Unit) {
    private var started = 0

    fun started() {
        started += 1
        if (started == 1) came()
    }

    fun stopped() {
        if (started > 0) started -= 1
        if (started == 0) left()
    }
}
