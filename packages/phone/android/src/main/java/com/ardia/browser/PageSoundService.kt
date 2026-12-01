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
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import androidx.core.app.ServiceCompat

internal class PageSoundService : Service() {
    private var session: MediaSession? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        running = this
        starting = false
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_PAUSE) {
            pauseRequested()
            if (session != null) return START_NOT_STICKY
        }
        val shown = runCatching {
            ServiceCompat.startForeground(this, NOTIFICATION_ID, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
        }
        shown.exceptionOrNull()?.let { Log.w(LOG_TAG, "media playback service could not start", it) }
        if (shown.isFailure || stopDue) finish()
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        session?.release()
        session = null
        if (running === this) running = null
        super.onDestroy()
    }

    private fun refresh() {
        if (session == null) return
        runCatching { getSystemService(NotificationManager::class.java)?.notify(NOTIFICATION_ID, notification()) }
    }

    private fun finish() {
        if (running === this) running = null
        runCatching { ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE) }
        stopSelf()
    }

    private fun openSession(): MediaSession = session ?: MediaSession(this, SESSION_TAG).also { made ->
        made.setCallback(object : MediaSession.Callback() {
            override fun onPause() = pauseRequested()

            override fun onStop() = pauseRequested()
        })
        made.isActive = true
        session = made
    }

    private fun notification(): Notification {
        ensureChannel(this)
        val made = openSession()
        val title = source ?: APP_TITLE
        made.setMetadata(MediaMetadata.Builder().putString(MediaMetadata.METADATA_KEY_TITLE, title).build())
        made.setPlaybackState(
            PlaybackState.Builder()
                .setState(if (wanted) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED, PlaybackState.PLAYBACK_POSITION_UNKNOWN, if (wanted) 1f else 0f)
                .setActions(PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_STOP)
                .build(),
        )
        val pause = PendingIntent.getService(this, 0, Intent(this, PageSoundService::class.java).setAction(ACTION_PAUSE), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val builder = Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle(title)
            .setContentText(if (wanted) PLAYING_TEXT else PAUSED_TEXT)
            .setOngoing(true)
            .setShowWhen(false)
            .setCategory(Notification.CATEGORY_TRANSPORT)
            .setVisibility(if (source == null) Notification.VISIBILITY_PRIVATE else Notification.VISIBILITY_PUBLIC)
            .setStyle(Notification.MediaStyle().setMediaSession(made.sessionToken))
        if (wanted) {
            builder.addAction(Notification.Action.Builder(Icon.createWithResource(this, android.R.drawable.ic_media_pause), PAUSE_LABEL, pause).build())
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
        private const val QUIET_GRACE_MILLIS = 10_000L

        private val main = Handler(Looper.getMainLooper())
        private var running: PageSoundService? = null
        private var starting = false
        private var wanted = false
        private var source: String? = null
        private var onPause: (() -> Unit)? = null
        private var stopDue = false
        private val stopWhenQuiet = Runnable {
            stopDue = true
            running?.finish()
        }

        fun playing(context: Context, from: String?, pause: () -> Unit) {
            main.removeCallbacks(stopWhenQuiet)
            onPause = pause
            source = from
            wanted = true
            stopDue = false
            running?.let { it.refresh(); return }
            if (starting) return
            starting = true
            val started = runCatching { context.startForegroundService(Intent(context, PageSoundService::class.java)) }
            started.exceptionOrNull()?.let {
                starting = false
                Log.w(LOG_TAG, "media playback service refused", it)
            }
        }

        fun quiet() {
            main.removeCallbacks(stopWhenQuiet)
            wanted = false
            running?.refresh()
            main.postDelayed(stopWhenQuiet, QUIET_GRACE_MILLIS)
        }

        private fun pauseRequested() {
            main.post { onPause?.invoke() }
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
