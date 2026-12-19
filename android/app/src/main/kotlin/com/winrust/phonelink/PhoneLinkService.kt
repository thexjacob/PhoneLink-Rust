package com.winrust.phonelink

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentUris
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.RingtoneManager
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.VibrationEffect
import android.os.Vibrator
import android.provider.CallLog
import android.provider.ContactsContract
import android.provider.MediaStore
import android.provider.Telephony
import android.telephony.SmsManager
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import kotlinx.coroutines.flow.MutableStateFlow
import java.io.ByteArrayOutputStream
import java.io.File
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean

data class LinkUiStatus(
    val running: Boolean = false,
    val connected: Boolean = false,
    val pcHost: String = "",
    val pcIp: String = "",
    val lastAction: String = "Listening for PhoneLink Rust on Wi-Fi...",
)

class PhoneLinkService : Service() {
    companion object {
        const val BEACON_PORT = 41716
        const val SYNC_PORT = 41717
        val status = MutableStateFlow(LinkUiStatus())
        @Volatile var manualPcIp: String = ""
    }

    private val running = AtomicBoolean(false)
    @Volatile private var discoveredIp: String = ""
    @Volatile private var discoveredHost: String = ""
    @Volatile private var discoveredPort: Int = SYNC_PORT
    private val uploadedPhotos = ConcurrentHashMap.newKeySet<String>()
    private val mainHandler = Handler(Looper.getMainLooper())

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        startForegroundNotification()
        if (running.compareAndSet(false, true)) {
            status.value = status.value.copy(running = true)
            Thread(::beaconLoop, "PhoneLink-Beacon").start()
            Thread(::syncLoop, "PhoneLink-Sync").start()
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        return START_STICKY
    }

    override fun onDestroy() {
        running.set(false)
        status.value = status.value.copy(running = false, connected = false)
        super.onDestroy()
    }

    private fun startForegroundNotification() {
        val channelId = "phonelink_sync"
        val nm = getSystemService(NotificationManager::class.java)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            nm.createNotificationChannel(
                NotificationChannel(channelId, "PhoneLink Wi-Fi Sync", NotificationManager.IMPORTANCE_LOW)
            )
        }
        val notif = NotificationCompat.Builder(this, channelId)
            .setContentTitle("PhoneLink Companion")
            .setContentText("Auto-connecting to PhoneLink Rust on Wi-Fi")
            .setSmallIcon(android.R.drawable.stat_sys_data_bluetooth)
            .setOngoing(true)
            .build()
        startForeground(101, notif)
    }

    private fun beaconLoop() {
        var sock: DatagramSocket? = null
        try {
            sock = DatagramSocket(BEACON_PORT).apply {
                broadcast = true
                soTimeout = 1500
            }
            val buf = ByteArray(1024)
            while (running.get()) {
                try {
                    val pkt = DatagramPacket(buf, buf.size)
                    sock.receive(pkt)
                    val text = String(pkt.data, 0, pkt.length, Charsets.UTF_8)
                    if (text.contains("\"phonelink\":\"pc\"")) {
                        val ip = pkt.address.hostAddress ?: continue
                        val host = extractJsonStr(text, "host") ?: ip
                        val port = extractJsonInt(text, "port") ?: SYNC_PORT
                        discoveredIp = ip
                        discoveredHost = host
                        discoveredPort = port
                    }
                } catch (_: Throwable) {
                    // Timeout; loop again
                }
            }
        } catch (_: Throwable) {
        } finally {
            try { sock?.close() } catch (_: Throwable) {}
        }
    }

    private fun syncLoop() {
        var tick = 0
        while (running.get()) {
            val ip = manualPcIp.trim().ifEmpty { discoveredIp }
            if (ip.isNotEmpty()) {
                try {
                    val payload = buildSyncPayload()
                    val cmd = postSync(ip, discoveredPort, payload)
                    status.value = status.value.copy(
                        running = true,
                        connected = true,
                        pcHost = discoveredHost.ifEmpty { ip },
                        pcIp = ip,
                    )
                    if (cmd.isNotEmpty()) {
                        executeCommand(ip, discoveredPort, cmd)
                    }
                    // Upload recent photo thumbnails periodically (every ~15s)
                    if (tick % 5 == 0) {
                        uploadRecentPhotos(ip, discoveredPort)
                    }
                } catch (e: Throwable) {
                    status.value = status.value.copy(
                        connected = false,
                        lastAction = "Waiting for PC ($ip)...",
                    )
                }
            }
            tick++
            try { Thread.sleep(3000) } catch (_: InterruptedException) { break }
        }
    }

    private fun buildSyncPayload(): String {
        val sb = StringBuilder(2048)
        sb.append("name=").append(Build.MODEL.replace('\n', ' ')).append('\n')

        val batIntent = registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        val level = batIntent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = batIntent?.getIntExtra(BatteryManager.EXTRA_SCALE, 100) ?: 100
        val pct = if (level >= 0 && scale > 0) (level * 100) / scale else -1
        val plugged = (batIntent?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) ?: 0) != 0
        if (pct >= 0) sb.append("battery=").append(pct).append('\n')
        sb.append("charging=").append(if (plugged) "1" else "0").append('\n')

        // Active notifications
        PhoneLinkNotificationListener.instance?.refreshAll()
        for (n in PhoneLinkNotificationListener.current.take(20)) {
            sb.append("notif=")
                .append(clean(n.key)).append('\t')
                .append(clean(n.app)).append('\t')
                .append(clean(n.title)).append('\t')
                .append(clean(n.body)).append('\n')
        }

        // Full SMS history (both inbox & sent) for real conversation threads
        if (hasPerm(Manifest.permission.READ_SMS)) {
            val contacts = loadContactMap()
            try {
                contentResolver.query(
                    Telephony.Sms.CONTENT_URI,
                    arrayOf(
                        Telephony.Sms.ADDRESS,
                        Telephony.Sms.BODY,
                        Telephony.Sms.TYPE,
                        Telephony.Sms.DATE,
                    ),
                    null,
                    null,
                    "${Telephony.Sms.DATE} DESC"
                )?.use { cur ->
                    var count = 0
                    while (cur.moveToNext() && count < 120) {
                        val addr = cur.getString(0).orEmpty()
                        val body = cur.getString(1).orEmpty()
                        val msgType = cur.getInt(2)
                        val isMe = if (msgType == Telephony.Sms.MESSAGE_TYPE_SENT) "1" else "0"
                        val name = lookupContact(contacts, addr)
                        if (addr.isNotEmpty() && body.isNotEmpty()) {
                            sb.append("sms=")
                                .append(clean(addr)).append('\t')
                                .append(clean(name)).append('\t')
                                .append(isMe).append('\t')
                                .append(clean(body)).append('\n')
                            count++
                        }
                    }
                }
            } catch (_: Throwable) {}
        }

        // Recent Calls
        if (hasPerm(Manifest.permission.READ_CALL_LOG)) {
            try {
                contentResolver.query(
                    CallLog.Calls.CONTENT_URI,
                    arrayOf(
                        CallLog.Calls.NUMBER,
                        CallLog.Calls.CACHED_NAME,
                        CallLog.Calls.TYPE,
                        CallLog.Calls.DURATION,
                    ),
                    null,
                    null,
                    "${CallLog.Calls.DATE} DESC"
                )?.use { cur ->
                    var count = 0
                    while (cur.moveToNext() && count < 18) {
                        val num = cur.getString(0).orEmpty()
                        val name = cur.getString(1).orEmpty()
                        val type = when (cur.getInt(2)) {
                            CallLog.Calls.INCOMING_TYPE -> "Incoming"
                            CallLog.Calls.OUTGOING_TYPE -> "Outgoing"
                            CallLog.Calls.MISSED_TYPE -> "Missed"
                            else -> "Call"
                        }
                        val dur = cur.getLong(3)
                        sb.append("call=")
                            .append(clean(num)).append('\t')
                            .append(clean(name)).append('\t')
                            .append(type).append('\t')
                            .append(dur).append('\n')
                        count++
                    }
                }
            } catch (_: Throwable) {}
        }

        return sb.toString()
    }

    private fun uploadRecentPhotos(ip: String, port: Int) {
        val perm = if (Build.VERSION.SDK_INT >= 33) Manifest.permission.READ_MEDIA_IMAGES else Manifest.permission.READ_EXTERNAL_STORAGE
        if (!hasPerm(perm)) return
        try {
            contentResolver.query(
                MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                arrayOf(MediaStore.Images.Media._ID, MediaStore.Images.Media.DISPLAY_NAME),
                null,
                null,
                "${MediaStore.Images.Media.DATE_ADDED} DESC"
            )?.use { cur ->
                var count = 0
                while (cur.moveToNext() && count < 12) {
                    val id = cur.getLong(0)
                    val name = cur.getString(1) ?: "photo_$id.jpg"
                    count++
                    if (!uploadedPhotos.add(name)) continue
                    val uri = ContentUris.withAppendedId(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, id)
                    val jpeg = loadThumbJpeg(uri) ?: continue
                    val encName = URLEncoder.encode(name, "UTF-8")
                    val conn = (URL("http://$ip:$port/photo?name=$encName").openConnection() as HttpURLConnection).apply {
                        requestMethod = "POST"
                        doOutput = true
                        connectTimeout = 2500
                        readTimeout = 3000
                        setRequestProperty("Content-Type", "image/jpeg")
                    }
                    conn.outputStream.use { it.write(jpeg) }
                    conn.responseCode
                    conn.disconnect()
                }
            }
        } catch (_: Throwable) {}
    }

    private fun loadThumbJpeg(uri: Uri): ByteArray? {
        return try {
            val opts = BitmapFactory.Options().apply { inSampleSize = 4 }
            val raw = contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, opts) } ?: return null
            val maxDim = 360
            val scale = maxDim.toFloat() / maxOf(raw.width, raw.height).coerceAtLeast(1)
            val scaled = if (scale < 1f) {
                Bitmap.createScaledBitmap(raw, (raw.width * scale).toInt().coerceAtLeast(1), (raw.height * scale).toInt().coerceAtLeast(1), true)
            } else raw
            val out = ByteArrayOutputStream()
            scaled.compress(Bitmap.CompressFormat.JPEG, 78, out)
            if (scaled !== raw) scaled.recycle()
            raw.recycle()
            out.toByteArray()
        } catch (_: Throwable) {
            null
        }
    }

    private fun postSync(ip: String, port: Int, body: String): String {
        val conn = (URL("http://$ip:$port/sync").openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 2000
            readTimeout = 2500
            setRequestProperty("Content-Type", "text/plain; charset=utf-8")
        }
        conn.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
        val resp = conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
        conn.disconnect()
        return resp.trim()
    }

    private fun executeCommand(ip: String, port: Int, cmd: String) {
        when {
            cmd == "ring" -> {
                status.value = status.value.copy(lastAction = "Ring triggered from PC")
                mainHandler.post {
                    try {
                        val uri = RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE)
                        val r = RingtoneManager.getRingtone(applicationContext, uri)
                        r?.play()
                        mainHandler.postDelayed({ try { r?.stop() } catch (_: Throwable) {} }, 4000)
                        val vib = getSystemService(Vibrator::class.java)
                        vib?.vibrate(VibrationEffect.createOneShot(1200, VibrationEffect.DEFAULT_AMPLITUDE))
                    } catch (_: Throwable) {}
                }
            }
            cmd.startsWith("clipboard:") -> {
                val txt = cmd.removePrefix("clipboard:")
                status.value = status.value.copy(lastAction = "Clipboard synced from PC")
                mainHandler.post {
                    val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                    cm.setPrimaryClip(ClipData.newPlainText("PhoneLink", txt))
                }
            }
            cmd.startsWith("sms:") -> {
                val payload = cmd.removePrefix("sms:")
                val tab = payload.indexOf('\t')
                if (tab > 0 && hasPerm(Manifest.permission.SEND_SMS)) {
                    val number = payload.substring(0, tab).trim()
                    val body = payload.substring(tab + 1).trim()
                    if (number.isNotEmpty() && body.isNotEmpty()) {
                        try {
                            val mgr = getSystemService(SmsManager::class.java)
                            val parts = mgr.divideMessage(body)
                            mgr.sendMultipartTextMessage(number, null, parts, null, null)
                            status.value = status.value.copy(lastAction = "Sent SMS to $number")
                        } catch (e: Throwable) {
                            status.value = status.value.copy(lastAction = "SMS error: ${e.message}")
                        }
                    }
                }
            }
            cmd.startsWith("call:") -> {
                val number = cmd.removePrefix("call:").trim()
                if (number.isNotEmpty()) {
                    status.value = status.value.copy(lastAction = "Calling $number")
                    mainHandler.post {
                        try {
                            val action = if (hasPerm(Manifest.permission.CALL_PHONE)) Intent.ACTION_CALL else Intent.ACTION_DIAL
                            val intent = Intent(action, Uri.parse("tel:$number")).apply {
                                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                            }
                            startActivity(intent)
                        } catch (_: Throwable) {}
                    }
                }
            }
            cmd.startsWith("dismiss:") -> {
                val key = cmd.removePrefix("dismiss:").trim()
                PhoneLinkNotificationListener.dismiss(key)
                status.value = status.value.copy(lastAction = "Dismissed notification")
            }
            cmd.startsWith("file:") -> {
                val fname = cmd.removePrefix("file:").trim().ifEmpty { "download.bin" }
                try {
                    val conn = (URL("http://$ip:$port/file").openConnection() as HttpURLConnection).apply {
                        connectTimeout = 3000
                        readTimeout = 15000
                    }
                    val bytes = conn.inputStream.use { it.readBytes() }
                    conn.disconnect()
                    val dlDir = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
                    dlDir.mkdirs()
                    File(dlDir, fname).writeBytes(bytes)
                    status.value = status.value.copy(lastAction = "Saved $fname to Downloads")
                } catch (_: Throwable) {}
            }
        }
    }

    private fun loadContactMap(): Map<String, String> {
        if (!hasPerm(Manifest.permission.READ_CONTACTS)) return emptyMap()
        val map = mutableMapOf<String, String>()
        try {
            contentResolver.query(
                ContactsContract.CommonDataKinds.Phone.CONTENT_URI,
                arrayOf(
                    ContactsContract.CommonDataKinds.Phone.NUMBER,
                    ContactsContract.CommonDataKinds.Phone.DISPLAY_NAME,
                ),
                null,
                null,
                null
            )?.use { cur ->
                while (cur.moveToNext()) {
                    val digits = cur.getString(0).orEmpty().filter { it.isDigit() }
                    val name = cur.getString(1).orEmpty()
                    if (digits.length >= 7 && name.isNotEmpty()) {
                        map[digits.takeLast(10)] = name
                    }
                }
            }
        } catch (_: Throwable) {}
        return map
    }

    private fun lookupContact(map: Map<String, String>, address: String): String {
        val digits = address.filter { it.isDigit() }
        if (digits.length >= 7) {
            map[digits.takeLast(10)]?.let { return it }
        }
        return address
    }

    private fun hasPerm(p: String): Boolean =
        ContextCompat.checkSelfPermission(this, p) == PackageManager.PERMISSION_GRANTED

    private fun clean(s: String): String =
        s.replace('\t', ' ').replace('\r', ' ').replace('\n', ' ').trim()

    private fun extractJsonStr(src: String, key: String): String? {
        val needle = "\"$key\":\""
        val i = src.indexOf(needle)
        if (i < 0) return null
        val rest = src.substring(i + needle.length)
        val end = rest.indexOf('"')
        return if (end >= 0) rest.substring(0, end) else null
    }

    private fun extractJsonInt(src: String, key: String): Int? {
        val needle = "\"$key\":"
        val i = src.indexOf(needle)
        if (i < 0) return null
        val digits = src.substring(i + needle.length).trimStart().takeWhile { it.isDigit() }
        return digits.toIntOrNull()
    }
}
