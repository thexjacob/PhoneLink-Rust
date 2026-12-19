package com.winrust.phonelink

import android.Manifest
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.ui.Alignment
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat

data class PendingQrPair(
    val ip: String,
    val pin: String,
    val id: String,
    val fp: String,
)

class MainActivity : ComponentActivity() {
    private val refreshTick = mutableIntStateOf(0)
    private val pendingQr = mutableStateOf<PendingQrPair?>(null)
    private val activeSas = mutableStateOf("")

    private val permLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) { results ->
        refreshTick.intValue++
        val stillMissing = missingPermissions()
        if (stillMissing.isEmpty()) {
            Toast.makeText(this, "All permissions granted!", Toast.LENGTH_SHORT).show()
            startLinkService()
        } else {
            Toast.makeText(
                this,
                "Some permissions blocked by Android — opening App Info to enable them.",
                Toast.LENGTH_LONG
            ).show()
            openAppInfo()
        }
        val _ignored = results
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        startLinkService()
        handlePairDeepLink(intent)

        setContent {
            MaterialTheme(colorScheme = darkColorScheme(primary = Color(0xFF3B82F6))) {
                Surface(modifier = Modifier.fillMaxSize(), color = Color(0xFF121216)) {
                    val tick = refreshTick.intValue
                    val qrPrompt = pendingQr.value
                    val sasCode = activeSas.value
                    if (qrPrompt != null) {
                        val alreadyPaired = PairStore.isPaired(this)
                        AlertDialog(
                            onDismissRequest = { pendingQr.value = null },
                            title = { Text("Pair with PC?") },
                            text = {
                                Text(
                                    if (alreadyPaired)
                                        "WARNING: Your phone is already paired to a PC. Pairing with ${qrPrompt.ip} will replace your current pairing and sync SMS, calls, notifications, and photos to this PC."
                                    else
                                        "Pair PhoneLink Companion with PC at ${qrPrompt.ip} using pubkey-pinned ECDH encryption?"
                                )
                            },
                            confirmButton = {
                                Button(onClick = {
                                    val p = qrPrompt
                                    pendingQr.value = null
                                    Toast.makeText(this, "Pairing with ${p.ip}...", Toast.LENGTH_SHORT).show()
                                    PhoneLinkService.pairWithQr(this, p.ip, p.pin, p.id, p.fp) { _, msg ->
                                        runOnUiThread {
                                            Toast.makeText(this, msg, Toast.LENGTH_LONG).show()
                                            refreshTick.intValue++
                                        }
                                    }
                                }) {
                                    Text("Pair")
                                }
                            },
                            dismissButton = {
                                OutlinedButton(onClick = { pendingQr.value = null }) {
                                    Text("Cancel")
                                }
                            },
                        )
                    }
                    CompanionScreen(
                        permTick = tick,
                        activeSas = sasCode,
                        checkPerm = { hasPerm(it) },
                        notifAccessGranted = { PhoneLinkNotificationListener.instance != null },
                        onRequestPermissions = { requestAllPermissions() },
                        onOpenAppInfo = { openAppInfo() },
                        onOpenNotifAccess = {
                            startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
                        },
                        onRestartService = {
                            startLinkService()
                            Toast.makeText(this, "Reconnecting over Wi-Fi...", Toast.LENGTH_SHORT).show()
                        },
                        onStartSasPair = {
                            PhoneLinkService.pairWithSas(
                                this,
                                onSasReady = { code -> runOnUiThread { activeSas.value = code } },
                                onDone = { _, msg ->
                                    runOnUiThread {
                                        activeSas.value = ""
                                        Toast.makeText(this, msg, Toast.LENGTH_LONG).show()
                                        refreshTick.intValue++
                                    }
                                },
                            )
                        },
                        onUnpair = {
                            PairStore.clear(this)
                            PhoneLinkService.pairedIp = ""
                            PhoneLinkService.status.value = PhoneLinkService.status.value.copy(paired = false, connected = false, lastAction = "Unpaired — scan QR or tap Pair")
                            refreshTick.intValue++
                        },
                        onScanQr = {
                            try {
                                startActivity(Intent("android.media.action.STILL_IMAGE_CAMERA"))
                                Toast.makeText(this, "Point camera at the PC QR code and tap the PhoneLink link", Toast.LENGTH_LONG).show()
                            } catch (_: Throwable) {
                                Toast.makeText(this, "Open your Camera app and scan the PC QR code", Toast.LENGTH_LONG).show()
                            }
                        },
                        onSendClipboardToPc = {
                            val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                            val clip = cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(this)?.toString().orEmpty()
                            PhoneLinkService.sendClipboardToPc(this, clip) { _, msg ->
                                runOnUiThread {
                                    Toast.makeText(this, msg, Toast.LENGTH_SHORT).show()
                                }
                            }
                        },
                        isPaired = { PairStore.isPaired(this) },
                        runAtStartup = { PairStore.runAtStartup(this) },
                        onToggleRunAtStartup = { on ->
                            PairStore.setRunAtStartup(this, on)
                            refreshTick.intValue++
                        },
                    )
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handlePairDeepLink(intent)
    }

    private fun handlePairDeepLink(intent: Intent?) {
        val uri = intent?.data ?: return
        if (uri.scheme != "phonelink" || uri.host != "pair") return
        val ip = uri.getQueryParameter("ip")?.trim().orEmpty()
        val pin = uri.getQueryParameter("pin")?.trim().orEmpty()
        val id = uri.getQueryParameter("id")?.trim().orEmpty()
        val fp = uri.getQueryParameter("fp")?.trim().orEmpty()
        if (!PhoneLinkCrypto.isPrivateIpv4(ip)) {
            Toast.makeText(this, "Blocked unsafe pairing link (non-LAN IP)", Toast.LENGTH_LONG).show()
            return
        }
        if (pin.length != 6 || !pin.all { it.isDigit() } || fp.length != 32) {
            Toast.makeText(this, "Invalid QR pairing link", Toast.LENGTH_LONG).show()
            return
        }
        pendingQr.value = PendingQrPair(ip = ip, pin = pin, id = id, fp = fp)
    }

    override fun onResume() {
        super.onResume()
        refreshTick.intValue++
    }

    private fun startLinkService() {
        val intent = Intent(this, PhoneLinkService::class.java)
        ContextCompat.startForegroundService(this, intent)
    }

    private fun allPerms(): List<String> {
        val perms = mutableListOf(
            Manifest.permission.READ_SMS,
            Manifest.permission.SEND_SMS,
            Manifest.permission.READ_CONTACTS,
            Manifest.permission.READ_CALL_LOG,
            Manifest.permission.CALL_PHONE,
            Manifest.permission.CAMERA,
        )
        if (Build.VERSION.SDK_INT >= 33) {
            perms.add(Manifest.permission.POST_NOTIFICATIONS)
            perms.add(Manifest.permission.READ_MEDIA_IMAGES)
        }
        return perms
    }

    private fun hasPerm(p: String): Boolean =
        ContextCompat.checkSelfPermission(this, p) == PackageManager.PERMISSION_GRANTED

    private fun missingPermissions(): List<String> = allPerms().filter { !hasPerm(it) }

    private fun openAppInfo() {
        val intent = Intent(
            Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
            Uri.fromParts("package", packageName, null)
        )
        startActivity(intent)
    }

    private fun requestAllPermissions() {
        val missing = missingPermissions()
        if (missing.isEmpty()) {
            Toast.makeText(this, "All permissions are already granted!", Toast.LENGTH_SHORT).show()
            refreshTick.intValue++
            return
        }
        permLauncher.launch(missing.toTypedArray())
    }
}

@Composable
private fun CompanionScreen(
    permTick: Int,
    activeSas: String,
    checkPerm: (String) -> Boolean,
    notifAccessGranted: () -> Boolean,
    onRequestPermissions: () -> Unit,
    onOpenAppInfo: () -> Unit,
    onOpenNotifAccess: () -> Unit,
    onRestartService: () -> Unit,
    onStartSasPair: () -> Unit,
    onUnpair: () -> Unit,
    onScanQr: () -> Unit,
    onSendClipboardToPc: () -> Unit,
    isPaired: () -> Boolean,
    runAtStartup: () -> Boolean,
    onToggleRunAtStartup: (Boolean) -> Unit,
) {
    val _t = permTick
    val st by PhoneLinkService.status.collectAsState()
    var manualIp by remember { mutableStateOf(PhoneLinkService.manualPcIp) }
    val pairedNow = st.paired || isPaired()

    val smsOk = checkPerm(Manifest.permission.READ_SMS) && checkPerm(Manifest.permission.SEND_SMS)
    val callsOk = checkPerm(Manifest.permission.READ_CALL_LOG) && checkPerm(Manifest.permission.CALL_PHONE)
    val contactsOk = checkPerm(Manifest.permission.READ_CONTACTS)
    val photosOk = if (Build.VERSION.SDK_INT >= 33) checkPerm(Manifest.permission.READ_MEDIA_IMAGES) else true
    val notifOk = notifAccessGranted()
    val allOk = smsOk && callsOk && contactsOk && photosOk

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(Color(0xFF121216))
            .padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Spacer(Modifier.height(14.dp))
        Text("PhoneLink Companion", color = Color.White, fontSize = 24.sp, fontWeight = FontWeight.Bold)
        Text("Automatic Wi-Fi link for WinRust PhoneLink", color = Color(0xFF9CA3AF), fontSize = 13.sp)

        Card(
            colors = CardDefaults.cardColors(containerColor = Color(0xFF1E1E24)),
            shape = RoundedCornerShape(14.dp),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    if (st.connected) "Connected & Encrypted (${st.pcHost})"
                    else if (pairedNow) "Searching Wi-Fi for paired PC..."
                    else "Not Paired — Enter PIN from PC",
                    color = if (st.connected) Color(0xFF4ADE80) else Color(0xFF60A5FA),
                    fontSize = 16.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                if (st.pcIp.isNotEmpty()) {
                    Text("PC IP: ${st.pcIp}:${PhoneLinkService.SYNC_PORT} • AES-256-GCM", color = Color(0xFF9CA3AF), fontSize = 12.sp)
                }
                Text(st.lastAction, color = Color(0xFFD1D5DB), fontSize = 12.sp)
                if (pairedNow) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                        Button(
                            onClick = onSendClipboardToPc,
                            enabled = st.connected,
                            modifier = Modifier.weight(1f),
                        ) {
                            Text("Send Clipboard to PC", fontSize = 12.sp)
                        }
                        OutlinedButton(onClick = onUnpair) {
                            Text("Unpair", color = Color(0xFFF87171), fontSize = 12.sp)
                        }
                    }
                } else {
                    if (activeSas.length == 6) {
                        Text(
                            "Verify match code on PC: ${activeSas.substring(0, 3)} ${activeSas.substring(3)}",
                            color = Color(0xFFFBBF24),
                            fontSize = 16.sp,
                            fontWeight = FontWeight.Bold,
                        )
                        Text("Click 'Approve Match' in PC Settings to complete pairing.", color = Color(0xFF9CA3AF), fontSize = 12.sp)
                    } else {
                        Button(onClick = onScanQr, modifier = Modifier.fillMaxWidth()) {
                            Text("Scan Pair QR Code (Camera)")
                        }
                        OutlinedButton(onClick = onStartSasPair, modifier = Modifier.fillMaxWidth()) {
                            Text("Pair with PC (Verify 6-Digit Code)", color = Color(0xFF60A5FA))
                        }
                    }
                }
            }
        }

        // Live permission checklist
        Card(
            colors = CardDefaults.cardColors(containerColor = Color(0xFF1E1E24)),
            shape = RoundedCornerShape(14.dp),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 10.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("Run at startup", color = Color.White, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                    Text("Auto-start Wi-Fi link when phone boots", color = Color(0xFF9CA3AF), fontSize = 12.sp)
                }
                Switch(
                    checked = runAtStartup(),
                    onCheckedChange = onToggleRunAtStartup,
                )
            }
        }

        Card(
            colors = CardDefaults.cardColors(containerColor = Color(0xFF1E1E24)),
            shape = RoundedCornerShape(14.dp),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text("Permissions", color = Color.White, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                PermRow("SMS (Read & Send)", smsOk)
                PermRow("Calls & Call Log", callsOk)
                PermRow("Contacts", contactsOk)
                PermRow("Photos", photosOk)
                PermRow("Notification Mirroring", notifOk)
            }
        }

        Button(
            onClick = if (allOk) onOpenAppInfo else onRequestPermissions,
            colors = ButtonDefaults.buttonColors(
                containerColor = if (allOk) Color(0xFF16A34A) else Color(0xFF3B82F6)
            ),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(if (allOk) "All Permissions Granted ✓ (App Info)" else "Grant SMS, Calls, Contacts & Photos")
        }

        OutlinedButton(
            onClick = onOpenNotifAccess,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text(
                if (notifOk) "Notification Mirroring Active ✓" else "Enable Notification Mirroring Access",
                color = Color.White,
            )
        }

        OutlinedTextField(
            value = manualIp,
            onValueChange = {
                manualIp = it
                PhoneLinkService.manualPcIp = it
            },
            label = { Text("Optional PC IP override") },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )

        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            OutlinedButton(onClick = onRestartService) {
                Text("Reconnect", color = Color.White)
            }
        }
    }
}

@Composable
private fun PermRow(label: String, granted: Boolean) {
    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(label, color = Color(0xFFD1D5DB), fontSize = 12.sp)
        Text(
            if (granted) "✓ Granted" else "✗ Needed",
            color = if (granted) Color(0xFF4ADE80) else Color(0xFFF59E0B),
            fontSize = 12.sp,
            fontWeight = FontWeight.Medium,
        )
    }
}
