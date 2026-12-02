package com.ardia.browser

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.IBinder
import android.util.Log
import androidx.core.app.ServiceCompat

internal class PageSoundService : Service() {
    private var session: MediaSession? = null
    private var promoted = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        running = this
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_PAUSE) {
            if (requested) onPause?.invoke()
            if (!promoted && !requested) stopSelf(startId)
            return START_NOT_STICKY
        }
        starting = false
        if (!promoted) {
            val shown = runCatching {
                ServiceCompat.startForeground(this, NOTIFICATION_ID, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
            }
            promoted = shown.isSuccess
            shown.exceptionOrNull()?.let {
                Log.w(LOG_TAG, "media playback service could not start", it)
                onRefused?.invoke()
                stopSelf(startId)
                return START_NOT_STICKY
            }
        }
        if (!requested) finish()
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        session?.release()
        session = null
        promoted = false
        if (running === this) running = null
        super.onDestroy()
    }

    private fun refresh() {
        if (!promoted) return
        runCatching { getSystemService(NotificationManager::class.java)?.notify(NOTIFICATION_ID, notification()) }
    }

    private fun finish() {
        if (running === this) running = null
        promoted = false
        runCatching { ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE) }
        stopSelf()
    }

    private fun openSession(): MediaSession = session ?: MediaSession(this, SESSION_TAG).also { made ->
        made.setCallback(object : MediaSession.Callback() {
            override fun onPause() {
                if (requested) onPause?.invoke()
            }

            override fun onStop() {
                if (requested) onPause?.invoke()
            }
        })
        made.isActive = true
        session = made
    }

    private fun notification(): Notification = runCatching { mediaNotification() }.getOrElse {
        Log.w(LOG_TAG, "media notification fell back to a plain one", it)
        ensureChannel(this)
        Notification.Builder(this, CHANNEL).setSmallIcon(android.R.drawable.ic_media_play).setContentTitle(APP_TITLE).setOngoing(true).build()
    }

    private fun mediaNotification(): Notification {
        ensureChannel(this)
        val made = openSession()
        val title = source ?: APP_TITLE
        val playingNow = sounding
        made.setMetadata(MediaMetadata.Builder().putString(MediaMetadata.METADATA_KEY_TITLE, title).build())
        made.setPlaybackState(
            PlaybackState.Builder()
                .setState(if (playingNow) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED, PlaybackState.PLAYBACK_POSITION_UNKNOWN, if (playingNow) 1f else 0f)
                .setActions(if (playingNow) PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_STOP else 0L)
                .build(),
        )
        val builder = Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle(title)
            .setContentText(if (playingNow) PLAYING_TEXT else PAUSED_TEXT)
            .setOngoing(true)
            .setShowWhen(false)
            .setCategory(Notification.CATEGORY_TRANSPORT)
            .setVisibility(if (source == null) Notification.VISIBILITY_PRIVATE else Notification.VISIBILITY_PUBLIC)
            .setStyle(Notification.MediaStyle().setMediaSession(made.sessionToken))
        if (playingNow) {
            val tap = PendingIntent.getService(this, 0, Intent(this, PageSoundService::class.java).setAction(ACTION_PAUSE), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            builder.addAction(Notification.Action.Builder(Icon.createWithResource(this, android.R.drawable.ic_media_pause), PAUSE_LABEL, tap).build())
            builder.setStyle(Notification.MediaStyle().setMediaSession(made.sessionToken).setShowActionsInCompactView(0))
        }
        packageManager.getLaunchIntentForPackage(packageName)?.let { launch ->
            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED)
            builder.setContentIntent(PendingIntent.getActivity(this, 0, launch, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
        }
        return builder.build()
    }

    companion object {
        private const val LOG_TAG = "ArdiaPageSound"
        private const val CHANNEL = "page-sound"
        private const val CHANNEL_NAME = "Sound playing from pages"
        private const val NOTIFICATION_ID = 7314
        private const val SESSION_TAG = "ArdiaPageSound"
        private const val ACTION_PAUSE = "com.ardia.browser.sound.PAUSE"
        private const val APP_TITLE = "Ardia"
        private const val PLAYING_TEXT = "Playing in Ardia"
        private const val PAUSED_TEXT = "Paused in Ardia"
        private const val PAUSE_LABEL = "Pause"

        private var running: PageSoundService? = null
        private var starting = false
        private var requested = false
        private var sounding = false
        private var source: String? = null
        private var onPause: (() -> Unit)? = null
        private var onRefused: (() -> Unit)? = null

        val isKeepingAppAlive: Boolean get() = running?.promoted == true && sounding

        fun playing(context: Context, from: String?, pause: () -> Unit, refused: () -> Unit) {
            val shownAlready = requested && sounding && source == from
            onPause = pause
            onRefused = refused
            source = from
            requested = true
            sounding = true
            running?.takeIf { it.promoted }?.let {
                if (!shownAlready) it.refresh()
                return
            }
            if (starting) return
            starting = true
            val started = runCatching { context.startForegroundService(Intent(context, PageSoundService::class.java)) }
            if (started.getOrNull() == null) {
                starting = false
                started.exceptionOrNull()?.let { Log.w(LOG_TAG, "media playback service refused", it) }
                refused()
            }
        }

        fun paused() {
            if (!requested) return
            sounding = false
            running?.refresh()
        }

        fun stop() {
            requested = false
            sounding = false
            source = null
            onPause = null
            onRefused = null
            running?.takeIf { it.promoted }?.finish()
        }

        private fun ensureChannel(context: Context) {
            val manager = context.getSystemService(NotificationManager::class.java) ?: return
            if (manager.getNotificationChannel(CHANNEL) != null) return
            runCatching {
                val channel = NotificationChannel(CHANNEL, CHANNEL_NAME, NotificationManager.IMPORTANCE_LOW)
                channel.setShowBadge(false)
                channel.setSound(null, null)
                channel.enableVibration(false)
                manager.createNotificationChannel(channel)
            }
        }
    }
}
