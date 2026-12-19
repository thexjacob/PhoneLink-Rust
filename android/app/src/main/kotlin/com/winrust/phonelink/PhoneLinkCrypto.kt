package com.winrust.phonelink

import android.content.Context
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

object PhoneLinkCrypto {
    private val rng = SecureRandom()

    fun hexDecode(hex: String): ByteArray? {
        val s = hex.trim()
        if (s.length % 2 != 0) return null
        val out = ByteArray(s.length / 2)
        for (i in out.indices) {
            val hi = Character.digit(s[i * 2], 16)
            val lo = Character.digit(s[i * 2 + 1], 16)
            if (hi < 0 || lo < 0) return null
            out[i] = ((hi shl 4) or lo).toByte()
        }
        return out
    }

    /** Wire format: [12-byte nonce] || [ciphertext] || [16-byte GCM tag] */
    fun encrypt(key: ByteArray, plaintext: ByteArray): ByteArray {
        val nonce = ByteArray(12)
        rng.nextBytes(nonce)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))
        val ctAndTag = cipher.doFinal(plaintext)
        val out = ByteArray(12 + ctAndTag.size)
        System.arraycopy(nonce, 0, out, 0, 12)
        System.arraycopy(ctAndTag, 0, out, 12, ctAndTag.size)
        return out
    }

    fun decrypt(key: ByteArray, wire: ByteArray): ByteArray? {
        if (wire.size < 28) return null
        return try {
            val nonce = wire.copyOfRange(0, 12)
            val ctAndTag = wire.copyOfRange(12, wire.size)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))
            cipher.doFinal(ctAndTag)
        } catch (_: Throwable) {
            null
        }
    }
}

object PairStore {
    private const val PREF = "phonelink_pair"
    private const val K_ID = "pc_id"
    private const val K_KEY = "pc_key"
    private const val K_STARTUP = "run_at_startup"

    fun runAtStartup(ctx: Context): Boolean =
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE).getBoolean(K_STARTUP, true)

    fun setRunAtStartup(ctx: Context, enabled: Boolean) {
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)
            .edit()
            .putBoolean(K_STARTUP, enabled)
            .apply()
    }

    fun pcId(ctx: Context): String =
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE).getString(K_ID, "").orEmpty()

    fun keyBytes(ctx: Context): ByteArray? {
        val hex = ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE).getString(K_KEY, "").orEmpty()
        val b = PhoneLinkCrypto.hexDecode(hex) ?: return null
        return if (b.size == 32) b else null
    }

    fun isPaired(ctx: Context): Boolean = pcId(ctx).isNotEmpty() && keyBytes(ctx) != null

    fun save(ctx: Context, id: String, keyHex: String) {
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)
            .edit()
            .putString(K_ID, id.trim())
            .putString(K_KEY, keyHex.trim())
            .apply()
    }

    fun clear(ctx: Context) {
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE).edit().clear().apply()
    }
}
