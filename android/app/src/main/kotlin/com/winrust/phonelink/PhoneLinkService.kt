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
import android.media.AudioManager
import android.media.RingtoneManager
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.SystemClock
import android.os.VibrationEffect
import android.os.Vibrator
import android.provider.CallLog
import android.provider.ContactsContract
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.provider.Settings
import android.provider.Telephony
import android.telephony.SmsManager
import android.view.KeyEvent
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
import java.security.interfaces.ECPublicKey
import java.text.SimpleDateFormat
import java.util.Calendar
import java.util.Date
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean

data class LinkUiStatus(
    val running: Boolean = false,
    val connected: Boolean = false,
    val paired: Boolean = false,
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
        @Volatile var lastSeenIp: String = ""
        @Volatile var pairedIp: String = ""

        fun activePcIp(): String = manualPcIp.trim().ifEmpty { lastSeenIp.ifEmpty { pairedIp } }

        fun sendClipboardToPc(ctx: Context, text: String, onDone: (Boolean, String) -> Unit) {
            val trimmed = text.trim()
            if (trimmed.isEmpty()) {
                onDone(false, "Phone clipboard is empty")
                return
            }
            val ip = activePcIp()
            val keys = PairStore.sessionKeys(ctx)
            if (ip.isEmpty() || keys == null) {
                onDone(false, "Not connected to paired PC")
                return
            }
            Thread {
                try {
                    val enc = PhoneLinkCrypto.encryptV2(keys.p2c, PairStore.nextP2cSeq(), "p2c", "/pc_clip", trimmed.toByteArray(Charsets.UTF_8))
                    val conn = (URL("http://$ip:$SYNC_PORT/pc_clip").openConnection() as HttpURLConnection).apply {
                        requestMethod = "POST"
                        doOutput = true
                        connectTimeout = 2500
                        readTimeout = 3000
                        setRequestProperty("Content-Type", "application/octet-stream")
                        setRequestProperty("X-PL-Enc", "2")
                    }
                    conn.outputStream.use { it.write(enc) }
                    val code = conn.responseCode
                    conn.disconnect()
                    if (code == 200) {
                        status.value = status.value.copy(lastAction = "Sent clipboard to PC")
                        onDone(true, "Copied to PC clipboard!")
                    } else {
                        onDone(false, "PC rejected clipboard ($code)")
                    }
                } catch (e: Throwable) {
                    onDone(false, "Send error: ${e.message}")
                }
            }.start()
        }

        fun shareUrlToPc(ctx: Context, url: String, onDone: (Boolean, String) -> Unit) {
            val ip = activePcIp()
            val keys = PairStore.sessionKeys(ctx)
            if (ip.isEmpty() || keys == null) {
                onDone(false, "Not connected to paired PC")
                return
            }
            Thread {
                try {
                    val enc = PhoneLinkCrypto.encryptV2(keys.p2c, PairStore.nextP2cSeq(), "p2c", "/share_url", url.trim().toByteArray(Charsets.UTF_8))
                    val conn = (URL("http://$ip:$SYNC_PORT/share_url").openConnection() as HttpURLConnection).apply {
                        requestMethod = "POST"
                        doOutput = true
                        connectTimeout = 2500
                        readTimeout = 3000
                        setRequestProperty("Content-Type", "application/octet-stream")
                        setRequestProperty("X-PL-Enc", "2")
                    }
                    conn.outputStream.use { it.write(enc) }
                    val code = conn.responseCode
                    conn.disconnect()
                    if (code == 200) {
                        status.value = status.value.copy(lastAction = "Opened link on PC")
                        onDone(true, "Opened link on PC!")
                    } else {
                        onDone(false, "PC rejected link ($code)")
                    }
                } catch (e: Throwable) {
                    onDone(false, "Share error: ${e.message}")
                }
            }.start()
        }

        fun shareFileToPc(ctx: Context, uri: Uri, onDone: (Boolean, String) -> Unit) {
            val ip = activePcIp()
            val keys = PairStore.sessionKeys(ctx)
            if (ip.isEmpty() || keys == null) {
                onDone(false, "Not connected to paired PC")
                return
            }
            Thread {
                try {
                    var name = "shared_file.bin"
                    ctx.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cur ->
                        if (cur.moveToFirst()) {
                            cur.getString(0)?.takeIf { it.isNotBlank() }?.let { name = it }
                        }
                    }
                    val bytes = ctx.contentResolver.openInputStream(uri)?.use { inp ->
                        val out = ByteArrayOutputStream()
                        val buf = ByteArray(16384)
                        var total = 0
                        val limit = 30 * 1024 * 1024
                        while (true) {
                            val n = inp.read(buf)
                            if (n <= 0) break
                            total += n
                            if (total > limit) {
                                onDone(false, "File too large (max 30 MB)")
                                return@Thread
                            }
                            out.write(buf, 0, n)
                        }
                        out.toByteArray()
                    } ?: run {
                        onDone(false, "Could not read shared file")
                        return@Thread
                    }
                    val enc = PhoneLinkCrypto.encryptV2(keys.p2c, PairStore.nextP2cSeq(), "p2c", "/pc_file", bytes)
                    val encName = URLEncoder.encode(name, "UTF-8")
                    val conn = (URL("http://$ip:$SYNC_PORT/pc_file?name=$encName").openConnection() as HttpURLConnection).apply {
                        requestMethod = "POST"
                        doOutput = true
                        connectTimeout = 3000
                        readTimeout = 20000
                        setRequestProperty("Content-Type", "application/octet-stream")
                        setRequestProperty("X-PL-Enc", "2")
                        setRequestProperty("X-File-Name", encName)
                    }
                    conn.outputStream.use { it.write(enc) }
                    val code = conn.responseCode
                    conn.disconnect()
                    if (code == 200) {
                        status.value = status.value.copy(lastAction = "Sent $name to PC")
                        onDone(true, "Sent $name to PC!")
                    } else {
                        onDone(false, "PC rejected file ($code)")
                    }
                } catch (e: Throwable) {
                    onDone(false, "File share error: ${e.message}")
                }
            }.start()
        }

        fun pairWithQr(
            ctx: Context,
            ip: String,
            pin: String,
            expectedId: String,
            expectedFp: String,
            onDone: (Boolean, String) -> Unit,
        ) {
            val cleanIp = ip.trim()
            val cleanPin = pin.trim()
            val cleanFp = expectedFp.trim().lowercase()
            if (!PhoneLinkCrypto.isPrivateIpv4(cleanIp)) {
                onDone(false, "Blocked non-LAN IP address")
                return
            }
            if (cleanPin.length != 6 || !cleanPin.all { it.isDigit() } || cleanFp.length != 32) {
                onDone(false, "Invalid QR pairing data")
                return
            }
            Thread {
                try {
                    val (kp, phonePub65) = PhoneLinkCrypto.generateEcdhP256()
                    val pubHex = PhoneLinkCrypto.hexEncode(phonePub65)
                    val initConn = (URL("http://$cleanIp:$SYNC_PORT/pair/init").openConnection() as HttpURLConnection).apply {
                        requestMethod = "POST"
                        connectTimeout = 2500
                        readTimeout = 3000
                        setRequestProperty("X-Pair-Pub", pubHex)
                        setRequestProperty("X-Pair-Mode", "qr")
                    }
                    if (initConn.responseCode != 200) {
                        initConn.disconnect()
                        onDone(false, "Pairing window closed on PC")
                        return@Thread
                    }
                    val initText = initConn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
                    initConn.disconnect()
                    var pcId = ""
                    var pcPubHex = ""
                    for (line in initText.lines()) {
                        if (line.startsWith("id=")) pcId = line.removePrefix("id=").trim()
                        else if (line.startsWith("pub=")) pcPubHex = line.removePrefix("pub=").trim()
                    }
                    val pcPub65 = PhoneLinkCrypto.hexDecode(pcPubHex)
                    if (pcId.isEmpty() || (expectedId.isNotEmpty() && pcId != expectedId) || pcPub65 == null || pcPub65.size != 65) {
                        onDone(false, "PC identity mismatch")
                        return@Thread
                    }
                    // Verify out-of-band 128-bit ECDH public-key fingerprint from QR!
                    val actualFp = PhoneLinkCrypto.hexEncode(PhoneLinkCrypto.sha256(pcPub65).copyOfRange(0, 16))
                    if (!PhoneLinkCrypto.constantTimeEq(actualFp.toByteArray(), cleanFp.toByteArray())) {
                        onDone(false, "PC public key fingerprint mismatch!")
                        return@Thread
                    }
                    val shared = PhoneLinkCrypto.ecdhP256Agree(kp.private, kp.public as ECPublicKey, pcPub65)
                        ?: run { onDone(false, "ECDH key agreement failed"); return@Thread }
                    val salt = cleanPin.toByteArray(Charsets.UTF_8) +
                        byteArrayOf('|'.code.toByte()) +
                        pcId.toByteArray(Charsets.UTF_8) +
                        byteArrayOf('|'.code.toByte()) +
                        phonePub65 +
                        byteArrayOf('|'.code.toByte()) +
                        pcPub65
                    val masterKey = PhoneLinkCrypto.hkdfSha25632(salt, shared, "phonelink-master-v2".toByteArray(Charsets.UTF_8))
                    val phoneConfIn = "phone-confirm-v2:".toByteArray(Charsets.UTF_8) + pcId.toByteArray(Charsets.UTF_8) + phonePub65 + pcPub65
                    val phoneConf = PhoneLinkCrypto.hmacSha256(masterKey, phoneConfIn)

                    val confConn = (URL("http://$cleanIp:$SYNC_PORT/pair/confirm").openConnection() as HttpURLConnection).apply {
                        requestMethod = "POST"
                        connectTimeout = 2500
                        readTimeout = 3000
                        setRequestProperty("X-Pair-Pub", pubHex)
                        setRequestProperty("X-Pair-Confirm", PhoneLinkCrypto.hexEncode(phoneConf))
                    }
                    if (confConn.responseCode != 200) {
                        confConn.disconnect()
                        onDone(false, "Invalid PIN or pairing expired")
                        return@Thread
                    }
                    val confText = confConn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
                    confConn.disconnect()
                    val givenPcConfHex = confText.lines().firstOrNull { it.startsWith("confirm=") }?.removePrefix("confirm=")?.trim().orEmpty()
                    val givenPcConf = PhoneLinkCrypto.hexDecode(givenPcConfHex)
                    val pcConfIn = "pc-confirm-v2:".toByteArray(Charsets.UTF_8) + pcId.toByteArray(Charsets.UTF_8) + phonePub65 + pcPub65
                    val expectedPcConf = PhoneLinkCrypto.hmacSha256(masterKey, pcConfIn)
                    if (givenPcConf != null && PhoneLinkCrypto.constantTimeEq(expectedPcConf, givenPcConf)) {
                        pairedIp = cleanIp
                        lastSeenIp = cleanIp
                        PairStore.save(ctx, pcId, masterKey)
                        status.value = status.value.copy(paired = true, pcIp = cleanIp, lastAction = "Paired via pubkey-pinned QR!")
                        onDone(true, "Paired & Encrypted!")
                    } else {
                        onDone(false, "PC failed key confirmation!")
                    }
                } catch (e: Throwable) {
                    onDone(false, "Pairing error: ${e.message}")
                }
            }.start()
        }

        fun pairWithSas(
            ctx: Context,
            onSasReady: (String) -> Unit,
            onDone: (Boolean, String) -> Unit,
        ) {
            val ip = manualPcIp.trim().ifEmpty { lastSeenIp }
            if (ip.isEmpty() || !PhoneLinkCrypto.isPrivateIpv4(ip)) {
                onDone(false, "No PC found on Wi-Fi yet")
                return
            }
            Thread {
                try {
                    val (kp, phonePub65) = PhoneLinkCrypto.generateEcdhP256()
                    val pubHex = PhoneLinkCrypto.hexEncode(phonePub65)
                    val initConn = (URL("http://$ip:$SYNC_PORT/pair/init").openConnection() as HttpURLConnection).apply {
                        requestMethod = "POST"
                        connectTimeout = 2500
                        readTimeout = 3000
                        setRequestProperty("X-Pair-Pub", pubHex)
                        setRequestProperty("X-Pair-Mode", "sas")
                    }
                    if (initConn.responseCode != 200) {
                        initConn.disconnect()
                        onDone(false, "Open Pairing on PC Settings first")
                        return@Thread
                    }
                    val initText = initConn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
                    initConn.disconnect()
                    var pcId = ""
                    var pcPubHex = ""
                    for (line in initText.lines()) {
                        if (line.startsWith("id=")) pcId = line.removePrefix("id=").trim()
                        else if (line.startsWith("pub=")) pcPubHex = line.removePrefix("pub=").trim()
                    }
                    val pcPub65 = PhoneLinkCrypto.hexDecode(pcPubHex)
                    if (pcId.isEmpty() || pcPub65 == null || pcPub65.size != 65) {
                        onDone(false, "Invalid PC pairing response")
                        return@Thread
                    }
                    val shared = PhoneLinkCrypto.ecdhP256Agree(kp.private, kp.public as ECPublicKey, pcPub65)
                        ?: run { onDone(false, "ECDH key agreement failed"); return@Thread }
                    val sas = PhoneLinkCrypto.computeSas(shared, phonePub65, pcPub65)
                    onSasReady(sas)

                    val salt = sas.toByteArray(Charsets.UTF_8) +
                        byteArrayOf('|'.code.toByte()) +
                        pcId.toByteArray(Charsets.UTF_8) +
                        byteArrayOf('|'.code.toByte()) +
                        phonePub65 +
                        byteArrayOf('|'.code.toByte()) +
                        pcPub65
                    val masterKey = PhoneLinkCrypto.hkdfSha25632(salt, shared, "phonelink-master-v2".toByteArray(Charsets.UTF_8))
                    val phoneConfIn = "phone-confirm-v2:".toByteArray(Charsets.UTF_8) + pcId.toByteArray(Charsets.UTF_8) + phonePub65 + pcPub65
                    val phoneConfHex = PhoneLinkCrypto.hexEncode(PhoneLinkCrypto.hmacSha256(masterKey, phoneConfIn))

                    for (attempt in 0 until 60) {
                        Thread.sleep(1000)
                        val pollConn = (URL("http://$ip:$SYNC_PORT/pair/sas_status").openConnection() as HttpURLConnection).apply {
                            requestMethod = "POST"
                            connectTimeout = 2500
                            readTimeout = 3000
                            setRequestProperty("X-Pair-Pub", pubHex)
                            setRequestProperty("X-Pair-Confirm", phoneConfHex)
                        }
                        val code = pollConn.responseCode
                        if (code == 202) {
                            pollConn.disconnect()
                            continue
                        }
                        if (code == 200) {
                            val confText = pollConn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
                            pollConn.disconnect()
                            val givenPcConfHex = confText.lines().firstOrNull { it.startsWith("confirm=") }?.removePrefix("confirm=")?.trim().orEmpty()
                            val givenPcConf = PhoneLinkCrypto.hexDecode(givenPcConfHex)
                            val pcConfIn = "pc-confirm-v2:".toByteArray(Charsets.UTF_8) + pcId.toByteArray(Charsets.UTF_8) + phonePub65 + pcPub65
                            val expectedPcConf = PhoneLinkCrypto.hmacSha256(masterKey, pcConfIn)
                            if (givenPcConf != null && PhoneLinkCrypto.constantTimeEq(expectedPcConf, givenPcConf)) {
                                pairedIp = ip
                                lastSeenIp = ip
                                PairStore.save(ctx, pcId, masterKey)
                                status.value = status.value.copy(paired = true, pcIp = ip, lastAction = "Paired with SAS + ECDH!")
                                onDone(true, "Paired & Encrypted!")
                                return@Thread
                            }
                        } else {
                            pollConn.disconnect()
                        }
                        onDone(false, "Pairing denied or expired")
                        return@Thread
                    }
                    onDone(false, "Timed out waiting for PC approval")
                } catch (e: Throwable) {
                    onDone(false, "Pairing error: ${e.message}")
                }
            }.start()
        }
    }

    private val running = AtomicBoolean(false)
    @Volatile private var discoveredIp: String = ""
    @Volatile private var discoveredHost: String = ""
    @Volatile private var discoveredPort: Int = SYNC_PORT
    private val uploadedPhotos = ConcurrentHashMap.newKeySet<String>()
    private val mainHandler = Handler(Looper.getMainLooper())
    private lateinit var cameraStreamer: PhoneCameraStreamer
    @Volatile private var cachedMessagesBlock: String = ""
    @Volatile private var lastMsgRefreshTick: Int = -100
    @Volatile private var lastSeenRcsVersion: Long = -1L

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        cameraStreamer = PhoneCameraStreamer(applicationContext)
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
        if (::cameraStreamer.isInitialized) cameraStreamer.stop()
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
                        val jsonIp = extractJsonStr(text, "ip").orEmpty()
                        val host = extractJsonStr(text, "host") ?: ip
                        val port = extractJsonInt(text, "port") ?: SYNC_PORT
                        val id = extractJsonStr(text, "id").orEmpty()
                        val ts = extractJsonLong(text, "ts") ?: 0L
                        val macHex = extractJsonStr(text, "mac").orEmpty()
                        val pinnedId = PairStore.pcId(this)
                        if (pinnedId.isNotEmpty()) {
                            if (id != pinnedId || jsonIp != ip) continue
                            val keys = PairStore.sessionKeys(this) ?: continue
                            val nowSec = System.currentTimeMillis() / 1000L
                            if (ts <= 0L || kotlin.math.abs(nowSec - ts) > 120L) continue
                            val givenMac = PhoneLinkCrypto.hexDecode(macHex) ?: continue
                            val expectedMac = PhoneLinkCrypto.hmacSha256(keys.beacon, "$id:$jsonIp:$port:$host:$ts".toByteArray(Charsets.UTF_8))
                            if (!PhoneLinkCrypto.constantTimeEq(expectedMac, givenMac)) {
                                // Ignore spoofed / unauthenticated beacon!
                                continue
                            }
                        }
                        discoveredIp = ip
                        discoveredHost = host
                        discoveredPort = port
                        lastSeenIp = ip
                    }
                } catch (_: Throwable) {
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
            val paired = PairStore.isPaired(this)
            val ip = manualPcIp.trim().ifEmpty { discoveredIp.ifEmpty { pairedIp } }
            if (ip.isNotEmpty() && paired) {
                try {
                    val includeContacts = (tick % 10 == 0)
                    val curRcsVer = PhoneLinkNotificationListener.rcsVersion
                    val refreshMessages = (tick - lastMsgRefreshTick >= 4) || cachedMessagesBlock.isEmpty() || curRcsVer != lastSeenRcsVersion
                    val payload = buildSyncPayload(includeContacts, refreshMessages)
                    if (refreshMessages) {
                        lastMsgRefreshTick = tick
                        lastSeenRcsVersion = curRcsVer
                    }
                    val cmd = postSync(ip, discoveredPort, payload)
                    status.value = status.value.copy(
                        running = true,
                        connected = true,
                        paired = true,
                        pcHost = discoveredHost.ifEmpty { ip },
                        pcIp = ip,
                    )
                    if (cmd.isNotEmpty()) {
                        executeCommand(ip, discoveredPort, cmd)
                    }
                    if (tick % 5 == 0) {
                        uploadRecentPhotos(ip, discoveredPort)
                    }
                } catch (_: Throwable) {
                    status.value = status.value.copy(
                        connected = false,
                        paired = paired,
                        lastAction = "Waiting for paired PC ($ip)...",
                    )
                }
            } else if (ip.isNotEmpty() && !paired) {
                status.value = status.value.copy(
                    connected = false,
                    paired = false,
                    pcHost = discoveredHost.ifEmpty { ip },
                    pcIp = ip,
                    lastAction = "Found PC ($ip) — enter 6-digit PIN to pair",
                )
            }
            tick++
            try { Thread.sleep(2500) } catch (_: InterruptedException) { break }
        }
    }

    private fun formatTime(ms: Long): String {
        if (ms <= 0L) return ""
        val now = Calendar.getInstance()
        val cal = Calendar.getInstance().apply { timeInMillis = ms }
        return if (now.get(Calendar.YEAR) == cal.get(Calendar.YEAR) &&
            now.get(Calendar.DAY_OF_YEAR) == cal.get(Calendar.DAY_OF_YEAR)
        ) {
            SimpleDateFormat("h:mm a", Locale.US).format(Date(ms))
        } else if (now.get(Calendar.YEAR) == cal.get(Calendar.YEAR) &&
            now.get(Calendar.DAY_OF_YEAR) - cal.get(Calendar.DAY_OF_YEAR) == 1
        ) {
            "Yesterday"
        } else {
            SimpleDateFormat("MMM d", Locale.US).format(Date(ms))
        }
    }

    private fun buildSyncPayload(includeContacts: Boolean, refreshMessages: Boolean = true): String {
        val sb = StringBuilder(4096)
        sb.append("name=").append(Build.MODEL.replace('\n', ' ')).append('\n')

        val batIntent = registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        val level = batIntent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = batIntent?.getIntExtra(BatteryManager.EXTRA_SCALE, 100) ?: 100
        val pct = if (level >= 0 && scale > 0) (level * 100) / scale else -1
        val plugged = (batIntent?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) ?: 0) != 0
        if (pct >= 0) sb.append("battery=").append(pct).append('\n')
        sb.append("charging=").append(if (plugged) "1" else "0").append('\n')

        // DND & Ringer status
        val nm = getSystemService(NotificationManager::class.java)
        val dnd = try {
            nm.currentInterruptionFilter != NotificationManager.INTERRUPTION_FILTER_ALL
        } catch (_: Throwable) { false }
        sb.append("dnd=").append(if (dnd) "1" else "0").append('\n')

        val am = getSystemService(AudioManager::class.java)
        val ringer = when (try { am.ringerMode } catch (_: Throwable) { AudioManager.RINGER_MODE_NORMAL }) {
            AudioManager.RINGER_MODE_VIBRATE -> "Vibrate"
            AudioManager.RINGER_MODE_SILENT -> "Silent"
            else -> "Sound"
        }
        sb.append("ringer=").append(ringer).append('\n')
        if (::cameraStreamer.isInitialized) {
            sb.append("camera=").append(if (cameraStreamer.isStreaming) "1" else "0").append('\n')
            sb.append("camera_lens=").append(if (cameraStreamer.useBackCamera) "Back" else "Front").append('\n')
            sb.append("torch=").append(if (cameraStreamer.torchOn) "1" else "0").append('\n')
            sb.append("camera_rot=").append(cameraStreamer.autoRotationDeg).append('\n')
        }

        // Active notifications + Now Playing media
        PhoneLinkNotificationListener.instance?.refreshAll()
        val media = PhoneLinkNotificationListener.nowPlaying
        if (media.title.isNotEmpty()) {
            sb.append("media=")
                .append(if (media.playing) "1" else "0").append('\t')
                .append(clean(media.app)).append('\t')
                .append(clean(media.title)).append('\t')
                .append(clean(media.artist)).append('\n')
        }
        for (n in PhoneLinkNotificationListener.current.take(25)) {
            sb.append("notif=")
                .append(clean(n.key)).append('\t')
                .append(clean(n.app)).append('\t')
                .append(clean(n.title)).append('\t')
                .append(clean(n.body)).append('\t')
                .append(if (n.canReply) "1" else "0").append('\t')
                .append(clean(n.timeStr)).append('\n')
        }

        val contacts = loadContactMap()

        // Full SMS + MMS/RCS history (thread-deduped so up to 40 recent conversations always sync!)
        if (hasPerm(Manifest.permission.READ_SMS)) {
            if (refreshMessages || cachedMessagesBlock.isEmpty()) {
                cachedMessagesBlock = buildMessagesBlock(contacts)
            }
            sb.append(cachedMessagesBlock)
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
                        CallLog.Calls.DATE,
                    ),
                    null,
                    null,
                    "${CallLog.Calls.DATE} DESC"
                )?.use { cur ->
                    var count = 0
                    while (cur.moveToNext() && count < 30) {
                        val num = cur.getString(0).orEmpty()
                        val name = cur.getString(1).orEmpty().ifEmpty { lookupContact(contacts, num) }
                        val type = when (cur.getInt(2)) {
                            CallLog.Calls.INCOMING_TYPE -> "Incoming"
                            CallLog.Calls.OUTGOING_TYPE -> "Outgoing"
                            CallLog.Calls.MISSED_TYPE -> "Missed"
                            else -> "Call"
                        }
                        val dur = cur.getLong(3)
                        val dateMs = cur.getLong(4)
                        sb.append("call=")
                            .append(clean(num)).append('\t')
                            .append(clean(name)).append('\t')
                            .append(type).append('\t')
                            .append(dur).append('\t')
                            .append(formatTime(dateMs)).append('\n')
                        count++
                    }
                }
            } catch (_: Throwable) {}
        }

        // Contacts directory (sent every ~25s)
        if (includeContacts && hasPerm(Manifest.permission.READ_CONTACTS)) {
            for ((cname, cnum) in loadContactList().take(120)) {
                sb.append("contact=").append(clean(cname)).append('\t').append(clean(cnum)).append('\n')
            }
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
                while (cur.moveToNext() && count < 16) {
                    val id = cur.getLong(0)
                    val name = cur.getString(1) ?: "photo_$id.jpg"
                    count++
                    if (!uploadedPhotos.add(name)) continue
                    val uri = ContentUris.withAppendedId(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, id)
                    val jpeg = loadThumbJpeg(uri) ?: continue
                    val keys = PairStore.sessionKeys(this) ?: return
                    val encJpeg = PhoneLinkCrypto.encryptV2(keys.p2c, PairStore.nextP2cSeq(), "p2c", "/photo", jpeg)
                    val encName = URLEncoder.encode(name, "UTF-8")
                    val conn = (URL("http://$ip:$port/photo?name=$encName").openConnection() as HttpURLConnection).apply {
                        requestMethod = "POST"
                        doOutput = true
                        connectTimeout = 2500
                        readTimeout = 3000
                        setRequestProperty("Content-Type", "application/octet-stream")
                        setRequestProperty("X-PL-Enc", "2")
                    }
                    conn.outputStream.use { it.write(encJpeg) }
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
        val keys = PairStore.sessionKeys(this) ?: throw IllegalStateException("Not paired")
        val enc = PhoneLinkCrypto.encryptV2(keys.p2c, PairStore.nextP2cSeq(), "p2c", "/sync", body.toByteArray(Charsets.UTF_8))
        val conn = (URL("http://$ip:$port/sync").openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 2000
            readTimeout = 2500
            setRequestProperty("Content-Type", "application/octet-stream")
            setRequestProperty("X-PL-Enc", "2")
        }
        conn.outputStream.use { it.write(enc) }
        if (conn.responseCode != 200) {
            conn.disconnect()
            throw IllegalStateException("Auth failed (${conn.responseCode})")
        }
        val respBytes = conn.inputStream.use { it.readBytes() }
        conn.disconnect()
        val reqNonceHex = PhoneLinkCrypto.hexEncode(enc.copyOfRange(8, 20))
        val (seq, dec) = PhoneLinkCrypto.decryptV2WithAad(keys.c2p, respBytes) { respSeq ->
            "c2p|/sync|$reqNonceHex|$respSeq".toByteArray(Charsets.UTF_8)
        } ?: return ""
        if (!PairStore.checkC2pSeq(seq)) return ""
        return String(dec, Charsets.UTF_8).trim()
    }

    private fun executeCommand(ip: String, port: Int, cmd: String) {
        when {
            cmd == "camera:start" -> {
                cameraStreamer.start(ip, port)
                status.value = status.value.copy(lastAction = "Camera Link streaming")
            }
            cmd == "camera:stop" -> {
                cameraStreamer.stop()
                status.value = status.value.copy(lastAction = "Camera Link stopped")
            }
            cmd == "camera:switch" -> {
                cameraStreamer.switchCamera(ip, port)
                status.value = status.value.copy(lastAction = "Switched camera lens")
            }
            cmd == "camera:torch" -> {
                cameraStreamer.toggleTorch()
                status.value = status.value.copy(lastAction = "Toggled flashlight")
            }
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
            cmd == "dnd:toggle" -> {
                val nm = getSystemService(NotificationManager::class.java)
                try {
                    if (nm.isNotificationPolicyAccessGranted) {
                        val next = if (nm.currentInterruptionFilter == NotificationManager.INTERRUPTION_FILTER_ALL)
                            NotificationManager.INTERRUPTION_FILTER_PRIORITY
                        else
                            NotificationManager.INTERRUPTION_FILTER_ALL
                        nm.setInterruptionFilter(next)
                        status.value = status.value.copy(lastAction = "Toggled Do Not Disturb")
                    } else {
                        mainHandler.post {
                            try {
                                startActivity(Intent(Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                            } catch (_: Throwable) {}
                        }
                        status.value = status.value.copy(lastAction = "Grant DND access on phone")
                    }
                } catch (_: Throwable) {}
            }
            cmd == "ringer:cycle" -> {
                val am = getSystemService(AudioManager::class.java)
                val nm = getSystemService(NotificationManager::class.java)
                try {
                    val next = when (am.ringerMode) {
                        AudioManager.RINGER_MODE_NORMAL -> AudioManager.RINGER_MODE_VIBRATE
                        AudioManager.RINGER_MODE_VIBRATE -> if (nm.isNotificationPolicyAccessGranted) AudioManager.RINGER_MODE_SILENT else AudioManager.RINGER_MODE_NORMAL
                        else -> AudioManager.RINGER_MODE_NORMAL
                    }
                    am.ringerMode = next
                    status.value = status.value.copy(lastAction = "Changed ringer mode")
                } catch (_: Throwable) {}
            }
            cmd.startsWith("media:") -> {
                val am = getSystemService(AudioManager::class.java)
                val keyCode = when (cmd.removePrefix("media:")) {
                    "prev" -> KeyEvent.KEYCODE_MEDIA_PREVIOUS
                    "next" -> KeyEvent.KEYCODE_MEDIA_NEXT
                    else -> KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE
                }
                val now = SystemClock.uptimeMillis()
                try {
                    am.dispatchMediaKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_DOWN, keyCode, 0))
                    am.dispatchMediaKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_UP, keyCode, 0))
                    status.value = status.value.copy(lastAction = "Media: ${cmd.removePrefix("media:")}")
                } catch (_: Throwable) {}
            }
            cmd == "clear_notifs" -> {
                PhoneLinkNotificationListener.clearAll()
                status.value = status.value.copy(lastAction = "Cleared all notifications")
            }
            cmd.startsWith("reply:") -> {
                val payload = cmd.removePrefix("reply:")
                val tab = payload.indexOf('\t')
                if (tab > 0) {
                    val key = payload.substring(0, tab).trim()
                    val text = payload.substring(tab + 1).trim()
                    val ok = PhoneLinkNotificationListener.reply(key, text)
                    status.value = status.value.copy(lastAction = if (ok) "Replied to notification" else "Notification doesn't support inline reply")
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
                    val number = sanitizePhoneNumber(payload.substring(0, tab))
                    val body = payload.substring(tab + 1).trim()
                    if (number != null && body.isNotEmpty()) {
                        try {
                            val mgr = getSystemService(SmsManager::class.java)
                            val parts = mgr.divideMessage(body)
                            mgr.sendMultipartTextMessage(number, null, parts, null, null)
                            lastMsgRefreshTick = -100
                            status.value = status.value.copy(lastAction = "Sent SMS to $number")
                        } catch (e: Throwable) {
                            status.value = status.value.copy(lastAction = "SMS error: ${e.message}")
                        }
                    }
                }
            }
            cmd.startsWith("call:") -> {
                val number = sanitizePhoneNumber(cmd.removePrefix("call:"))
                if (number != null) {
                    status.value = status.value.copy(lastAction = "Calling $number")
                    mainHandler.post {
                        try {
                            val action = if (hasPerm(Manifest.permission.CALL_PHONE)) Intent.ACTION_CALL else Intent.ACTION_DIAL
                            val intent = Intent(action, Uri.fromParts("tel", number, null)).apply {
                                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                            }
                            startActivity(intent)
                        } catch (_: Throwable) {}
                    }
                } else {
                    status.value = status.value.copy(lastAction = "Blocked invalid phone number")
                }
            }
            cmd.startsWith("dismiss:") -> {
                val key = cmd.removePrefix("dismiss:").trim()
                PhoneLinkNotificationListener.dismiss(key)
                status.value = status.value.copy(lastAction = "Dismissed notification")
            }
            cmd.startsWith("photo_full:") -> {
                val targetName = cmd.removePrefix("photo_full:").trim()
                if (targetName.isNotEmpty()) {
                    uploadFullResPhoto(ip, port, targetName)
                }
            }
            cmd.startsWith("file:") -> {
                val rawName = cmd.removePrefix("file:").trim()
                val fname = File(rawName).name.replace(Regex("[^a-zA-Z0-9._-]"), "_").ifEmpty { "download.bin" }
                try {
                    val keys = PairStore.sessionKeys(this) ?: return
                    val pcId = PairStore.pcId(this)
                    val ts = System.currentTimeMillis() / 1000L
                    val authMac = PhoneLinkCrypto.hmacSha256(keys.p2c, "GET /file:$pcId:$ts".toByteArray(Charsets.UTF_8))
                    val conn = (URL("http://$ip:$port/file").openConnection() as HttpURLConnection).apply {
                        connectTimeout = 3000
                        readTimeout = 15000
                        setRequestProperty("X-PL-Ts", ts.toString())
                        setRequestProperty("X-PL-Auth", PhoneLinkCrypto.hexEncode(authMac))
                    }
                    if (conn.responseCode != 200) {
                        conn.disconnect()
                        return
                    }
                    val encBytes = conn.inputStream.use { it.readBytes() }
                    conn.disconnect()
                    val (seq, bytes) = PhoneLinkCrypto.decryptV2(keys.c2p, "c2p", "/file", encBytes) ?: return
                    if (!PairStore.checkC2pSeq(seq)) return
                    val dlDir = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
                    dlDir.mkdirs()
                    File(dlDir, fname).writeBytes(bytes)
                    status.value = status.value.copy(lastAction = "Saved $fname to Downloads")
                } catch (_: Throwable) {}
            }
        }
    }

    private fun uploadFullResPhoto(ip: String, port: Int, targetName: String) {
        val perm = if (Build.VERSION.SDK_INT >= 33) Manifest.permission.READ_MEDIA_IMAGES else Manifest.permission.READ_EXTERNAL_STORAGE
        if (!hasPerm(perm)) return
        val keys = PairStore.sessionKeys(this) ?: return
        try {
            var matchedUri: Uri? = null
            contentResolver.query(
                MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                arrayOf(MediaStore.Images.Media._ID, MediaStore.Images.Media.DISPLAY_NAME),
                null,
                null,
                "${MediaStore.Images.Media.DATE_ADDED} DESC"
            )?.use { cur ->
                var scanned = 0
                while (cur.moveToNext() && scanned < 60) {
                    val id = cur.getLong(0)
                    val disp = cur.getString(1) ?: "photo_$id.jpg"
                    val safeDisp = disp.replace(Regex("[^a-zA-Z0-9._ ()-]"), "_")
                    if (disp == targetName || safeDisp == targetName) {
                        matchedUri = ContentUris.withAppendedId(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, id)
                        break
                    }
                    scanned++
                }
            }
            val uri = matchedUri ?: return
            val rawBytes = contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: return
            val payload = if (rawBytes.size > 10 * 1024 * 1024) {
                val bmp = BitmapFactory.decodeByteArray(rawBytes, 0, rawBytes.size) ?: return
                val maxDim = 2560
                val scale = maxDim.toFloat() / maxOf(bmp.width, bmp.height).coerceAtLeast(1)
                val scaled = if (scale < 1f) {
                    Bitmap.createScaledBitmap(bmp, (bmp.width * scale).toInt().coerceAtLeast(1), (bmp.height * scale).toInt().coerceAtLeast(1), true)
                } else bmp
                val out = ByteArrayOutputStream()
                scaled.compress(Bitmap.CompressFormat.JPEG, 90, out)
                if (scaled !== bmp) scaled.recycle()
                bmp.recycle()
                out.toByteArray()
            } else {
                rawBytes
            }
            val enc = PhoneLinkCrypto.encryptV2(keys.p2c, PairStore.nextP2cSeq(), "p2c", "/photo_full", payload)
            val encName = URLEncoder.encode(targetName, "UTF-8")
            val conn = (URL("http://$ip:$port/photo_full?name=$encName").openConnection() as HttpURLConnection).apply {
                requestMethod = "POST"
                doOutput = true
                connectTimeout = 3000
                readTimeout = 15000
                setRequestProperty("Content-Type", "application/octet-stream")
                setRequestProperty("X-PL-Enc", "1")
            }
            conn.outputStream.use { it.write(enc) }
            val code = conn.responseCode
            conn.disconnect()
            if (code == 200) {
                status.value = status.value.copy(lastAction = "Sent full-res $targetName")
            }
        } catch (_: Throwable) {}
    }

    private fun buildMessagesBlock(contacts: Map<String, String>): String {
        data class RawMsg(val dateMs: Long, val addr: String, val name: String, val isMe: Boolean, val body: String)
        val combined = ArrayList<RawMsg>(400)
        val smsPerThread = HashMap<Long, Int>()
        val mmsPerThread = HashMap<Long, Int>()
        val maxThreads = 40
        val maxPerThread = 15

        // 1. Standard SMS (scan up to 4000 rows, skipping full threads in O(1))
        try {
            contentResolver.query(
                Telephony.Sms.CONTENT_URI,
                arrayOf(
                    Telephony.Sms.THREAD_ID,
                    Telephony.Sms.ADDRESS,
                    Telephony.Sms.BODY,
                    Telephony.Sms.TYPE,
                    Telephony.Sms.DATE,
                ),
                null,
                null,
                "${Telephony.Sms.DATE} DESC"
            )?.use { cur ->
                var scanned = 0
                while (cur.moveToNext() && scanned < 4000) {
                    scanned++
                    val tid = cur.getLong(0)
                    val cnt = smsPerThread.getOrDefault(tid, 0)
                    if (cnt >= maxPerThread) continue
                    if (cnt == 0 && smsPerThread.size >= maxThreads) continue
                    val addr = cur.getString(1).orEmpty().trim()
                    val body = cur.getString(2).orEmpty().trim()
                    val msgType = cur.getInt(3)
                    val dateMs = cur.getLong(4)
                    val isMe = (msgType == Telephony.Sms.MESSAGE_TYPE_SENT || msgType == Telephony.Sms.MESSAGE_TYPE_OUTBOX)
                    if (addr.isNotEmpty() && body.isNotEmpty()) {
                        smsPerThread[tid] = cnt + 1
                        combined.add(RawMsg(dateMs, addr, lookupContact(contacts, addr), isMe, body))
                    }
                }
            }
        } catch (_: Throwable) {}

        // 2. MMS & Google Messages RCS (scan up to 5000 rows, skipping full threads BEFORE part/addr queries!)
        try {
            contentResolver.query(
                Telephony.Mms.CONTENT_URI,
                arrayOf(
                    Telephony.Mms._ID,
                    Telephony.Mms.THREAD_ID,
                    Telephony.Mms.DATE,
                    Telephony.Mms.MESSAGE_BOX,
                ),
                null,
                null,
                "${Telephony.Mms.DATE} DESC"
            )?.use { cur ->
                var scanned = 0
                while (cur.moveToNext() && scanned < 5000) {
                    scanned++
                    val mmsId = cur.getLong(0)
                    val tid = cur.getLong(1)
                    val cnt = mmsPerThread.getOrDefault(tid, 0)
                    if (cnt >= maxPerThread) continue
                    if (cnt == 0 && mmsPerThread.size >= maxThreads) continue
                    val rawDate = cur.getLong(2)
                    val dateMs = if (rawDate < 10_000_000_000L) rawDate * 1000L else rawDate
                    val box = cur.getInt(3)
                    val isMe = (box == Telephony.Mms.MESSAGE_BOX_SENT || box == Telephony.Mms.MESSAGE_BOX_OUTBOX)
                    val body = loadMmsBody(mmsId)
                    val addr = if (body.isNotEmpty()) loadMmsAddress(mmsId, isMe) else ""
                    if (body.isEmpty() || addr.isEmpty()) continue
                    mmsPerThread[tid] = cnt + 1
                    combined.add(RawMsg(dateMs, addr, lookupContact(contacts, addr), isMe, body))
                }
            }
        } catch (_: Throwable) {}

        // 3. Live Google Messages RCS captured from NotificationListener (covers Android 15/16 E2EE RCS hidden from TelephonyProvider)
        val rcsList = PhoneLinkNotificationListener.capturedRcs
        if (rcsList.isNotEmpty()) {
            val nameToNum = HashMap<String, String>()
            for ((cname, cnum) in loadContactList()) {
                nameToNum[cname.lowercase()] = cnum
            }
            for (r in rcsList) {
                val resolvedAddr = nameToNum[r.conversation.lowercase()] ?: r.conversation
                val displayBody = if (r.sender.isNotEmpty() && !r.sender.equals(r.conversation, ignoreCase = true)) {
                    "${r.sender}: ${r.body}"
                } else {
                    r.body
                }
                val dup = combined.any {
                    it.body == displayBody && kotlin.math.abs(it.dateMs - r.dateMs) < 15_000L
                }
                if (!dup) {
                    combined.add(RawMsg(r.dateMs, resolvedAddr, r.conversation, false, displayBody))
                }
            }
        }

        combined.sortByDescending { it.dateMs }
        val out = StringBuilder(8192)
        for (m in combined.take(500)) {
            out.append("sms=")
                .append(clean(m.addr)).append('\t')
                .append(clean(m.name)).append('\t')
                .append(if (m.isMe) "1" else "0").append('\t')
                .append(clean(m.body)).append('\t')
                .append(formatTime(m.dateMs)).append('\t')
                .append(m.dateMs / 1000L).append('\n')
        }
        return out.toString()
    }

    private fun loadMmsBody(mmsId: Long): String {
        val textParts = StringBuilder()
        var mediaLabel = ""
        try {
            contentResolver.query(
                Uri.parse("content://mms/part"),
                arrayOf("_id", "ct", "text", "_data"),
                "mid=?",
                arrayOf(mmsId.toString()),
                null
            )?.use { cur ->
                while (cur.moveToNext()) {
                    val partId = cur.getString(0).orEmpty()
                    val ct = cur.getString(1).orEmpty().lowercase()
                    val textCol = cur.getString(2).orEmpty()
                    val dataCol = cur.getString(3).orEmpty()
                    when {
                        ct.startsWith("text/plain") -> {
                            val chunk = if (dataCol.isNotEmpty() && partId.isNotEmpty()) {
                                try {
                                    contentResolver.openInputStream(Uri.parse("content://mms/part/$partId"))
                                        ?.bufferedReader(Charsets.UTF_8)
                                        ?.use { it.readText() }
                                        .orEmpty()
                                } catch (_: Throwable) {
                                    textCol
                                }
                            } else {
                                textCol
                            }
                            if (chunk.isNotBlank()) {
                                if (textParts.isNotEmpty()) textParts.append(' ')
                                textParts.append(chunk.trim())
                            }
                        }
                        ct.startsWith("image/") && mediaLabel.isEmpty() -> mediaLabel = "[Photo]"
                        ct.startsWith("video/") && mediaLabel.isEmpty() -> mediaLabel = "[Video]"
                        ct.startsWith("audio/") && mediaLabel.isEmpty() -> mediaLabel = "[Audio]"
                    }
                }
            }
        } catch (_: Throwable) {}
        return textParts.toString().ifEmpty { mediaLabel }
    }

    private fun loadMmsAddress(mmsId: Long, isMe: Boolean): String {
        val wantType = if (isMe) 151 else 137 // PduHeaders.TO = 151, PduHeaders.FROM = 137
        var fallback = ""
        try {
            contentResolver.query(
                Uri.parse("content://mms/$mmsId/addr"),
                arrayOf("address", "type"),
                null,
                null,
                null
            )?.use { cur ->
                while (cur.moveToNext()) {
                    val addr = cur.getString(0).orEmpty().trim()
                    val type = cur.getInt(1)
                    if (addr.isEmpty() || addr.equals("insert-address-token", ignoreCase = true)) continue
                    if (type == wantType) return addr
                    if (fallback.isEmpty()) fallback = addr
                }
            }
        } catch (_: Throwable) {}
        return fallback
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

    private fun loadContactList(): List<Pair<String, String>> {
        if (!hasPerm(Manifest.permission.READ_CONTACTS)) return emptyList()
        val seen = LinkedHashMap<String, String>()
        try {
            contentResolver.query(
                ContactsContract.CommonDataKinds.Phone.CONTENT_URI,
                arrayOf(
                    ContactsContract.CommonDataKinds.Phone.DISPLAY_NAME,
                    ContactsContract.CommonDataKinds.Phone.NUMBER,
                ),
                null,
                null,
                "${ContactsContract.CommonDataKinds.Phone.DISPLAY_NAME} ASC"
            )?.use { cur ->
                while (cur.moveToNext()) {
                    val name = cur.getString(0).orEmpty().trim()
                    val num = cur.getString(1).orEmpty().trim()
                    if (name.isNotEmpty() && num.isNotEmpty() && !seen.containsKey(name)) {
                        seen[name] = num
                    }
                }
            }
        } catch (_: Throwable) {}
        return seen.entries.map { it.key to it.value }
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

    private fun sanitizePhoneNumber(raw: String): String? {
        val t = raw.trim()
        // Reject USSD/MMI codes or special dialer chars (*, #, %, ;, ,)
        if (t.any { it == '*' || it == '#' || it == '%' || it == ';' || it == ',' }) return null
        val hasPlus = t.startsWith("+")
        val digits = t.filter { it.isDigit() }
        if (digits.length < 3 || digits.length > 15) return null
        return if (hasPlus) "+$digits" else digits
    }

    private fun extractJsonInt(src: String, key: String): Int? {
        val needle = "\"$key\":"
        val i = src.indexOf(needle)
        if (i < 0) return null
        val digits = src.substring(i + needle.length).trimStart().takeWhile { it.isDigit() }
        return digits.toIntOrNull()
    }

    private fun extractJsonLong(src: String, key: String): Long? {
        val needle = "\"$key\":"
        val i = src.indexOf(needle)
        if (i < 0) return null
        val digits = src.substring(i + needle.length).trimStart().takeWhile { it.isDigit() }
        return digits.toLongOrNull()
    }
}
