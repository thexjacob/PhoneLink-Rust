package com.winrust.phonelink

import android.app.Notification
import android.app.RemoteInput
import android.content.ComponentName
import android.content.Intent
import android.media.MediaMetadata
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.os.Bundle
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import androidx.core.app.NotificationCompat
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.CopyOnWriteArrayList

data class MirroredNotif(
    val key: String,
    val app: String,
    val title: String,
    val body: String,
    val canReply: Boolean,
    val timeStr: String,
)

data class NowPlayingInfo(
    val playing: Boolean = false,
    val app: String = "",
    val title: String = "",
    val artist: String = "",
)

data class CapturedRcsMsg(
    val conversation: String,
    val sender: String,
    val body: String,
    val dateMs: Long,
)

class PhoneLinkNotificationListener : NotificationListenerService() {
    companion object {
        @Volatile
        var instance: PhoneLinkNotificationListener? = null
        val current = CopyOnWriteArrayList<MirroredNotif>()
        val capturedRcs = CopyOnWriteArrayList<CapturedRcsMsg>()
        @Volatile
        var rcsVersion: Long = 0L
        @Volatile
        var nowPlaying: NowPlayingInfo = NowPlayingInfo()

        fun dismiss(key: String) {
            try {
                instance?.cancelNotification(key)
            } catch (_: Throwable) {}
        }

        fun clearAll() {
            try {
                instance?.cancelAllNotifications()
            } catch (_: Throwable) {}
        }

        fun reply(key: String, replyText: String): Boolean {
            val svc = instance ?: return false
            val active = try { svc.activeNotifications } catch (_: Throwable) { null } ?: return false
            val sbn = active.firstOrNull { it.key == key } ?: return false
            val actions = sbn.notification?.actions ?: return false
            for (action in actions) {
                val inputs = action.remoteInputs ?: continue
                if (inputs.isEmpty() || action.actionIntent == null) continue
                try {
                    val intent = Intent()
                    val bundle = Bundle()
                    for (ri in inputs) {
                        bundle.putCharSequence(ri.resultKey, replyText)
                    }
                    RemoteInput.addResultsToIntent(inputs, intent, bundle)
                    action.actionIntent.send(svc, 0, intent)
                    return true
                } catch (_: Throwable) {}
            }
            return false
        }
    }

    override fun onListenerConnected() {
        instance = this
        refreshAll()
    }

    override fun onListenerDisconnected() {
        if (instance === this) instance = null
    }

    override fun onNotificationPosted(sbn: StatusBarNotification?) {
        if (sbn != null) captureMessagingNotif(sbn)
        refreshAll()
    }

    private fun captureMessagingNotif(sbn: StatusBarNotification) {
        val pkg = sbn.packageName.orEmpty()
        if (pkg != "com.google.android.apps.messaging" && pkg != "com.samsung.android.messaging") return
        try {
            val style = NotificationCompat.MessagingStyle.extractMessagingStyleFromNotification(sbn.notification)
            if (style != null && style.messages.isNotEmpty()) {
                val convTitle = style.conversationTitle?.toString()?.trim().orEmpty()
                for (m in style.messages) {
                    val body = m.text?.toString()?.trim().orEmpty()
                    if (body.isEmpty()) continue
                    val sender = m.person?.name?.toString()?.trim().orEmpty()
                    val conv = convTitle.ifEmpty { sender }
                    if (conv.isEmpty()) continue
                    addCapturedRcs(CapturedRcsMsg(conv, sender.ifEmpty { conv }, body, m.timestamp.takeIf { it > 0 } ?: sbn.postTime))
                }
                return
            }
            val extras = sbn.notification?.extras ?: return
            val title = extras.getCharSequence(Notification.EXTRA_TITLE)?.toString()?.trim().orEmpty()
            val text = extras.getCharSequence(Notification.EXTRA_BIG_TEXT)?.toString()?.trim()?.ifEmpty { null }
                ?: extras.getCharSequence(Notification.EXTRA_TEXT)?.toString()?.trim().orEmpty()
            if (title.isNotEmpty() && text.isNotEmpty()) {
                addCapturedRcs(CapturedRcsMsg(title, title, text, sbn.postTime))
            }
        } catch (_: Throwable) {}
    }

    private fun addCapturedRcs(msg: CapturedRcsMsg) {
        val dup = capturedRcs.any {
            it.conversation == msg.conversation &&
                it.body == msg.body &&
                kotlin.math.abs(it.dateMs - msg.dateMs) < 10_000L
        }
        if (dup) return
        capturedRcs.add(0, msg)
        while (capturedRcs.size > 120) {
            capturedRcs.removeAt(capturedRcs.size - 1)
        }
        rcsVersion++
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification?) {
        refreshAll()
    }

    fun refreshAll() {
        refreshMedia()
        val list = mutableListOf<MirroredNotif>()
        val active = try { activeNotifications } catch (_: Throwable) { null } ?: return
        val fmt = SimpleDateFormat("h:mm a", Locale.US)
        for (sbn in active) {
            if (sbn.packageName == packageName) continue
            captureMessagingNotif(sbn)
            val extras = sbn.notification?.extras ?: continue
            val title = extras.getCharSequence(Notification.EXTRA_TITLE)?.toString()?.trim().orEmpty()
            val text = extras.getCharSequence(Notification.EXTRA_BIG_TEXT)?.toString()?.trim()
                ?.ifEmpty { null }
                ?: extras.getCharSequence(Notification.EXTRA_TEXT)?.toString()?.trim().orEmpty()
            if (title.isEmpty() && text.isEmpty()) continue
            val appName = try {
                val ai = packageManager.getApplicationInfo(sbn.packageName, 0)
                packageManager.getApplicationLabel(ai).toString()
            } catch (_: Throwable) {
                sbn.packageName.substringAfterLast('.')
            }
            val canReply = sbn.notification?.actions?.any { act ->
                act.remoteInputs?.isNotEmpty() == true && act.actionIntent != null
            } == true
            val timeStr = fmt.format(Date(sbn.postTime))
            list.add(
                MirroredNotif(
                    key = sbn.key,
                    app = appName.replace('\t', ' ').replace('\n', ' '),
                    title = title.replace('\t', ' ').replace('\n', ' '),
                    body = text.replace('\t', ' ').replace('\n', ' '),
                    canReply = canReply,
                    timeStr = timeStr,
                )
            )
            if (list.size >= 25) break
        }
        current.clear()
        current.addAll(list)
    }

    private fun refreshMedia() {
        try {
            val msm = getSystemService(MediaSessionManager::class.java) ?: return
            val cn = ComponentName(this, PhoneLinkNotificationListener::class.java)
            val controllers = msm.getActiveSessions(cn)
            val chosen = controllers.firstOrNull {
                it.playbackState?.state == PlaybackState.STATE_PLAYING
            } ?: controllers.firstOrNull()
            if (chosen == null) {
                nowPlaying = NowPlayingInfo()
                return
            }
            val md = chosen.metadata
            val title = md?.getString(MediaMetadata.METADATA_KEY_TITLE).orEmpty()
            val artist = md?.getString(MediaMetadata.METADATA_KEY_ARTIST)
                ?.ifEmpty { md.getString(MediaMetadata.METADATA_KEY_ALBUM_ARTIST) }
                .orEmpty()
            val appName = try {
                val ai = packageManager.getApplicationInfo(chosen.packageName, 0)
                packageManager.getApplicationLabel(ai).toString()
            } catch (_: Throwable) {
                chosen.packageName.substringAfterLast('.')
            }
            val isPlaying = chosen.playbackState?.state == PlaybackState.STATE_PLAYING
            nowPlaying = NowPlayingInfo(
                playing = isPlaying,
                app = appName.replace('\t', ' ').replace('\n', ' '),
                title = title.replace('\t', ' ').replace('\n', ' '),
                artist = artist.replace('\t', ' ').replace('\n', ' '),
            )
        } catch (_: Throwable) {}
    }
}
