use std::ffi::c_void;
use std::fs;
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::ptr;

const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
const BCRYPT_ALG_HANDLE_HMAC_FLAG: u32 = 0x0000_0008;
const BCRYPT_AUTH_MODE_INFO_VERSION: u32 = 1;
const BCRYPT_ECDH_PUBLIC_P256_MAGIC: u32 = 0x314B_4345; // "ECK1"
const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x01;

#[repr(C)]
struct BcryptAuthenticatedCipherModeInfo {
    cb_size: u32,
    dw_info_version: u32,
    pb_nonce: *mut u8,
    cb_nonce: u32,
    pb_auth_data: *mut u8,
    cb_auth_data: u32,
    pb_tag: *mut u8,
    cb_tag: u32,
    pb_mac_context: *mut u8,
    cb_mac_context: u32,
    cb_aad: u32,
    cb_data: u64,
    dw_flags: u32,
}

#[repr(C)]
struct DataBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptGenRandom(h_alg: *mut c_void, pb_buf: *mut u8, cb_buf: u32, dw_flags: u32) -> i32;
    fn BCryptOpenAlgorithmProvider(ph_alg: *mut *mut c_void, psz_alg_id: *const u16, psz_impl: *const u16, dw_flags: u32) -> i32;
    fn BCryptCloseAlgorithmProvider(h_alg: *mut c_void, dw_flags: u32) -> i32;
    fn BCryptSetProperty(h_obj: *mut c_void, psz_prop: *const u16, pb_input: *const u8, cb_input: u32, dw_flags: u32) -> i32;
    fn BCryptGenerateSymmetricKey(
        h_alg: *mut c_void,
        ph_key: *mut *mut c_void,
        pb_key_obj: *mut u8,
        cb_key_obj: u32,
        pb_secret: *const u8,
        cb_secret: u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptDestroyKey(h_key: *mut c_void) -> i32;
    fn BCryptEncrypt(
        h_key: *mut c_void,
        pb_input: *const u8,
        cb_input: u32,
        p_padding_info: *mut c_void,
        pb_iv: *mut u8,
        cb_iv: u32,
        pb_output: *mut u8,
        cb_output: u32,
        pcb_result: *mut u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptDecrypt(
        h_key: *mut c_void,
        pb_input: *const u8,
        cb_input: u32,
        p_padding_info: *mut c_void,
        pb_iv: *mut u8,
        cb_iv: u32,
        pb_output: *mut u8,
        cb_output: u32,
        pcb_result: *mut u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptCreateHash(
        h_alg: *mut c_void,
        ph_hash: *mut *mut c_void,
        pb_hash_obj: *mut u8,
        cb_hash_obj: u32,
        pb_secret: *const u8,
        cb_secret: u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptHashData(h_hash: *mut c_void, pb_input: *const u8, cb_input: u32, dw_flags: u32) -> i32;
    fn BCryptFinishHash(h_hash: *mut c_void, pb_output: *mut u8, cb_output: u32, dw_flags: u32) -> i32;
    fn BCryptDestroyHash(h_hash: *mut c_void) -> i32;
    fn BCryptGenerateKeyPair(h_alg: *mut c_void, ph_key: *mut *mut c_void, dw_length: u32, dw_flags: u32) -> i32;
    fn BCryptFinalizeKeyPair(h_key: *mut c_void, dw_flags: u32) -> i32;
    fn BCryptExportKey(
        h_key: *mut c_void,
        h_export_key: *mut c_void,
        psz_blob_type: *const u16,
        pb_output: *mut u8,
        cb_output: u32,
        pcb_result: *mut u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptImportKeyPair(
        h_alg: *mut c_void,
        h_import_key: *mut c_void,
        psz_blob_type: *const u16,
        ph_key: *mut *mut c_void,
        pb_input: *const u8,
        cb_input: u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptSecretAgreement(
        h_priv_key: *mut c_void,
        h_pub_key: *mut c_void,
        ph_agreed_secret: *mut *mut c_void,
        dw_flags: u32,
    ) -> i32;
    fn BCryptDeriveKey(
        h_shared_secret: *mut c_void,
        pwsz_kdf: *const u16,
        p_parameter_list: *const c_void,
        pb_derived_key: *mut u8,
        cb_derived_key: u32,
        pcb_result: *mut u32,
        dw_flags: u32,
    ) -> i32;
    fn BCryptDestroySecret(h_secret: *mut c_void) -> i32;
}

#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(
        p_data_in: *const DataBlob,
        sz_data_descr: *const u16,
        p_optional_entropy: *const DataBlob,
        pv_reserved: *mut c_void,
        p_prompt_struct: *const c_void,
        dw_flags: u32,
        p_data_out: *mut DataBlob,
    ) -> i32;
    fn CryptUnprotectData(
        p_data_in: *const DataBlob,
        ppsz_data_descr: *mut *mut u16,
        p_optional_entropy: *const DataBlob,
        pv_reserved: *mut c_void,
        p_prompt_struct: *const c_void,
        dw_flags: u32,
        p_data_out: *mut DataBlob,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(hmem: *mut c_void) -> *mut c_void;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn random_bytes(buf: &mut [u8]) {
    unsafe {
        let st = BCryptGenRandom(ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG);
        assert_eq!(st, 0, "BCryptGenRandom failed: {st}");
    }
}

pub fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

pub fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if s.len() % 2 != 0 { return None; }
    let mut out = Vec::with_capacity(s.len() / 2);
    for i in (0..s.len()).step_by(2) {
        out.push(u8::from_str_radix(&s[i..i + 2], 16).ok()?);
    }
    Some(out)
}

pub fn generate_pin() -> String {
    let mut b = [0u8; 4];
    random_bytes(&mut b);
    let n = u32::from_le_bytes(b) % 1_000_000;
    format!("{:06}", n)
}

pub fn constant_time_eq(a: &str, b: &str) -> bool {
    constant_time_eq_bytes(a.as_bytes(), b.as_bytes())
}

pub fn constant_time_eq_bytes(ab: &[u8], bb: &[u8]) -> bool {
    if ab.len() != bb.len() { return false; }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn sha256(data: &[u8]) -> Option<[u8; 32]> {
    unsafe {
        let mut alg: *mut c_void = ptr::null_mut();
        let alg_id = wide("SHA256");
        if BCryptOpenAlgorithmProvider(&mut alg, alg_id.as_ptr(), ptr::null(), 0) != 0 {
            return None;
        }
        let mut hhash: *mut c_void = ptr::null_mut();
        if BCryptCreateHash(alg, &mut hhash, ptr::null_mut(), 0, ptr::null(), 0, 0) != 0 {
            BCryptCloseAlgorithmProvider(alg, 0);
            return None;
        }
        let data_ptr = if data.is_empty() { ptr::null() } else { data.as_ptr() };
        let st1 = BCryptHashData(hhash, data_ptr, data.len() as u32, 0);
        let mut out = [0u8; 32];
        let st2 = if st1 == 0 {
            BCryptFinishHash(hhash, out.as_mut_ptr(), 32, 0)
        } else {
            st1
        };
        BCryptDestroyHash(hhash);
        BCryptCloseAlgorithmProvider(alg, 0);
        if st2 == 0 { Some(out) } else { None }
    }
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> Option<[u8; 32]> {
    unsafe {
        let mut alg: *mut c_void = ptr::null_mut();
        let alg_id = wide("SHA256");
        if BCryptOpenAlgorithmProvider(&mut alg, alg_id.as_ptr(), ptr::null(), BCRYPT_ALG_HANDLE_HMAC_FLAG) != 0 {
            return None;
        }
        let mut hhash: *mut c_void = ptr::null_mut();
        let key_ptr = if key.is_empty() { ptr::null() } else { key.as_ptr() };
        if BCryptCreateHash(alg, &mut hhash, ptr::null_mut(), 0, key_ptr, key.len() as u32, 0) != 0 {
            BCryptCloseAlgorithmProvider(alg, 0);
            return None;
        }
        let data_ptr = if data.is_empty() { ptr::null() } else { data.as_ptr() };
        let st1 = BCryptHashData(hhash, data_ptr, data.len() as u32, 0);
        let mut out = [0u8; 32];
        let st2 = if st1 == 0 {
            BCryptFinishHash(hhash, out.as_mut_ptr(), 32, 0)
        } else {
            st1
        };
        BCryptDestroyHash(hhash);
        BCryptCloseAlgorithmProvider(alg, 0);
        if st2 == 0 { Some(out) } else { None }
    }
}

/// RFC 5869 HKDF-SHA256 producing 32 bytes (single expand block).
pub fn hkdf_sha256_32(salt: &[u8], ikm: &[u8], info: &[u8]) -> Option<[u8; 32]> {
    let prk = hmac_sha256(salt, ikm)?;
    let mut expand_in = Vec::with_capacity(info.len() + 1);
    expand_in.extend_from_slice(info);
    expand_in.push(0x01);
    hmac_sha256(&prk, &expand_in)
}

#[derive(Clone, Debug)]
pub struct SessionKeys {
    pub p2c: [u8; 32],
    pub c2p: [u8; 32],
    pub beacon: [u8; 32],
}

impl SessionKeys {
    pub fn derive(master_key: &[u8; 32]) -> Self {
        let salt = b"phonelink-v2-keys";
        Self {
            p2c: hkdf_sha256_32(salt, master_key, b"phone->pc").expect("BCrypt HKDF-SHA256 p2c failed"),
            c2p: hkdf_sha256_32(salt, master_key, b"pc->phone").expect("BCrypt HKDF-SHA256 c2p failed"),
            beacon: hkdf_sha256_32(salt, master_key, b"beacon").expect("BCrypt HKDF-SHA256 beacon failed"),
        }
    }
}

/// Pre-generated ephemeral ECDH P-256 keypair (exportable/Send/Clone via BCrypt ECCPRIVATEBLOB).
#[derive(Clone, Debug)]
pub struct EcdhKeyPair {
    priv_blob: Vec<u8>,
    pub pub65: [u8; 65],
    pub fp_hex: String,
}

impl EcdhKeyPair {
    pub fn generate() -> Option<Self> {
        unsafe {
            let mut alg: *mut c_void = ptr::null_mut();
            let alg_id = wide("ECDH_P256");
            if BCryptOpenAlgorithmProvider(&mut alg, alg_id.as_ptr(), ptr::null(), 0) != 0 {
                return None;
            }
            let mut h_priv: *mut c_void = ptr::null_mut();
            if BCryptGenerateKeyPair(alg, &mut h_priv, 256, 0) != 0 {
                BCryptCloseAlgorithmProvider(alg, 0);
                return None;
            }
            if BCryptFinalizeKeyPair(h_priv, 0) != 0 {
                BCryptDestroyKey(h_priv);
                BCryptCloseAlgorithmProvider(alg, 0);
                return None;
            }

            // Export ECCPRIVATEBLOB (8-byte header + 32B X + 32B Y + 32B d = 104 bytes)
            let priv_type = wide("ECCPRIVATEBLOB");
            let mut priv_len = 0u32;
            let _ = BCryptExportKey(h_priv, ptr::null_mut(), priv_type.as_ptr(), ptr::null_mut(), 0, &mut priv_len, 0);
            if priv_len < 72 || priv_len > 256 {
                BCryptDestroyKey(h_priv);
                BCryptCloseAlgorithmProvider(alg, 0);
                return None;
            }
            let mut priv_blob = vec![0u8; priv_len as usize];
            let mut written = 0u32;
            let st_priv = BCryptExportKey(h_priv, ptr::null_mut(), priv_type.as_ptr(), priv_blob.as_mut_ptr(), priv_len, &mut written, 0);

            let pub_type = wide("ECCPUBLICBLOB");
            let mut pub_blob = [0u8; 72];
            let mut pub_len = 0u32;
            let st_pub = BCryptExportKey(h_priv, ptr::null_mut(), pub_type.as_ptr(), pub_blob.as_mut_ptr(), 72, &mut pub_len, 0);

            BCryptDestroyKey(h_priv);
            BCryptCloseAlgorithmProvider(alg, 0);

            if st_priv != 0 || st_pub != 0 || pub_len != 72 {
                return None;
            }
            priv_blob.truncate(written as usize);
            let mut pub65 = [0u8; 65];
            pub65[0] = 0x04;
            pub65[1..65].copy_from_slice(&pub_blob[8..72]);
            let hash = sha256(&pub65)?;
            let fp_hex = hex_encode(&hash[..16]); // 128-bit fingerprint (32 hex chars)
            Some(Self { priv_blob, pub65, fp_hex })
        }
    }

    pub fn agree(&self, peer_pub65: &[u8]) -> Option<[u8; 32]> {
        if peer_pub65.len() != 65 || peer_pub65[0] != 0x04 {
            return None;
        }
        unsafe {
            let mut alg: *mut c_void = ptr::null_mut();
            let alg_id = wide("ECDH_P256");
            if BCryptOpenAlgorithmProvider(&mut alg, alg_id.as_ptr(), ptr::null(), 0) != 0 {
                return None;
            }
            let priv_type = wide("ECCPRIVATEBLOB");
            let mut h_priv: *mut c_void = ptr::null_mut();
            if BCryptImportKeyPair(alg, ptr::null_mut(), priv_type.as_ptr(), &mut h_priv, self.priv_blob.as_ptr(), self.priv_blob.len() as u32, 0) != 0 {
                BCryptCloseAlgorithmProvider(alg, 0);
                return None;
            }

            let pub_type = wide("ECCPUBLICBLOB");
            let mut peer_blob = [0u8; 72];
            peer_blob[0..4].copy_from_slice(&BCRYPT_ECDH_PUBLIC_P256_MAGIC.to_le_bytes());
            peer_blob[4..8].copy_from_slice(&32u32.to_le_bytes());
            peer_blob[8..72].copy_from_slice(&peer_pub65[1..65]);
            let mut h_peer: *mut c_void = ptr::null_mut();
            if BCryptImportKeyPair(alg, ptr::null_mut(), pub_type.as_ptr(), &mut h_peer, peer_blob.as_ptr(), 72, 0) != 0 {
                BCryptDestroyKey(h_priv);
                BCryptCloseAlgorithmProvider(alg, 0);
                return None;
            }

            let mut h_secret: *mut c_void = ptr::null_mut();
            let st_agree = BCryptSecretAgreement(h_priv, h_peer, &mut h_secret, 0);
            let mut shared_le = [0u8; 32];
            let mut derived_len = 0u32;
            let kdf_raw = wide("TRUNCATE");
            let st_derive = if st_agree == 0 {
                BCryptDeriveKey(h_secret, kdf_raw.as_ptr(), ptr::null(), shared_le.as_mut_ptr(), 32, &mut derived_len, 0)
            } else {
                st_agree
            };
            if !h_secret.is_null() { BCryptDestroySecret(h_secret); }
            BCryptDestroyKey(h_peer);
            BCryptDestroyKey(h_priv);
            BCryptCloseAlgorithmProvider(alg, 0);

            if st_derive != 0 || derived_len != 32 {
                return None;
            }
            shared_le.reverse();
            Some(shared_le)
        }
    }
}

/// Computes a 6-digit Short Authentication String (SAS) from an ECDH shared secret and both public keys.
pub fn compute_sas(shared: &[u8; 32], phone_pub65: &[u8], pc_pub65: &[u8]) -> Option<String> {
    let mut info = Vec::with_capacity(130);
    info.extend_from_slice(phone_pub65);
    info.extend_from_slice(pc_pub65);
    let h = hkdf_sha256_32(b"phonelink-sas-v2", shared, &info)?;
    let n = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 1_000_000;
    Some(format!("{:06}", n))
}

/// 64-slot sliding replay window (WireGuard / IPsec style) to reject replayed
/// sequence numbers while allowing brief out-of-order delivery across concurrent threads.
#[derive(Clone, Debug, Default)]
pub struct ReplayWindow {
    max_seq: u64,
    bitmap: u64,
}

impl ReplayWindow {
    pub fn reset(&mut self) {
        self.max_seq = 0;
        self.bitmap = 0;
    }

    pub fn check_and_record(&mut self, seq: u64) -> bool {
        if seq == 0 {
            return false;
        }
        if seq > self.max_seq {
            let diff = seq - self.max_seq;
            if diff >= 64 {
                self.bitmap = 1;
            } else {
                self.bitmap = (self.bitmap << diff) | 1;
            }
            self.max_seq = seq;
            true
        } else {
            let diff = self.max_seq - seq;
            if diff >= 64 {
                return false;
            }
            let bit = 1u64 << diff;
            if (self.bitmap & bit) != 0 {
                return false;
            }
            self.bitmap |= bit;
            true
        }
    }
}

fn dpapi_protect(plain: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let mut in_blob = DataBlob {
            cb_data: plain.len() as u32,
            pb_data: plain.as_ptr() as *mut u8,
        };
        let mut out_blob: DataBlob = zeroed();
        let desc = wide("PhoneLinkRustKey");
        let ok = CryptProtectData(
            &mut in_blob,
            desc.as_ptr(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        if ok == 0 || out_blob.pb_data.is_null() {
            return None;
        }
        let slice = std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec();
        LocalFree(out_blob.pb_data as *mut c_void);
        Some(slice)
    }
}

fn dpapi_unprotect(cipher: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let mut in_blob = DataBlob {
            cb_data: cipher.len() as u32,
            pb_data: cipher.as_ptr() as *mut u8,
        };
        let mut out_blob: DataBlob = zeroed();
        let ok = CryptUnprotectData(
            &mut in_blob,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        if ok == 0 || out_blob.pb_data.is_null() {
            return None;
        }
        let slice = std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec();
        LocalFree(out_blob.pb_data as *mut c_void);
        Some(slice)
    }
}

fn config_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
    let dir = base.join(r"Programs\PhoneLink Rust");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Loads or creates the per-user DPAPI-protected local IPC bearer token (32 random bytes hex).
pub fn load_or_create_local_token() -> String {
    let path = config_dir().join("local.token");
    if let Ok(raw) = fs::read(&path) {
        if let Some(plain) = dpapi_unprotect(&raw) {
            if let Ok(tok) = String::from_utf8(plain) {
                let t = tok.trim().to_string();
                if t.len() == 64 {
                    return t;
                }
            }
        }
    }
    let mut b = [0u8; 32];
    random_bytes(&mut b);
    let tok = hex_encode(&b);
    if let Some(enc) = dpapi_protect(tok.as_bytes()) {
        let _ = fs::write(&path, enc);
    }
    tok
}

#[derive(Clone, Debug)]
pub struct PairConfig {
    pub pc_id: String,
    pub key: [u8; 32],
    pub paired: bool,
}

impl PairConfig {
    fn key_path() -> PathBuf {
        config_dir().join("pair.key")
    }

    fn parse_text(txt: &str) -> Option<Self> {
        let (mut id, mut key_hex, mut paired, mut v2) = (String::new(), String::new(), false, false);
        for line in txt.lines() {
            if let Some(v) = line.strip_prefix("id=") { id = v.trim().to_string(); }
            else if let Some(v) = line.strip_prefix("key=") { key_hex = v.trim().to_string(); }
            else if let Some(v) = line.strip_prefix("paired=") { paired = v.trim() == "1"; }
            else if let Some(v) = line.strip_prefix("v=") { v2 = v.trim() == "2"; }
        }
        if id.len() >= 8 {
            if let Some(kb) = hex_decode(&key_hex) {
                if kb.len() == 32 {
                    let mut key = [0u8; 32];
                    key.copy_from_slice(&kb);
                    // Force clean v2 re-pair if migrating from legacy v1 plaintext key
                    return Some(Self { pc_id: id, key, paired: paired && v2 });
                }
            }
        }
        None
    }

    pub fn load_or_create() -> Self {
        let path = Self::key_path();
        if let Ok(raw) = fs::read(&path) {
            // Try DPAPI-protected format first
            if let Some(plain) = dpapi_unprotect(&raw) {
                if let Ok(txt) = String::from_utf8(plain) {
                    if let Some(cfg) = Self::parse_text(&txt) {
                        return cfg;
                    }
                }
            }
            // Migrate legacy plaintext pair.key to DPAPI (requiring fresh v2 pairing)
            if let Ok(txt) = String::from_utf8(raw) {
                if let Some(mut cfg) = Self::parse_text(&txt) {
                    cfg.paired = false;
                    cfg.save();
                    return cfg;
                }
            }
        }
        let mut id_bytes = [0u8; 8];
        let mut key = [0u8; 32];
        random_bytes(&mut id_bytes);
        random_bytes(&mut key);
        let cfg = Self { pc_id: hex_encode(&id_bytes), key, paired: false };
        cfg.save();
        cfg
    }

    pub fn save(&self) {
        let txt = format!(
            "v=2\nid={}\nkey={}\npaired={}\n",
            self.pc_id,
            hex_encode(&self.key),
            if self.paired { 1 } else { 0 }
        );
        if let Some(enc) = dpapi_protect(txt.as_bytes()) {
            let _ = fs::write(Self::key_path(), enc);
        }
    }

    pub fn unpair_and_rotate(&mut self) {
        random_bytes(&mut self.key);
        self.paired = false;
        self.save();
    }
}

/// Encrypts `plaintext` with AES-256-GCM + AAD (`direction|endpoint|seq`).
/// Output wire format: `[8-byte BE seq] || [12-byte nonce] || [ciphertext] || [16-byte GCM tag]`.
pub fn aes_gcm_encrypt_v2(key: &[u8; 32], seq: u64, direction: &str, endpoint: &str, plaintext: &[u8]) -> Option<Vec<u8>> {
    let aad_str = format!("{direction}|{endpoint}|{seq}");
    aes_gcm_encrypt_v2_aad(key, seq, aad_str.as_bytes(), plaintext)
}

pub fn aes_gcm_encrypt_v2_aad(key: &[u8; 32], seq: u64, aad: &[u8], plaintext: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let mut alg: *mut c_void = ptr::null_mut();
        let alg_id = wide("AES");
        if BCryptOpenAlgorithmProvider(&mut alg, alg_id.as_ptr(), ptr::null(), 0) != 0 {
            return None;
        }
        let prop_name = wide("ChainingMode");
        let prop_val = wide("ChainingModeGCM");
        let prop_bytes = std::slice::from_raw_parts(prop_val.as_ptr() as *const u8, prop_val.len() * 2);
        if BCryptSetProperty(alg, prop_name.as_ptr(), prop_bytes.as_ptr(), prop_bytes.len() as u32, 0) != 0 {
            BCryptCloseAlgorithmProvider(alg, 0);
            return None;
        }
        let mut hkey: *mut c_void = ptr::null_mut();
        if BCryptGenerateSymmetricKey(alg, &mut hkey, ptr::null_mut(), 0, key.as_ptr(), key.len() as u32, 0) != 0 {
            BCryptCloseAlgorithmProvider(alg, 0);
            return None;
        }

        let mut nonce = [0u8; 12];
        random_bytes(&mut nonce);
        let mut tag = [0u8; 16];
        let mut ciphertext = vec![0u8; plaintext.len()];
        let mut info: BcryptAuthenticatedCipherModeInfo = zeroed();
        info.cb_size = size_of::<BcryptAuthenticatedCipherModeInfo>() as u32;
        info.dw_info_version = BCRYPT_AUTH_MODE_INFO_VERSION;
        info.pb_nonce = nonce.as_mut_ptr();
        info.cb_nonce = nonce.len() as u32;
        info.pb_auth_data = aad.as_ptr() as *mut u8;
        info.cb_auth_data = aad.len() as u32;
        info.pb_tag = tag.as_mut_ptr();
        info.cb_tag = tag.len() as u32;

        let mut out_len = 0u32;
        let in_ptr = if plaintext.is_empty() { ptr::null() } else { plaintext.as_ptr() };
        let out_ptr = if ciphertext.is_empty() { ptr::null_mut() } else { ciphertext.as_mut_ptr() };
        let st = BCryptEncrypt(
            hkey,
            in_ptr,
            plaintext.len() as u32,
            &mut info as *mut _ as *mut c_void,
            ptr::null_mut(),
            0,
            out_ptr,
            ciphertext.len() as u32,
            &mut out_len,
            0,
        );
        BCryptDestroyKey(hkey);
        BCryptCloseAlgorithmProvider(alg, 0);
        if st != 0 {
            return None;
        }

        let mut wire = Vec::with_capacity(8 + 12 + out_len as usize + 16);
        wire.extend_from_slice(&seq.to_be_bytes());
        wire.extend_from_slice(&nonce);
        wire.extend_from_slice(&ciphertext[..out_len as usize]);
        wire.extend_from_slice(&tag);
        Some(wire)
    }
}

/// Decrypts `[8-byte BE seq] || [12-byte nonce] || [ciphertext] || [16-byte GCM tag]`
/// with AES-256-GCM + AAD (`direction|endpoint|seq`).
/// Returns `Some((seq, plaintext))` if authentication succeeds.
pub fn aes_gcm_decrypt_v2(key: &[u8; 32], direction: &str, endpoint: &str, wire: &[u8]) -> Option<(u64, Vec<u8>)> {
    if wire.len() < 36 {
        return None;
    }
    let mut seq_bytes = [0u8; 8];
    seq_bytes.copy_from_slice(&wire[..8]);
    let seq = u64::from_be_bytes(seq_bytes);
    if seq == 0 {
        return None;
    }
    let aad_str = format!("{direction}|{endpoint}|{seq}");
    let aad = aad_str.as_bytes();

    unsafe {
        let mut alg: *mut c_void = ptr::null_mut();
        let alg_id = wide("AES");
        if BCryptOpenAlgorithmProvider(&mut alg, alg_id.as_ptr(), ptr::null(), 0) != 0 {
            return None;
        }
        let prop_name = wide("ChainingMode");
        let prop_val = wide("ChainingModeGCM");
        let prop_bytes = std::slice::from_raw_parts(prop_val.as_ptr() as *const u8, prop_val.len() * 2);
        if BCryptSetProperty(alg, prop_name.as_ptr(), prop_bytes.as_ptr(), prop_bytes.len() as u32, 0) != 0 {
            BCryptCloseAlgorithmProvider(alg, 0);
            return None;
        }
        let mut hkey: *mut c_void = ptr::null_mut();
        if BCryptGenerateSymmetricKey(alg, &mut hkey, ptr::null_mut(), 0, key.as_ptr(), key.len() as u32, 0) != 0 {
            BCryptCloseAlgorithmProvider(alg, 0);
            return None;
        }

        let mut nonce = [0u8; 12];
        nonce.copy_from_slice(&wire[8..20]);
        let ct = &wire[20..wire.len() - 16];
        let mut tag = [0u8; 16];
        tag.copy_from_slice(&wire[wire.len() - 16..]);
        let mut plaintext = vec![0u8; ct.len()];

        let mut info: BcryptAuthenticatedCipherModeInfo = zeroed();
        info.cb_size = size_of::<BcryptAuthenticatedCipherModeInfo>() as u32;
        info.dw_info_version = BCRYPT_AUTH_MODE_INFO_VERSION;
        info.pb_nonce = nonce.as_mut_ptr();
        info.cb_nonce = nonce.len() as u32;
        info.pb_auth_data = aad.as_ptr() as *mut u8;
        info.cb_auth_data = aad.len() as u32;
        info.pb_tag = tag.as_mut_ptr();
        info.cb_tag = tag.len() as u32;

        let mut out_len = 0u32;
        let in_ptr = if ct.is_empty() { ptr::null() } else { ct.as_ptr() };
        let out_ptr = if plaintext.is_empty() { ptr::null_mut() } else { plaintext.as_mut_ptr() };
        let st = BCryptDecrypt(
            hkey,
            in_ptr,
            ct.len() as u32,
            &mut info as *mut _ as *mut c_void,
            ptr::null_mut(),
            0,
            out_ptr,
            plaintext.len() as u32,
            &mut out_len,
            0,
        );
        BCryptDestroyKey(hkey);
        BCryptCloseAlgorithmProvider(alg, 0);
        if st != 0 {
            return None;
        }
        plaintext.truncate(out_len as usize);
        Some((seq, plaintext))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hmac_hkdf_and_gcm_v2() {
        // RFC 4231 Test Case 2 for HMAC-SHA256
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?").unwrap();
        assert_eq!(
            hex_encode(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );

        let key = hkdf_sha256_32(b"salt", b"ikm", b"info").unwrap();
        let wire = aes_gcm_encrypt_v2(&key, 42, "p2c", "/sync", b"hello world").unwrap();
        let (seq, plain) = aes_gcm_decrypt_v2(&key, "p2c", "/sync", &wire).unwrap();
        assert_eq!(seq, 42);
        assert_eq!(plain, b"hello world");
        // Wrong direction or wrong endpoint must fail AAD auth!
        assert!(aes_gcm_decrypt_v2(&key, "c2p", "/sync", &wire).is_none());
        assert!(aes_gcm_decrypt_v2(&key, "p2c", "/pc_clip", &wire).is_none());
    }

    #[test]
    fn test_replay_window() {
        let mut rw = ReplayWindow::default();
        assert!(rw.check_and_record(10));
        assert!(!rw.check_and_record(10)); // replay
        assert!(rw.check_and_record(12));
        assert!(rw.check_and_record(11)); // out of order within window
        assert!(!rw.check_and_record(11)); // replay
        assert!(rw.check_and_record(100));
        assert!(!rw.check_and_record(20)); // too old
    }

    #[test]
    fn test_ecdh_p256_vector() {
        let gx = hex_decode("6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296").unwrap();
        let gy = hex_decode("4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5").unwrap();
        let mut g_pub = [0u8; 65];
        g_pub[0] = 0x04;
        g_pub[1..33].copy_from_slice(&gx);
        g_pub[33..65].copy_from_slice(&gy);
        let kp = EcdhKeyPair::generate().expect("EcdhKeyPair::generate failed");
        let sec_a = kp.agree(&g_pub).expect("EcdhKeyPair::agree failed");
        assert_eq!(&sec_a[..], &kp.pub65[1..33]);
        assert_eq!(kp.fp_hex.len(), 32);
    }

    #[test]
    fn test_dpapi_roundtrip() {
        let enc = dpapi_protect(b"secret-key-material").unwrap();
        assert_ne!(enc, b"secret-key-material");
        let dec = dpapi_unprotect(&enc).unwrap();
        assert_eq!(dec, b"secret-key-material");
    }
}
