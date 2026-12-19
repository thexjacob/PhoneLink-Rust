use std::ffi::c_void;
use std::fs;
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::ptr;

const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
const BCRYPT_AUTH_MODE_INFO_VERSION: u32 = 1;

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
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn random_bytes(buf: &mut [u8]) {
    unsafe {
        let _ = BCryptGenRandom(ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG);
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
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    if ab.len() != bb.len() { return false; }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Clone, Debug)]
pub struct PairConfig {
    pub pc_id: String,
    pub key: [u8; 32],
    pub paired: bool,
}

impl PairConfig {
    fn key_path() -> PathBuf {
        let base = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
        let dir = base.join(r"Programs\PhoneLink Rust");
        let _ = fs::create_dir_all(&dir);
        dir.join("pair.key")
    }

    pub fn load_or_create() -> Self {
        let path = Self::key_path();
        if let Ok(txt) = fs::read_to_string(&path) {
            let (mut id, mut key_hex, mut paired) = (String::new(), String::new(), false);
            for line in txt.lines() {
                if let Some(v) = line.strip_prefix("id=") { id = v.trim().to_string(); }
                else if let Some(v) = line.strip_prefix("key=") { key_hex = v.trim().to_string(); }
                else if let Some(v) = line.strip_prefix("paired=") { paired = v.trim() == "1"; }
            }
            if id.len() >= 8 {
                if let Some(kb) = hex_decode(&key_hex) {
                    if kb.len() == 32 {
                        let mut key = [0u8; 32];
                        key.copy_from_slice(&kb);
                        return Self { pc_id: id, key, paired };
                    }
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
            "id={}\nkey={}\npaired={}\n",
            self.pc_id,
            hex_encode(&self.key),
            if self.paired { 1 } else { 0 }
        );
        let _ = fs::write(Self::key_path(), txt);
    }
}

/// Encrypts `plaintext` with AES-256-GCM using Windows BCrypt.
/// Output wire format: `[12-byte nonce] || [ciphertext] || [16-byte GCM tag]`.
pub fn aes_gcm_encrypt(key: &[u8; 32], plaintext: &[u8]) -> Option<Vec<u8>> {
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

        let mut wire = Vec::with_capacity(12 + out_len as usize + 16);
        wire.extend_from_slice(&nonce);
        wire.extend_from_slice(&ciphertext[..out_len as usize]);
        wire.extend_from_slice(&tag);
        Some(wire)
    }
}

/// Decrypts `[12-byte nonce] || [ciphertext] || [16-byte GCM tag]` with AES-256-GCM.
/// Returns `None` if authentication fails or data was tampered with.
pub fn aes_gcm_decrypt(key: &[u8; 32], wire: &[u8]) -> Option<Vec<u8>> {
    if wire.len() < 28 {
        return None;
    }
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
        nonce.copy_from_slice(&wire[..12]);
        let ct = &wire[12..wire.len() - 16];
        let mut tag = [0u8; 16];
        tag.copy_from_slice(&wire[wire.len() - 16..]);
        let mut plaintext = vec![0u8; ct.len()];

        let mut info: BcryptAuthenticatedCipherModeInfo = zeroed();
        info.cb_size = size_of::<BcryptAuthenticatedCipherModeInfo>() as u32;
        info.dw_info_version = BCRYPT_AUTH_MODE_INFO_VERSION;
        info.pb_nonce = nonce.as_mut_ptr();
        info.cb_nonce = nonce.len() as u32;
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
        Some(plaintext)
    }
}
