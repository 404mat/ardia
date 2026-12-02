package com.ardia.browser

import androidx.media3.common.Player

object PageMediaPlayerCommands {
    fun of(view: PageMediaSessionView?): Set<Int> {
        if (view == null) return setOf(Player.COMMAND_RELEASE)
        val commands = linkedSetOf(
            Player.COMMAND_PLAY_PAUSE,
            Player.COMMAND_GET_CURRENT_MEDIA_ITEM,
            Player.COMMAND_GET_METADATA,
            Player.COMMAND_SEEK_BACK,
            Player.COMMAND_SEEK_FORWARD,
            Player.COMMAND_STOP,
            Player.COMMAND_RELEASE,
        )
        if (view.canNext) commands += Player.COMMAND_SEEK_TO_NEXT
        if (view.canPrevious) commands += Player.COMMAND_SEEK_TO_PREVIOUS
        return commands
    }
}
