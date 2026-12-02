package com.ardia.browser

import android.app.PendingIntent
import android.content.Intent
import android.os.Process
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService

class PageMediaSessionService : MediaSessionService() {
    private var session: MediaSession? = null

    override fun onCreate() {
        super.onCreate()
        val builder = MediaSession.Builder(this, PageMediaPlayer(mainLooper)).setId(SESSION_ID).setCallback(ownAndTrustedOnly)
        packageManager.getLaunchIntentForPackage(packageName)?.let { launch ->
            builder.setSessionActivity(PendingIntent.getActivity(this, 0, launch, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
        }
        session = builder.build().also(::addSession)
        setListener(object : Listener {
            override fun onForegroundServiceStartNotAllowedException() {
                PageMediaSessionHub.serviceEvents(PageMediaServiceEvent.Refused)
            }
        })
        PageMediaSessionHub.serviceEvents(PageMediaServiceEvent.Created)
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? =
        session.takeIf { PageMediaControllers.accepts(controllerInfo.uid, Process.myUid(), controllerInfo.isTrusted) }

    private val ownAndTrustedOnly = object : MediaSession.Callback {
        override fun onConnect(session: MediaSession, controller: MediaSession.ControllerInfo): MediaSession.ConnectionResult =
            if (PageMediaControllers.accepts(controller.uid, Process.myUid(), controller.isTrusted)) super.onConnect(session, controller) else MediaSession.ConnectionResult.reject()
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        pauseAllPlayersAndStopSelf()
    }

    override fun onDestroy() {
        clearListener()
        PageMediaSessionHub.serviceEvents(PageMediaServiceEvent.Destroyed)
        session?.let { held ->
            held.player.release()
            held.release()
        }
        session = null
        super.onDestroy()
    }

    companion object {
        const val SESSION_ID = "ardia-page-media"
    }
}
