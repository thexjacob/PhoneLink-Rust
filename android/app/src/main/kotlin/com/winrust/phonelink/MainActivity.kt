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
import androidx.compose.material3.Button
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

class MainActivity : ComponentActivity() {
    private val refreshTick = mutableIntStateOf(0)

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

        setContent {
            MaterialTheme(colorScheme = darkColorScheme(primary = Color(0xFF3B82F6))) {
                Surface(modifier = Modifier.fillMaxSize(), color = Color(0xFF121216)) {
                    val tick = refreshTick.intValue
                    CompanionScreen(
                        permTick = tick,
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
                        onPairPin = { pin ->
                            PhoneLinkService.pairWithPin(this, pin) { _, msg ->
                                runOnUiThread {
                                    Toast.makeText(this, msg, Toast.LENGTH_SHORT).show()
                                    refreshTick.intValue++
                                }
                            }
                        },
                        onUnpair = {
                            PairStore.clear(this)
                            PhoneLinkService.status.value = PhoneLinkService.status.value.copy(paired = false, connected = false, lastAction = "Unpaired — enter PIN from PC")
                            refreshTick.intValue++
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
    checkPerm: (String) -> Boolean,
    notifAccessGranted: () -> Boolean,
    onRequestPermissions: () -> Unit,
    onOpenAppInfo: () -> Unit,
    onOpenNotifAccess: () -> Unit,
    onRestartService: () -> Unit,
    onPairPin: (String) -> Unit,
    onUnpair: () -> Unit,
    onSendClipboardToPc: () -> Unit,
    isPaired: () -> Boolean,
    runAtStartup: () -> Boolean,
    onToggleRunAtStartup: (Boolean) -> Unit,
) {
    val _t = permTick
    val st by PhoneLinkService.status.collectAsState()
    var manualIp by remember { mutableStateOf(PhoneLinkService.manualPcIp) }
    var pinInput by remember { mutableStateOf("") }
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
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                        OutlinedTextField(
                            value = pinInput,
                            onValueChange = { if (it.length <= 6) pinInput = it.filter { c -> c.isDigit() } },
                            label = { Text("6-digit PIN from PC") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                        Button(
                            onClick = { onPairPin(pinInput) },
                            enabled = pinInput.length == 6,
                        ) {
                            Text("Pair")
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
