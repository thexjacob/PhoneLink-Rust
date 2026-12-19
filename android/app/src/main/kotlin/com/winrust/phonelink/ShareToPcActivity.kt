package com.winrust.phonelink

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

class ShareToPcActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (intent?.action != Intent.ACTION_SEND) {
            finish()
            return
        }

        val streamUri: Uri? = if (Build.VERSION.SDK_INT >= 33) {
            intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(Intent.EXTRA_STREAM)
        }

        val sharedText = intent.getStringExtra(Intent.EXTRA_TEXT)?.trim().orEmpty()
        var title = "Send to PC?"
        var preview = ""
        var onConfirm: (() -> Unit)? = null

        when {
            streamUri != null -> {
                val scheme = streamUri.scheme?.lowercase().orEmpty()
                val auth = streamUri.authority?.lowercase().orEmpty()
                if (scheme != "content" || auth.contains(packageName)) {
                    Toast.makeText(this, "Blocked unsafe file URI", Toast.LENGTH_SHORT).show()
                    finish()
                    return
                }
                var fname = "shared file"
                try {
                    contentResolver.query(streamUri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cur ->
                        if (cur.moveToFirst()) cur.getString(0)?.takeIf { it.isNotBlank() }?.let { fname = it }
                    }
                } catch (_: Throwable) {}
                title = "Send File to PC?"
                preview = fname
                onConfirm = {
                    Toast.makeText(this, "Sending $fname to PC...", Toast.LENGTH_SHORT).show()
                    PhoneLinkService.shareFileToPc(this, streamUri) { _, msg ->
                        runOnUiThread {
                            Toast.makeText(applicationContext, msg, Toast.LENGTH_SHORT).show()
                            finish()
                        }
                    }
                }
            }
            sharedText.isNotEmpty() -> {
                val url = extractUrl(sharedText)
                if (url != null) {
                    title = "Open Link on PC?"
                    preview = url.take(160)
                    onConfirm = {
                        PhoneLinkService.shareUrlToPc(applicationContext, url) { _, msg ->
                            runOnUiThread {
                                Toast.makeText(applicationContext, msg, Toast.LENGTH_SHORT).show()
                                finish()
                            }
                        }
                    }
                } else {
                    title = "Copy Text to PC Clipboard?"
                    preview = sharedText.take(160)
                    onConfirm = {
                        PhoneLinkService.sendClipboardToPc(applicationContext, sharedText) { _, msg ->
                            runOnUiThread {
                                Toast.makeText(applicationContext, msg, Toast.LENGTH_SHORT).show()
                                finish()
                            }
                        }
                    }
                }
            }
            else -> {
                finish()
                return
            }
        }

        val pcHost = PhoneLinkService.status.value.pcHost.ifEmpty { PhoneLinkService.activePcIp().ifEmpty { "Paired PC" } }
        setContent {
            MaterialTheme(colorScheme = darkColorScheme(primary = Color(0xFF3B82F6))) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(Color(0x99000000))
                        .padding(24.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Card(
                        colors = CardDefaults.cardColors(containerColor = Color(0xFF1E1E24)),
                        shape = RoundedCornerShape(16.dp),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                            Text(title, color = Color.White, fontSize = 18.sp, fontWeight = FontWeight.Bold)
                            Text("Target: $pcHost", color = Color(0xFF60A5FA), fontSize = 12.sp)
                            Text(preview, color = Color(0xFFD1D5DB), fontSize = 13.sp)
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.End),
                            ) {
                                OutlinedButton(onClick = { finish() }) {
                                    Text("Cancel", color = Color.White)
                                }
                                Button(onClick = { onConfirm?.invoke() }) {
                                    Text("Send")
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    private fun extractUrl(text: String): String? {
        val regex = Regex("""https?://\S+""")
        return regex.find(text)?.value?.trimEnd('.', ',', ')', ']', '"', '\'')
    }
}
