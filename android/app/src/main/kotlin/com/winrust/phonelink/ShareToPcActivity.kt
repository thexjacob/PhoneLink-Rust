package com.winrust.phonelink

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.widget.Toast

class ShareToPcActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        handleShareIntent(intent)
    }

    private fun handleShareIntent(intent: Intent?) {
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

        when {
            streamUri != null -> {
                Toast.makeText(this, "Sending file to PC...", Toast.LENGTH_SHORT).show()
                PhoneLinkService.shareFileToPc(this, streamUri) { _, msg ->
                    runOnUiThread {
                        Toast.makeText(applicationContext, msg, Toast.LENGTH_SHORT).show()
                        finish()
                    }
                }
            }
            sharedText.isNotEmpty() -> {
                val url = extractUrl(sharedText)
                if (url != null) {
                    PhoneLinkService.shareUrlToPc(applicationContext, url) { _, msg ->
                        runOnUiThread {
                            Toast.makeText(applicationContext, msg, Toast.LENGTH_SHORT).show()
                            finish()
                        }
                    }
                } else {
                    PhoneLinkService.sendClipboardToPc(applicationContext, sharedText) { _, msg ->
                        runOnUiThread {
                            Toast.makeText(applicationContext, msg, Toast.LENGTH_SHORT).show()
                            finish()
                        }
                    }
                }
            }
            else -> {
                Toast.makeText(this, "Nothing to share to PC", Toast.LENGTH_SHORT).show()
                finish()
            }
        }
    }

    private fun extractUrl(text: String): String? {
        val regex = Regex("""https?://\S+""")
        return regex.find(text)?.value?.trimEnd('.', ',', ')', ']', '"', '\'')
    }
}
