package com.winrust.phonelink

import android.app.Notification
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import java.util.concurrent.CopyOnWriteArrayList

data class MirroredNotif(
    val key: String,
    val app: String,
    val title: String,
    val body: String,
)

class PhoneLinkNotificationListener : NotificationListenerService() {
    companion object {
        @Volatile
        var instance: PhoneLinkNotificationListener? = null
        val current = CopyOnWriteArrayList<MirroredNotif>()

        fun dismiss(key: String) {
            try {
                instance?.cancelNotification(key)
            } catch (_: Throwable) {}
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
        refreshAll()
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification?) {
        refreshAll()
    }

    fun refreshAll() {
        val list = mutableListOf<MirroredNotif>()
        val active = try { activeNotifications } catch (_: Throwable) { null } ?: return
        for (sbn in active) {
            if (sbn.packageName == packageName) continue
            val extras = sbn.notification?.extras ?: continue
            val title = extras.getCharSequence(Notification.EXTRA_TITLE)?.toString()?.trim().orEmpty()
            val text = extras.getCharSequence(Notification.EXTRA_TEXT)?.toString()?.trim().orEmpty()
            if (title.isEmpty() && text.isEmpty()) continue
            val appName = try {
                val ai = packageManager.getApplicationInfo(sbn.packageName, 0)
                packageManager.getApplicationLabel(ai).toString()
            } catch (_: Throwable) {
                sbn.packageName.substringAfterLast('.')
            }
            list.add(
                MirroredNotif(
                    key = sbn.key,
                    app = appName.replace('\t', ' ').replace('\n', ' '),
                    title = title.replace('\t', ' ').replace('\n', ' '),
                    body = text.replace('\t', ' ').replace('\n', ' '),
                )
            )
            if (list.size >= 20) break
        }
        current.clear()
        current.addAll(list)
    }
}
