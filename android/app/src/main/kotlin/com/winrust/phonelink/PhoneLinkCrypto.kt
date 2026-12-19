package com.winrust.phonelink

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.math.BigInteger
import java.nio.ByteBuffer
import java.security.KeyFactory
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.SecureRandom
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec
import java.util.concurrent.atomic.AtomicLong
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.KeyGenerator
import javax.crypto.Mac
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

data class SessionKeys(
    val p2c: ByteArray,
    val c2p: ByteArray,
    val beacon: ByteArray,
)

class ReplayWindow {
    private var maxSeq: Long = 0L
    private var bitmap: Long = 0L

    @Synchronized
    fun reset() {
        maxSeq = 0L
        bitmap = 0L
    }

    @Synchronized
    fun checkAndRecord(seq: Long): Boolean {
        if (seq <= 0L) return false
        if (seq > maxSeq) {
            val diff = seq - maxSeq
            bitmap = if (diff >= 64L) 1L else (bitmap shl diff.toInt()) or 1L
            maxSeq = seq
            return true
        }
        val diff = maxSeq - seq
        if (diff >= 64L) return false
        val bit = 1L shl diff.toInt()
        if ((bitmap and bit) != 0L) return false
        bitmap = bitmap or bit
        return true
    }
}

object PhoneLinkCrypto {
    private val rng = SecureRandom()

    fun hexEncode(bytes: ByteArray): String {
        val sb = StringBuilder(bytes.size * 2)
        for (b in bytes) {
            sb.append(String.format("%02x", b.toInt() and 0xFF))
        }
        return sb.toString()
    }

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

    fun constantTimeEq(a: ByteArray, b: ByteArray): Boolean {
        if (a.size != b.size) return false
        var diff = 0
        for (i in a.indices) {
            diff = diff or (a[i].toInt() xor b[i].toInt())
        }
        return diff == 0
    }

    fun sha256(data: ByteArray): ByteArray =
        MessageDigest.getInstance("SHA-256").digest(data)

    fun hmacSha256(key: ByteArray, data: ByteArray): ByteArray {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(key, "HmacSHA256"))
        return mac.doFinal(data)
    }

    fun hkdfSha25632(salt: ByteArray, ikm: ByteArray, info: ByteArray): ByteArray {
        val prk = hmacSha256(salt, ikm)
        val expand = ByteArray(info.size + 1)
        System.arraycopy(info, 0, expand, 0, info.size)
        expand[info.size] = 0x01
        return hmacSha256(prk, expand)
    }

    fun computeSas(shared: ByteArray, phonePub65: ByteArray, pcPub65: ByteArray): String {
        val info = phonePub65 + pcPub65
        val h = hkdfSha25632("phonelink-sas-v2".toByteArray(Charsets.UTF_8), shared, info)
        val n = (((h[0].toInt() and 0xFF).toLong() shl 24) or
            ((h[1].toInt() and 0xFF).toLong() shl 16) or
            ((h[2].toInt() and 0xFF).toLong() shl 8) or
            (h[3].toInt() and 0xFF).toLong()) % 1_000_000L
        return String.format("%06d", n)
    }

    fun deriveSessionKeys(masterKey: ByteArray): SessionKeys {
        val salt = "phonelink-v2-keys".toByteArray(Charsets.UTF_8)
        return SessionKeys(
            p2c = hkdfSha25632(salt, masterKey, "phone->pc".toByteArray(Charsets.UTF_8)),
            c2p = hkdfSha25632(salt, masterKey, "pc->phone".toByteArray(Charsets.UTF_8)),
            beacon = hkdfSha25632(salt, masterKey, "beacon".toByteArray(Charsets.UTF_8)),
        )
    }

    private fun bigIntToFixed32(v: BigInteger): ByteArray {
        val raw = v.toByteArray()
        val out = ByteArray(32)
        if (raw.size == 32) {
            System.arraycopy(raw, 0, out, 0, 32)
        } else if (raw.size > 32) {
            System.arraycopy(raw, raw.size - 32, out, 0, 32)
        } else {
            System.arraycopy(raw, 0, out, 32 - raw.size, raw.size)
        }
        return out
    }

    fun generateEcdhP256(): Pair<KeyPair, ByteArray> {
        val kpg = KeyPairGenerator.getInstance("EC")
        kpg.initialize(ECGenParameterSpec("secp256r1"), rng)
        val kp = kpg.generateKeyPair()
        val pub = kp.public as ECPublicKey
        val pub65 = ByteArray(65)
        pub65[0] = 0x04
        System.arraycopy(bigIntToFixed32(pub.w.affineX), 0, pub65, 1, 32)
        System.arraycopy(bigIntToFixed32(pub.w.affineY), 0, pub65, 33, 32)
        return kp to pub65
    }

    fun ecdhP256Agree(ourPriv: PrivateKey, ourPub: ECPublicKey, peerPub65: ByteArray): ByteArray? {
        if (peerPub65.size != 65 || peerPub65[0] != 0x04.toByte()) return null
        return try {
            val x = BigInteger(1, peerPub65.copyOfRange(1, 33))
            val y = BigInteger(1, peerPub65.copyOfRange(33, 65))
            val spec = ECPublicKeySpec(ECPoint(x, y), ourPub.params)
            val peerKey = KeyFactory.getInstance("EC").generatePublic(spec)
            val ka = KeyAgreement.getInstance("ECDH")
            ka.init(ourPriv)
            ka.doPhase(peerKey, true)
            val secret = ka.generateSecret()
            if (secret.size == 32) secret else bigIntToFixed32(BigInteger(1, secret))
        } catch (_: Throwable) {
            null
        }
    }

    /** Wire format v2: [8-byte BE seq] || [12-byte nonce] || [ciphertext] || [16-byte GCM tag] */
    fun encryptV2(key: ByteArray, seq: Long, direction: String, endpoint: String, plaintext: ByteArray): ByteArray {
        val nonce = ByteArray(12)
        rng.nextBytes(nonce)
        val aad = "$direction|$endpoint|$seq".toByteArray(Charsets.UTF_8)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))
        cipher.updateAAD(aad)
        val ctAndTag = cipher.doFinal(plaintext)
        val out = ByteArray(8 + 12 + ctAndTag.size)
        ByteBuffer.wrap(out, 0, 8).putLong(seq)
        System.arraycopy(nonce, 0, out, 8, 12)
        System.arraycopy(ctAndTag, 0, out, 20, ctAndTag.size)
        return out
    }

    fun decryptV2(key: ByteArray, direction: String, endpoint: String, wire: ByteArray): Pair<Long, ByteArray>? =
        decryptV2WithAad(key, wire) { seq -> "$direction|$endpoint|$seq".toByteArray(Charsets.UTF_8) }

    fun decryptV2WithAad(key: ByteArray, wire: ByteArray, aadForSeq: (Long) -> ByteArray): Pair<Long, ByteArray>? {
        if (wire.size < 36) return null
        return try {
            val seq = ByteBuffer.wrap(wire, 0, 8).long
            if (seq <= 0L) return null
            val nonce = wire.copyOfRange(8, 20)
            val ctAndTag = wire.copyOfRange(20, wire.size)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))
            cipher.updateAAD(aadForSeq(seq))
            seq to cipher.doFinal(ctAndTag)
        } catch (_: Throwable) {
            null
        }
    }

    fun isPrivateIpv4(ip: String): Boolean {
        val parts = ip.trim().split('.')
        if (parts.size != 4) return false
        val nums = parts.map { it.toIntOrNull() ?: return false }
        if (nums.any { it < 0 || it > 255 }) return false
        return when {
            nums[0] == 10 -> true
            nums[0] == 172 && nums[1] in 16..31 -> true
            nums[0] == 192 && nums[1] == 168 -> true
            else -> false
        }
    }
}

object PairStore {
    private const val PREF = "phonelink_pair"
    private const val K_ID = "pc_id"
    private const val K_KEY_ENC = "pc_key_ks"
    private const val K_VER = "pair_ver"
    private const val K_STARTUP = "run_at_startup"
    private const val KS_ALIAS = "phonelink_master_wrap_v2"

    // Seed once at process startup from (unix_secs << 20), then strictly +1 per packet
    private val p2cSeq = AtomicLong(((System.currentTimeMillis() / 1000L) shl 20).coerceAtLeast(1L))
    private val camSeq = AtomicLong(((System.currentTimeMillis() / 1000L) shl 20).coerceAtLeast(1L))
    private val c2pReplay = ReplayWindow()

    @Volatile private var cachedMasterKey: ByteArray? = null

    fun nextP2cSeq(): Long = p2cSeq.getAndIncrement()
    fun nextCamSeq(): Long = camSeq.getAndIncrement()
    fun checkC2pSeq(seq: Long): Boolean = c2pReplay.checkAndRecord(seq)

    private fun getOrCreateKeystoreWrapKey(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(KS_ALIAS, null) as? SecretKey)?.let { return it }
        val kg = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        val spec = KeyGenParameterSpec.Builder(
            KS_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        kg.init(spec)
        return kg.generateKey()
    }

    private fun wrapWithKeystore(plain: ByteArray): String? = try {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, getOrCreateKeystoreWrapKey())
        val iv = cipher.iv
        val ct = cipher.doFinal(plain)
        val blob = ByteArray(1 + iv.size + ct.size)
        blob[0] = iv.size.toByte()
        System.arraycopy(iv, 0, blob, 1, iv.size)
        System.arraycopy(ct, 0, blob, 1 + iv.size, ct.size)
        Base64.encodeToString(blob, Base64.NO_WRAP)
    } catch (_: Throwable) {
        null
    }

    private fun unwrapWithKeystore(b64: String): ByteArray? = try {
        val blob = Base64.decode(b64, Base64.NO_WRAP)
        if (blob.size < 14) null
        else {
            val ivLen = blob[0].toInt() and 0xFF
            if (ivLen < 12 || blob.size < 1 + ivLen + 16) null
            else {
                val iv = blob.copyOfRange(1, 1 + ivLen)
                val ct = blob.copyOfRange(1 + ivLen, blob.size)
                val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                cipher.init(Cipher.DECRYPT_MODE, getOrCreateKeystoreWrapKey(), GCMParameterSpec(128, iv))
                cipher.doFinal(ct)
            }
        }
    } catch (_: Throwable) {
        null
    }

    fun runAtStartup(ctx: Context): Boolean =
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE).getBoolean(K_STARTUP, true)

    fun setRunAtStartup(ctx: Context, enabled: Boolean) {
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)
            .edit()
            .putBoolean(K_STARTUP, enabled)
            .apply()
    }

    fun pcId(ctx: Context): String {
        val prefs = ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)
        if (prefs.getInt(K_VER, 1) < 3) return ""
        return prefs.getString(K_ID, "").orEmpty()
    }

    fun keyBytes(ctx: Context): ByteArray? {
        cachedMasterKey?.let { return it }
        val prefs = ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)
        if (prefs.getInt(K_VER, 1) < 3) return null
        val enc = prefs.getString(K_KEY_ENC, "").orEmpty()
        if (enc.isEmpty()) return null
        val b = unwrapWithKeystore(enc) ?: return null
        if (b.size != 32) return null
        cachedMasterKey = b
        return b
    }

    fun sessionKeys(ctx: Context): SessionKeys? =
        keyBytes(ctx)?.let { PhoneLinkCrypto.deriveSessionKeys(it) }

    fun isPaired(ctx: Context): Boolean = pcId(ctx).isNotEmpty() && keyBytes(ctx) != null

    fun save(ctx: Context, id: String, masterKey: ByteArray) {
        c2pReplay.reset()
        val wrapped = wrapWithKeystore(masterKey) ?: return
        cachedMasterKey = masterKey.copyOf()
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE)
            .edit()
            .remove("pc_key")
            .putInt(K_VER, 3)
            .putString(K_ID, id.trim())
            .putString(K_KEY_ENC, wrapped)
            .apply()
    }

    fun clear(ctx: Context) {
        c2pReplay.reset()
        cachedMasterKey = null
        ctx.getSharedPreferences(PREF, Context.MODE_PRIVATE).edit().clear().apply()
    }
}
