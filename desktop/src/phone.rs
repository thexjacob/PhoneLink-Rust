use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static ACTIVE_LAN_CONNS: AtomicUsize = AtomicUsize::new(0);
static PER_IP_CONNS: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
static LOCAL_TOKEN: OnceLock<String> = OnceLock::new();
static C2P_SEQ: OnceLock<AtomicU64> = OnceLock::new();
const MAX_CONCURRENT_CONNS: usize = 16;
const MAX_CONNS_PER_IP: usize = 4;

pub fn local_token() -> &'static str {
    LOCAL_TOKEN.get_or_init(load_or_create_local_token).as_str()
}

pub fn camera_mjpeg_url() -> String {
    format!("http://127.0.0.1:{WIFI_SYNC_PORT}/camera.mjpeg?token={}", local_token())
}

fn unix_now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn local_lan_ipv4() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip().to_string();
                if !ip.starts_with("127.") && ip != "0.0.0.0" {
                    return ip;
                }
            }
        }
    }
    String::new()
}

fn next_c2p_seq() -> u64 {
    let counter = C2P_SEQ.get_or_init(|| AtomicU64::new((unix_now_secs() << 20).max(1)));
    counter.fetch_add(1, Ordering::AcqRel)
}

use crate::camera::SharedCameraWriter;
use crate::crypto::{
    aes_gcm_decrypt_v2, aes_gcm_encrypt_v2, aes_gcm_encrypt_v2_aad, compute_sas,
    constant_time_eq, constant_time_eq_bytes, generate_pin, hex_decode, hex_encode,
    hkdf_sha256_32, hmac_sha256, load_or_create_local_token, EcdhKeyPair, PairConfig,
    ReplayWindow, SessionKeys,
};

static SHM_WRITER: OnceLock<Mutex<Option<SharedCameraWriter>>> = OnceLock::new();

fn push_frame_to_shm(jpeg: &[u8], rot_deg: i32) {
    let mtx = SHM_WRITER.get_or_init(|| Mutex::new(SharedCameraWriter::new()));
    if let Ok(mut guard) = mtx.lock() {
        if let Some(w) = guard.as_mut() {
            w.write_jpeg(jpeg, rot_deg);
        }
    }
}

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const KDE_PORT: u16 = 1716;
pub const WIFI_BEACON_PORT: u16 = 41716;
pub const WIFI_SYNC_PORT: u16 = 41717;

/// Active phone transport. `LinkToWindows` is reserved for future integration
/// with Microsoft's Link to Windows protocol (e.g., porting nnnlog/phone-link's engine).
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Transport {
    None,
    WifiApp,
    Adb,
    KdeConnect,
    LinkToWindows,
}

impl Transport {
    pub fn label(self) -> &'static str {
        match self {
            Transport::None => "Not Connected",
            Transport::WifiApp => "Wi-Fi Linked",
            Transport::Adb => "ADB Connected",
            Transport::KdeConnect => "KDE Connect",
            Transport::LinkToWindows => "Link to Windows",
        }
    }
}

#[derive(Clone, Debug)]
pub struct NotificationItem {
    pub key: String,
    pub app: String,
    pub title: String,
    pub body: String,
    pub can_reply: bool,
    pub time_str: String,
}

#[derive(Clone, Debug)]
pub struct MessageItem {
    pub address: String,
    pub sender: String,
    pub body: String,
    pub is_me: bool,
    pub time_str: String,
    pub date_sec: u64,
}

#[derive(Clone, Debug)]
pub struct CallItem {
    pub number: String,
    pub name: String,
    pub call_type: String,
    pub duration_s: u64,
    pub time_str: String,
}

#[derive(Clone, Debug)]
pub struct ContactItem {
    pub name: String,
    pub number: String,
}

#[derive(Clone, Debug, Default)]
pub struct MediaState {
    pub playing: bool,
    pub app: String,
    pub title: String,
    pub artist: String,
}

#[derive(Clone, Debug)]
pub struct PhotoItem {
    pub name: String,
    pub path: String,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct KdeDevice {
    pub id: String,
    pub name: String,
    pub ip: String,
    pub last_seen: Instant,
}

#[derive(Clone, Debug)]
pub struct PendingFile {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct PendingSas {
    pub phone_pub: [u8; 65],
    pub shared: [u8; 32],
    pub sas: String,
    pub approved: bool,
    pub created: Instant,
}

#[derive(Clone, Debug)]
pub struct PhoneState {
    pub transport: Transport,
    pub device_name: String,
    pub device_serial: String,
    pub wifi_ip: String,
    pub wifi_last_seen: Option<Instant>,
    pub battery_pct: i32,
    pub charging: bool,
    pub dnd_enabled: bool,
    pub ringer_mode: String,
    pub camera_active: bool,
    pub camera_lens: String,
    pub camera_torch: bool,
    pub camera_auto_rot: i32,
    pub camera_user_rot: i32,
    pub camera_jpeg: Vec<u8>,
    pub camera_seq: u64,
    pub media: MediaState,
    pub notifications: Vec<NotificationItem>,
    pub pinned_notifs: Vec<String>,
    pub messages: Vec<MessageItem>,
    pub calls: Vec<CallItem>,
    pub contacts: Vec<ContactItem>,
    pub photos: Vec<PhotoItem>,
    pub kde_devices: Vec<KdeDevice>,
    pub adb_available: bool,
    pub status_line: String,
    pub pending_cmds: VecDeque<String>,
    pub pending_file: Option<PendingFile>,
    pub is_server_owner: bool,
    pub pair_cfg: PairConfig,
    pub pair_pin: String,
    pub pair_ecdh: Option<EcdhKeyPair>,
    pub pair_fp_remote: String,
    pub pending_sas: Option<PendingSas>,
    pub pending_sas_remote: String,
    pub pair_until: Option<Instant>,
    pub pair_attempts_by_ip: HashMap<String, u32>,
    pub p2c_replay: ReplayWindow,
    pub cam_replay: ReplayWindow,
    pub phone_clip_seq: u64,
    pub phone_clip_text: String,
    pub incoming_event_seq: u64,
    pub incoming_event_title: String,
    pub incoming_event_body: String,
    pub full_photo_seq: u64,
}

impl PhoneState {
    pub fn new() -> Self {
        let pair_cfg = PairConfig::load_or_create();
        let (pair_pin, pair_ecdh, pair_until) = if pair_cfg.paired {
            (String::new(), None, None)
        } else {
            (generate_pin(), EcdhKeyPair::generate(), Some(Instant::now() + Duration::from_secs(600)))
        };
        Self {
            transport: Transport::None,
            device_name: "No Phone Linked".to_string(),
            device_serial: String::new(),
            wifi_ip: String::new(),
            wifi_last_seen: None,
            battery_pct: -1,
            charging: false,
            dnd_enabled: false,
            ringer_mode: "Sound".to_string(),
            camera_active: false,
            camera_lens: "Back".to_string(),
            camera_torch: false,
            camera_auto_rot: 90,
            camera_user_rot: 0,
            camera_jpeg: Vec::new(),
            camera_seq: 0,
            media: MediaState::default(),
            notifications: Vec::new(),
            pinned_notifs: Vec::new(),
            messages: Vec::new(),
            calls: Vec::new(),
            contacts: Vec::new(),
            photos: scan_cached_photos(),
            kde_devices: Vec::new(),
            adb_available: find_adb().is_some(),
            status_line: "Waiting for paired phone (AES-256-GCM)...".to_string(),
            pending_cmds: VecDeque::new(),
            pending_file: None,
            is_server_owner: false,
            pair_cfg,
            pair_pin,
            pair_ecdh,
            pair_fp_remote: String::new(),
            pending_sas: None,
            pending_sas_remote: String::new(),
            pair_until,
            pair_attempts_by_ip: HashMap::new(),
            p2c_replay: ReplayWindow::default(),
            cam_replay: ReplayWindow::default(),
            phone_clip_seq: 0,
            phone_clip_text: String::new(),
            incoming_event_seq: 0,
            incoming_event_title: String::new(),
            incoming_event_body: String::new(),
            full_photo_seq: 0,
        }
    }

    pub fn active_pair_pin(&self) -> Option<&str> {
        if !self.pair_pin.is_empty() && self.pair_until.is_some_and(|t| Instant::now() < t) {
            Some(self.pair_pin.as_str())
        } else {
            None
        }
    }

    pub fn active_pair_fp(&self) -> Option<&str> {
        if self.active_pair_pin().is_none() {
            return None;
        }
        if let Some(ref kp) = self.pair_ecdh {
            Some(kp.fp_hex.as_str())
        } else if !self.pair_fp_remote.is_empty() {
            Some(self.pair_fp_remote.as_str())
        } else {
            None
        }
    }

    pub fn active_pending_sas(&self) -> Option<&str> {
        if let Some(ref ps) = self.pending_sas {
            if !ps.approved && ps.created.elapsed() < Duration::from_secs(120) {
                return Some(ps.sas.as_str());
            }
        }
        if !self.pending_sas_remote.is_empty() {
            return Some(self.pending_sas_remote.as_str());
        }
        None
    }

    pub fn total_camera_rot(&self) -> i32 {
        (((self.camera_auto_rot + self.camera_user_rot) % 360) + 360) % 360
    }

    pub fn wifi_is_fresh(&self) -> bool {
        self.wifi_last_seen
            .is_some_and(|t| t.elapsed() < Duration::from_secs(20))
    }

    pub fn sms_threads(&self) -> Vec<(String, String, String, String)> {
        let mut out: Vec<(String, String, String, String)> = Vec::new();
        for m in &self.messages {
            let norm = norm_addr(&m.address);
            if !out.iter().any(|(a, _, _, _)| norm_addr(a) == norm) {
                out.push((m.address.clone(), m.sender.clone(), m.body.clone(), m.time_str.clone()));
            }
        }
        out
    }

    pub fn conversation_for(&self, address: &str) -> Vec<&MessageItem> {
        let norm = norm_addr(address);
        let mut msgs: Vec<&MessageItem> = self
            .messages
            .iter()
            .filter(|m| norm_addr(&m.address) == norm)
            .collect();
        msgs.reverse();
        msgs
    }

    pub fn calls_for(&self, number: &str) -> Vec<&CallItem> {
        let norm = norm_addr(number);
        self.calls
            .iter()
            .filter(|c| norm_addr(&c.number) == norm)
            .collect()
    }

    pub fn is_pinned(&self, key: &str) -> bool {
        !key.is_empty() && self.pinned_notifs.iter().any(|k| k == key)
    }

    pub fn toggle_pin(&mut self, key: &str) {
        if key.is_empty() { return; }
        if let Some(pos) = self.pinned_notifs.iter().position(|k| k == key) {
            self.pinned_notifs.remove(pos);
        } else {
            self.pinned_notifs.push(key.to_string());
        }
    }

    fn serialize_snapshot(&self) -> String {
        let mut out = String::with_capacity(4096);
        out.push_str(&format!("name={}\n", self.device_name));
        out.push_str(&format!("ip={}\n", self.wifi_ip));
        out.push_str(&format!("battery={}\n", self.battery_pct));
        out.push_str(&format!("charging={}\n", if self.charging { 1 } else { 0 }));
        out.push_str(&format!("dnd={}\n", if self.dnd_enabled { 1 } else { 0 }));
        out.push_str(&format!("ringer={}\n", self.ringer_mode));
        out.push_str(&format!("camera={}\n", if self.camera_active { 1 } else { 0 }));
        out.push_str(&format!("camera_lens={}\n", self.camera_lens));
        out.push_str(&format!("torch={}\n", if self.camera_torch { 1 } else { 0 }));
        out.push_str(&format!("camera_rot={}\n", self.camera_auto_rot));
        out.push_str(&format!("camera_user_rot={}\n", self.camera_user_rot));
        out.push_str(&format!("pair_pin={}\n", self.active_pair_pin().unwrap_or("")));
        out.push_str(&format!("pair_fp={}\n", self.active_pair_fp().unwrap_or("")));
        out.push_str(&format!("pending_sas={}\n", self.active_pending_sas().unwrap_or("")));
        out.push_str(&format!("fresh={}\n", if self.wifi_is_fresh() { 1 } else { 0 }));
        out.push_str(&format!("phone_clip_seq={}\n", self.phone_clip_seq));
        if !self.phone_clip_text.is_empty() {
            let esc = self.phone_clip_text.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "");
            out.push_str(&format!("phone_clip={esc}\n"));
        }
        out.push_str(&format!("event_seq={}\n", self.incoming_event_seq));
        if !self.incoming_event_title.is_empty() {
            let t = self.incoming_event_title.replace(['\r', '\n', '\t'], " ");
            let b = self.incoming_event_body.replace(['\r', '\n', '\t'], " ");
            out.push_str(&format!("event={t}\t{b}\n"));
        }
        out.push_str(&format!("full_photo_seq={}\n", self.full_photo_seq));
        if !self.media.title.is_empty() {
            out.push_str(&format!(
                "media={}\t{}\t{}\t{}\n",
                if self.media.playing { 1 } else { 0 },
                self.media.app,
                self.media.title,
                self.media.artist
            ));
        }
        for n in &self.notifications {
            out.push_str(&format!(
                "notif={}\t{}\t{}\t{}\t{}\t{}\n",
                n.key, n.app, n.title, n.body, if n.can_reply { 1 } else { 0 }, n.time_str
            ));
        }
        for m in &self.messages {
            out.push_str(&format!(
                "sms={}\t{}\t{}\t{}\t{}\t{}\n",
                m.address, m.sender, if m.is_me { 1 } else { 0 }, m.body, m.time_str, m.date_sec
            ));
        }
        for c in &self.calls {
            out.push_str(&format!(
                "call={}\t{}\t{}\t{}\t{}\n",
                c.number, c.name, c.call_type, c.duration_s, c.time_str
            ));
        }
        for ct in &self.contacts {
            out.push_str(&format!("contact={}\t{}\n", ct.name, ct.number));
        }
        out
    }
}

pub fn norm_addr(s: &str) -> String {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 10 {
        digits[digits.len() - 10..].to_string()
    } else if !digits.is_empty() {
        digits
    } else {
        s.trim().to_lowercase()
    }
}

pub fn photos_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
    let dir = base.join(r"Programs\PhoneLink Rust\photos");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn full_photos_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
    let dir = base.join(r"Programs\PhoneLink Rust\photos_full");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn downloads_phonelink_dir() -> PathBuf {
    let base = std::env::var("USERPROFILE").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
    let dir = base.join(r"Downloads\PhoneLink");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let mut out: String = base
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' ' | '(' | ')') { c } else { '_' })
        .take(120)
        .collect();
    out = out.trim().trim_matches('.').to_string();
    if out.is_empty() {
        return "file.bin".to_string();
    }
    let stem_upper = out.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let is_reserved = matches!(
        stem_upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    );
    if is_reserved {
        format!("_{out}")
    } else {
        out
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn unique_dest_path(dir: &PathBuf, safe_name: &str) -> PathBuf {
    let candidate = dir.join(safe_name);
    if !candidate.exists() { return candidate; }
    let (stem, ext) = match safe_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (safe_name, String::new()),
    };
    for n in 1..1000u32 {
        let p = dir.join(format!("{stem} ({n}){ext}"));
        if !p.exists() { return p; }
    }
    dir.join(format!("{stem}_{}{ext}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)))
}

pub fn full_photo_path(name: &str) -> Option<PathBuf> {
    let safe = sanitize_filename(name);
    let p = full_photos_dir().join(&safe);
    if p.is_file() { Some(p) } else { None }
}

fn detect_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        Some("jpg")
    } else if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        Some("png")
    } else {
        None
    }
}

fn safe_image_filename(raw: &str, ext: &str) -> String {
    let clean = sanitize_filename(raw);
    let stem = clean.rsplit_once('.').map(|(s, _)| s).unwrap_or(&clean).trim();
    let base = if stem.is_empty() { "photo" } else { stem };
    format!("{base}.{ext}")
}

fn write_motw(path: &PathBuf) {
    let ads = format!("{}:Zone.Identifier", path.to_string_lossy());
    let _ = std::fs::write(ads, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

fn open_safe_url(url: &str) -> bool {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) { return false; }
    if trimmed.len() > 2048 || trimmed.chars().any(|c| c.is_control()) { return false; }
    let op: Vec<u16> = "open\0".encode_utf16().collect();
    let target: Vec<u16> = trimmed.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1, // SW_SHOWNORMAL
        );
    }
    true
}

pub fn scan_cached_photos() -> Vec<PhotoItem> {
    let dir = photos_dir();
    let mut items = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() {
                if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                    items.push(PhotoItem { name: name.to_string(), path: p.to_string_lossy().into_owned() });
                }
            }
        }
    }
    items.sort_by(|a, b| b.name.cmp(&a.name));
    items.truncate(24);
    items
}

pub fn find_adb() -> Option<PathBuf> {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let p = PathBuf::from(local).join(r"Android\Sdk\platform-tools\adb.exe");
        if p.is_file() { return Some(p); }
    }
    let fallback = PathBuf::from(r"C:\platform-tools\adb.exe");
    if fallback.is_file() { return Some(fallback); }
    Command::new("adb").arg("version").creation_flags(CREATE_NO_WINDOW).output().ok().filter(|o| o.status.success()).map(|_| PathBuf::from("adb"))
}

fn run_adb(adb: &PathBuf, args: &[&str]) -> Option<String> {
    let out = Command::new(adb).args(args).creation_flags(CREATE_NO_WINDOW).output().ok()?;
    if out.status.success() { Some(String::from_utf8_lossy(&out.stdout).into_owned()) } else { None }
}

pub fn spawn_wifi_companion_server(state: Arc<Mutex<PhoneState>>, on_update: Box<dyn Fn() + Send + Sync>) {
    let on_update = Arc::new(on_update);
    std::thread::spawn(move || match TcpListener::bind(("0.0.0.0", WIFI_SYNC_PORT)) {
        Ok(listener) => {
            if let Ok(mut s) = state.lock() { s.is_server_owner = true; }
            let beacon_state = Arc::clone(&state);
            std::thread::spawn(move || {
                let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { return };
                let _ = sock.set_broadcast(true);
                let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WinRust-PC".to_string());
                let target = SocketAddr::from(([255, 255, 255, 255], WIFI_BEACON_PORT));
                loop {
                    let (pc_id, paired, beacon_key) = beacon_state
                        .lock()
                        .ok()
                        .map(|s| (s.pair_cfg.pc_id.clone(), s.pair_cfg.paired, SessionKeys::derive(&s.pair_cfg.key).beacon))
                        .unwrap_or_else(|| (String::new(), false, [0u8; 32]));
                    let lan_ip = local_lan_ipv4();
                    let ts = unix_now_secs();
                    let mac_hex = if paired && !lan_ip.is_empty() {
                        let msg = format!("{pc_id}:{lan_ip}:{WIFI_SYNC_PORT}:{host}:{ts}");
                        hmac_sha256(&beacon_key, msg.as_bytes()).map(|m| hex_encode(&m)).unwrap_or_default()
                    } else {
                        String::new()
                    };
                    let beacon = format!(
                        "{{\"phonelink\":\"pc\",\"id\":\"{}\",\"ip\":\"{}\",\"host\":\"{}\",\"port\":{},\"enc\":2,\"ts\":{},\"mac\":\"{}\"}}",
                        pc_id, lan_ip, host, WIFI_SYNC_PORT, ts, mac_hex
                    );
                    let _ = sock.send_to(beacon.as_bytes(), target);
                    std::thread::sleep(Duration::from_secs(3));
                }
            });
            for stream in listener.incoming().flatten() {
                let peer_ip = stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
                let is_loopback = peer_ip == "127.0.0.1";
                if !is_loopback {
                    let prev = ACTIVE_LAN_CONNS.fetch_add(1, Ordering::AcqRel);
                    if prev >= MAX_CONCURRENT_CONNS {
                        ACTIVE_LAN_CONNS.fetch_sub(1, Ordering::AcqRel);
                        drop(stream);
                        continue;
                    }
                    let ip_map = PER_IP_CONNS.get_or_init(|| Mutex::new(HashMap::new()));
                    let allowed_ip = if let Ok(mut m) = ip_map.lock() {
                        let cnt = m.entry(peer_ip.clone()).or_insert(0);
                        if *cnt >= MAX_CONNS_PER_IP {
                            false
                        } else {
                            *cnt += 1;
                            true
                        }
                    } else {
                        false
                    };
                    if !allowed_ip {
                        ACTIVE_LAN_CONNS.fetch_sub(1, Ordering::AcqRel);
                        drop(stream);
                        continue;
                    }
                }
                let st = Arc::clone(&state);
                let cb = Arc::clone(&on_update);
                std::thread::spawn(move || {
                    struct ConnGuard(String, bool);
                    impl Drop for ConnGuard {
                        fn drop(&mut self) {
                            if !self.1 {
                                ACTIVE_LAN_CONNS.fetch_sub(1, Ordering::AcqRel);
                                if let Some(m) = PER_IP_CONNS.get() {
                                    if let Ok(mut g) = m.lock() {
                                        if let Some(c) = g.get_mut(&self.0) {
                                            *c = c.saturating_sub(1);
                                            if *c == 0 { g.remove(&self.0); }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let _guard = ConnGuard(peer_ip, is_loopback);
                    handle_wifi_client(stream, &st, &*cb);
                });
            }
        }
        Err(_) => loop {
            if pull_local_daemon_state(&state) { on_update(); }
            std::thread::sleep(Duration::from_secs(2));
        },
    });
}

fn pull_local_daemon_state(state: &Arc<Mutex<PhoneState>>) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], WIFI_SYNC_PORT)), Duration::from_millis(600)) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let req = format!("GET /state HTTP/1.1\r\nHost: localhost\r\nX-PL-Local-Token: {}\r\nConnection: close\r\n\r\n", local_token());
    if stream.write_all(req.as_bytes()).is_err() { return false; }
    let mut buf = Vec::new();
    let _ = stream.read_to_end(&mut buf);
    let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { return false };
    let body = String::from_utf8_lossy(&buf[pos + 4..]);
    let (mut ip, mut fresh, mut pin, mut pair_fp, mut pending_sas) = (String::new(), false, String::new(), String::new(), String::new());
    let (mut pclip_seq, mut pclip_txt) = (0u64, String::new());
    let (mut ev_seq, mut ev_title, mut ev_body) = (0u64, String::new(), String::new());
    let mut fp_seq = 0u64;
    for l in body.lines() {
        if let Some(v) = l.strip_prefix("ip=") { ip = v.trim().to_string(); }
        else if let Some(v) = l.strip_prefix("fresh=") { fresh = v.trim() == "1"; }
        else if let Some(v) = l.strip_prefix("pair_pin=") { pin = v.trim().to_string(); }
        else if let Some(v) = l.strip_prefix("pair_fp=") { pair_fp = v.trim().to_string(); }
        else if let Some(v) = l.strip_prefix("pending_sas=") { pending_sas = v.trim().to_string(); }
        else if let Some(v) = l.strip_prefix("phone_clip_seq=") { pclip_seq = v.trim().parse().unwrap_or(0); }
        else if let Some(v) = l.strip_prefix("phone_clip=") { pclip_txt = v.replace("\\n", "\n").replace("\\\\", "\\"); }
        else if let Some(v) = l.strip_prefix("event_seq=") { ev_seq = v.trim().parse().unwrap_or(0); }
        else if let Some(v) = l.strip_prefix("event=") {
            if let Some((t, b)) = v.split_once('\t') {
                ev_title = t.to_string();
                ev_body = b.to_string();
            }
        }
        else if let Some(v) = l.strip_prefix("full_photo_seq=") { fp_seq = v.trim().parse().unwrap_or(0); }
    }
    if let Ok(mut s) = state.lock() {
        if !pin.is_empty() {
            s.pair_pin = pin;
            s.pair_fp_remote = pair_fp;
            s.pair_until = Some(Instant::now() + Duration::from_secs(10));
        } else {
            s.pair_pin.clear();
            s.pair_fp_remote.clear();
            s.pair_until = None;
        }
        s.pending_sas_remote = pending_sas;
        if pclip_seq > s.phone_clip_seq {
            s.phone_clip_seq = pclip_seq;
            s.phone_clip_text = pclip_txt;
        }
        if ev_seq > s.incoming_event_seq {
            s.incoming_event_seq = ev_seq;
            s.incoming_event_title = ev_title;
            s.incoming_event_body = ev_body;
        }
        if fp_seq > s.full_photo_seq {
            s.full_photo_seq = fp_seq;
        }
    }
    if fresh {
        parse_sync_payload(&body, &ip, state);
        if let Ok(mut s) = state.lock() { s.photos = scan_cached_photos(); }
        return true;
    }
    false
}

fn forward_cmd_to_local_daemon(cmd: &str) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], WIFI_SYNC_PORT)), Duration::from_millis(800)) else { return false };
    let req = format!("POST /cmd HTTP/1.1\r\nHost: localhost\r\nX-PL-Local-Token: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", local_token(), cmd.len(), cmd);
    stream.write_all(req.as_bytes()).is_ok()
}

fn handle_wifi_client(mut stream: TcpStream, state: &Arc<Mutex<PhoneState>>, on_update: &dyn Fn()) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let peer_ip = stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
    let mut raw = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut header_end = None;
    let hdr_deadline = Instant::now() + Duration::from_secs(5);
    while raw.len() < 65536 && Instant::now() < hdr_deadline {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&chunk[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") { header_end = Some(pos + 4); break; }
            }
            Err(_) => break,
        }
    }
    let Some(h_end) = header_end else { return };
    let header_str = String::from_utf8_lossy(&raw[..h_end]).into_owned();
    let mut parts = header_str.lines().next().unwrap_or("").split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");
    let get_hdr = |name: &str| -> String {
        let needle = format!("{}:", name.to_ascii_lowercase());
        header_str
            .lines()
            .find_map(|l| {
                let low = l.to_ascii_lowercase();
                if low.starts_with(&needle) {
                    Some(l[needle.len()..].trim().to_string())
                } else {
                    None
                }
            })
            .unwrap_or_default()
    };
    let (pair_key, pair_id, is_paired) = state
        .lock()
        .ok()
        .map(|s| (s.pair_cfg.key, s.pair_cfg.pc_id.clone(), s.pair_cfg.paired))
        .unwrap_or_else(|| ([0u8; 32], String::new(), false));
    let keys = SessionKeys::derive(&pair_key);

    let max_body = if !is_paired && peer_ip != "127.0.0.1" {
        65536
    } else if path.starts_with("/pc_file") || path.starts_with("/photo_full") {
        32 * 1024 * 1024
    } else {
        8 * 1024 * 1024
    };
    let declared_len: usize = header_str
        .lines()
        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse().ok()))
        .unwrap_or(0);
    if declared_len > max_body {
        let _ = stream.write_all(b"HTTP/1.1 413 Payload Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    let content_len = declared_len;
    let mut body = raw[h_end..].to_vec();
    let deadline = Instant::now() + Duration::from_secs(15);
    while body.len() < content_len && Instant::now() < deadline {
        match stream.read(&mut chunk) { Ok(0) | Err(_) => break, Ok(n) => body.extend_from_slice(&chunk[..n]) }
    }
    body.truncate(content_len);

    let host_val = get_hdr("Host").to_ascii_lowercase();
    let has_origin = !get_hdr("Origin").is_empty();
    let cross_site = get_hdr("Sec-Fetch-Site").eq_ignore_ascii_case("cross-site");
    let is_local = peer_ip == "127.0.0.1"
        && !has_origin
        && !cross_site
        && matches!(host_val.as_str(), "localhost" | "127.0.0.1" | "localhost:41717" | "127.0.0.1:41717");
    let is_local_authed = is_local && constant_time_eq(&get_hdr("X-PL-Local-Token"), local_token());

    if method == "POST" && path == "/pair/init" {
        let phone_pub_hex = get_hdr("X-Pair-Pub");
        let mode = get_hdr("X-Pair-Mode").to_ascii_lowercase();
        let resp_body = if let Some(phone_pub_vec) = hex_decode(&phone_pub_hex) {
            if phone_pub_vec.len() == 65 && phone_pub_vec[0] == 0x04 {
                let mut phone_pub = [0u8; 65];
                phone_pub.copy_from_slice(&phone_pub_vec);
                if let Ok(mut s) = state.lock() {
                    let attempts = s.pair_attempts_by_ip.get(&peer_ip).copied().unwrap_or(0);
                    let open = s.pair_until.is_some_and(|t| Instant::now() < t) && attempts < 6 && s.pair_ecdh.is_some();
                    if open {
                        let kp = s.pair_ecdh.clone().unwrap();
                        if mode == "sas" {
                            let has_active_sas = s
                                .pending_sas
                                .as_ref()
                                .is_some_and(|ps| ps.created.elapsed() < Duration::from_secs(120));
                            if has_active_sas {
                                None
                            } else if let Some(shared) = kp.agree(&phone_pub) {
                                if let Some(sas) = compute_sas(&shared, &phone_pub, &kp.pub65) {
                                    s.pending_sas = Some(PendingSas {
                                        phone_pub,
                                        shared,
                                        sas,
                                        approved: false,
                                        created: Instant::now(),
                                    });
                                    Some(format!("id={}\npub={}\nmode=sas\n", s.pair_cfg.pc_id, hex_encode(&kp.pub65)))
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        } else {
                            Some(format!("id={}\npub={}\nmode=qr\n", s.pair_cfg.pc_id, hex_encode(&kp.pub65)))
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(txt) = resp_body {
            on_update();
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", txt.len(), txt);
            let _ = stream.write_all(resp.as_bytes());
        } else {
            let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 14\r\nConnection: close\r\n\r\nPairing closed");
        }
    } else if method == "POST" && path == "/pair/confirm" {
        let phone_pub_hex = get_hdr("X-Pair-Pub");
        let phone_conf_hex = get_hdr("X-Pair-Confirm");
        let resp_body = if let (Some(phone_pub), Some(phone_conf)) = (hex_decode(&phone_pub_hex), hex_decode(&phone_conf_hex)) {
            if phone_pub.len() == 65 && phone_pub[0] == 0x04 && phone_conf.len() == 32 {
                if let Ok(mut s) = state.lock() {
                    let attempts = s.pair_attempts_by_ip.get(&peer_ip).copied().unwrap_or(0);
                    let open = s.pair_until.is_some_and(|t| Instant::now() < t) && attempts < 6 && !s.pair_pin.is_empty() && s.pair_ecdh.is_some();
                    let ok_res = if open {
                        let kp = s.pair_ecdh.as_ref().unwrap();
                        if let Some(shared) = kp.agree(&phone_pub) {
                            let mut salt = Vec::with_capacity(s.pair_pin.len() + s.pair_cfg.pc_id.len() + 134);
                            salt.extend_from_slice(s.pair_pin.as_bytes());
                            salt.push(b'|');
                            salt.extend_from_slice(s.pair_cfg.pc_id.as_bytes());
                            salt.push(b'|');
                            salt.extend_from_slice(&phone_pub);
                            salt.push(b'|');
                            salt.extend_from_slice(&kp.pub65);
                            if let Some(master_key) = hkdf_sha256_32(&salt, &shared, b"phonelink-master-v2") {
                                let mut pconf_in = Vec::with_capacity(17 + s.pair_cfg.pc_id.len() + 130);
                                pconf_in.extend_from_slice(b"phone-confirm-v2:");
                                pconf_in.extend_from_slice(s.pair_cfg.pc_id.as_bytes());
                                pconf_in.extend_from_slice(&phone_pub);
                                pconf_in.extend_from_slice(&kp.pub65);
                                let valid = hmac_sha256(&master_key, &pconf_in)
                                    .is_some_and(|exp| constant_time_eq_bytes(&exp, &phone_conf));
                                if valid {
                                    let mut cconf_in = Vec::with_capacity(14 + s.pair_cfg.pc_id.len() + 130);
                                    cconf_in.extend_from_slice(b"pc-confirm-v2:");
                                    cconf_in.extend_from_slice(s.pair_cfg.pc_id.as_bytes());
                                    cconf_in.extend_from_slice(&phone_pub);
                                    cconf_in.extend_from_slice(&kp.pub65);
                                    hmac_sha256(&master_key, &cconf_in).map(|pc_conf| (master_key, pc_conf))
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some((master_key, pc_conf)) = ok_res {
                        s.pair_cfg.key = master_key;
                        s.pair_cfg.paired = true;
                        s.pair_cfg.save();
                        s.pair_pin.clear();
                        s.pair_ecdh = None;
                        s.pending_sas = None;
                        s.pair_until = None;
                        s.pair_attempts_by_ip.clear();
                        s.p2c_replay.reset();
                        s.cam_replay.reset();
                        Some(format!("confirm={}\n", hex_encode(&pc_conf)))
                    } else {
                        if s.pair_attempts_by_ip.len() < 256 || s.pair_attempts_by_ip.contains_key(&peer_ip) {
                            let e = s.pair_attempts_by_ip.entry(peer_ip.clone()).or_insert(0);
                            *e = e.saturating_add(1);
                        }
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(txt) = resp_body {
            on_update();
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", txt.len(), txt);
            let _ = stream.write_all(resp.as_bytes());
        } else {
            let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 11\r\nConnection: close\r\n\r\nInvalid PIN");
        }
    } else if method == "POST" && path == "/pair/sas_status" {
        let phone_pub_hex = get_hdr("X-Pair-Pub");
        let phone_conf_hex = get_hdr("X-Pair-Confirm");
        enum SasPoll { Waiting, Approved(String), Denied }
        let outcome = if let (Some(phone_pub), Some(phone_conf)) = (hex_decode(&phone_pub_hex), hex_decode(&phone_conf_hex)) {
            if phone_pub.len() == 65 && phone_conf.len() == 32 {
                if let Ok(mut s) = state.lock() {
                    let check = s.pending_sas.as_ref().and_then(|ps| {
                        if ps.created.elapsed() < Duration::from_secs(120) && constant_time_eq_bytes(&ps.phone_pub, &phone_pub) {
                            Some((ps.approved, ps.shared, ps.sas.clone()))
                        } else {
                            None
                        }
                    });
                    match check {
                        Some((false, _, _)) => SasPoll::Waiting,
                        Some((true, shared, sas)) => {
                            if let Some(kp) = s.pair_ecdh.as_ref() {
                                let mut salt = Vec::with_capacity(sas.len() + s.pair_cfg.pc_id.len() + 134);
                                salt.extend_from_slice(sas.as_bytes());
                                salt.push(b'|');
                                salt.extend_from_slice(s.pair_cfg.pc_id.as_bytes());
                                salt.push(b'|');
                                salt.extend_from_slice(&phone_pub);
                                salt.push(b'|');
                                salt.extend_from_slice(&kp.pub65);
                                let ok_res = hkdf_sha256_32(&salt, &shared, b"phonelink-master-v2").and_then(|master_key| {
                                    let mut pconf_in = Vec::with_capacity(17 + s.pair_cfg.pc_id.len() + 130);
                                    pconf_in.extend_from_slice(b"phone-confirm-v2:");
                                    pconf_in.extend_from_slice(s.pair_cfg.pc_id.as_bytes());
                                    pconf_in.extend_from_slice(&phone_pub);
                                    pconf_in.extend_from_slice(&kp.pub65);
                                    let valid = hmac_sha256(&master_key, &pconf_in)
                                        .is_some_and(|exp| constant_time_eq_bytes(&exp, &phone_conf));
                                    if !valid { return None; }
                                    let mut cconf_in = Vec::with_capacity(14 + s.pair_cfg.pc_id.len() + 130);
                                    cconf_in.extend_from_slice(b"pc-confirm-v2:");
                                    cconf_in.extend_from_slice(s.pair_cfg.pc_id.as_bytes());
                                    cconf_in.extend_from_slice(&phone_pub);
                                    cconf_in.extend_from_slice(&kp.pub65);
                                    hmac_sha256(&master_key, &cconf_in).map(|pc_conf| (master_key, pc_conf))
                                });
                                if let Some((master_key, pc_conf)) = ok_res {
                                    s.pair_cfg.key = master_key;
                                    s.pair_cfg.paired = true;
                                    s.pair_cfg.save();
                                    s.pair_pin.clear();
                                    s.pair_ecdh = None;
                                    s.pending_sas = None;
                                    s.pair_until = None;
                                    s.pair_attempts_by_ip.clear();
                                    s.p2c_replay.reset();
                                    s.cam_replay.reset();
                                    SasPoll::Approved(format!("confirm={}\n", hex_encode(&pc_conf)))
                                } else {
                                    SasPoll::Denied
                                }
                            } else {
                                SasPoll::Denied
                            }
                        }
                        None => SasPoll::Denied,
                    }
                } else {
                    SasPoll::Denied
                }
            } else {
                SasPoll::Denied
            }
        } else {
            SasPoll::Denied
        };
        match outcome {
            SasPoll::Waiting => {
                let _ = stream.write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 7\r\nConnection: close\r\n\r\nwaiting");
            }
            SasPoll::Approved(txt) => {
                on_update();
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", txt.len(), txt);
                let _ = stream.write_all(resp.as_bytes());
            }
            SasPoll::Denied => {
                let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 6\r\nConnection: close\r\n\r\nDenied");
            }
        }
    } else if method == "POST" && path.starts_with("/camera_frame") {
        let Some((seq, plain)) = (if is_paired { aes_gcm_decrypt_v2(&keys.p2c, "p2c", "/camera_frame", &body) } else { None }) else {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        };
        let fresh_seq = state.lock().ok().is_some_and(|mut s| s.cam_replay.check_and_record(seq));
        if !fresh_seq {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        if plain.len() > 100 && detect_image_ext(&plain) == Some("jpg") {
            let req_rot = path.split_once("rot=").and_then(|(_, v)| v.parse::<i32>().ok());
            let total_rot = if let Ok(mut s) = state.lock() {
                if let Some(r) = req_rot { s.camera_auto_rot = r; }
                let tr = s.total_camera_rot();
                s.camera_jpeg = plain.clone();
                s.camera_seq = s.camera_seq.wrapping_add(1);
                s.camera_active = true;
                tr
            } else {
                req_rot.unwrap_or(90)
            };
            push_frame_to_shm(&plain, total_rot);
            on_update();
        }
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK");
    } else if method == "GET" && path == "/camera_latest.jpg" {
        if !is_local_authed {
            let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        let jpg = state.lock().ok().map(|s| s.camera_jpeg.clone()).unwrap_or_default();
        if !jpg.is_empty() {
            let hdr = format!("HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", jpg.len());
            let _ = stream.write_all(hdr.as_bytes());
            let _ = stream.write_all(&jpg);
        } else {
            let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    } else if method == "GET" && path.starts_with("/camera.mjpeg") {
        let q_tok = path.split_once("token=").map(|(_, v)| v.split('&').next().unwrap_or(v)).unwrap_or("");
        if !is_local || !constant_time_eq(q_tok, local_token()) {
            let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
        let hdr = b"HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=frame\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
        if stream.write_all(hdr).is_err() { return; }
        let mut last_seq = 0u64;
        loop {
            let next = state.lock().ok().and_then(|s| {
                if !s.camera_jpeg.is_empty() && s.camera_seq != last_seq {
                    Some((s.camera_seq, s.camera_jpeg.clone()))
                } else {
                    None
                }
            });
            if let Some((seq, jpg)) = next {
                last_seq = seq;
                let part = format!("--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", jpg.len());
                if stream.write_all(part.as_bytes()).is_err() || stream.write_all(&jpg).is_err() || stream.write_all(b"\r\n").is_err() {
                    break;
                }
            } else {
                std::thread::sleep(Duration::from_millis(33));
            }
        }
    } else if method == "POST" && path == "/sync" {
        let Some((seq, plain)) = (if is_paired { aes_gcm_decrypt_v2(&keys.p2c, "p2c", "/sync", &body) } else { None }) else {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        };
        if !state.lock().ok().is_some_and(|mut s| s.p2c_replay.check_and_record(seq)) {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        let req_nonce_hex = hex_encode(&body[8..20]);
        parse_sync_payload(&String::from_utf8_lossy(&plain), &peer_ip, state);
        on_update();
        let next_cmd = state.lock().ok().and_then(|mut s| s.pending_cmds.pop_front()).unwrap_or_default();
        let resp_seq = next_c2p_seq();
        let resp_aad = format!("c2p|/sync|{req_nonce_hex}|{resp_seq}");
        let enc_cmd = aes_gcm_encrypt_v2_aad(&keys.c2p, resp_seq, resp_aad.as_bytes(), next_cmd.as_bytes()).unwrap_or_default();
        let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nX-PL-Enc: 2\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", enc_cmd.len());
        let _ = stream.write_all(resp.as_bytes());
        let _ = stream.write_all(&enc_cmd);
    } else if method == "POST" && path == "/pc_clip" {
        let Some((seq, plain)) = (if is_paired { aes_gcm_decrypt_v2(&keys.p2c, "p2c", "/pc_clip", &body) } else { None }) else {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        };
        if !state.lock().ok().is_some_and(|mut s| s.p2c_replay.check_and_record(seq)) {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        let txt = String::from_utf8_lossy(&plain).to_string();
        if !txt.is_empty() {
            if let Ok(mut s) = state.lock() {
                s.phone_clip_text = txt.clone();
                s.phone_clip_seq = s.phone_clip_seq.wrapping_add(1);
                let preview: String = txt.chars().take(80).collect();
                s.incoming_event_title = "Clipboard from Phone".into();
                s.incoming_event_body = preview;
                s.incoming_event_seq = s.incoming_event_seq.wrapping_add(1);
            }
            on_update();
        }
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK");
    } else if method == "POST" && path == "/share_url" {
        let Some((seq, plain)) = (if is_paired { aes_gcm_decrypt_v2(&keys.p2c, "p2c", "/share_url", &body) } else { None }) else {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        };
        if !state.lock().ok().is_some_and(|mut s| s.p2c_replay.check_and_record(seq)) {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        let url = String::from_utf8_lossy(&plain).trim().to_string();
        if open_safe_url(&url) {
            if let Ok(mut s) = state.lock() {
                s.incoming_event_title = "Opened Link from Phone".into();
                s.incoming_event_body = url.chars().take(100).collect();
                s.incoming_event_seq = s.incoming_event_seq.wrapping_add(1);
            }
            on_update();
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK");
        } else {
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 11\r\nConnection: close\r\n\r\nInvalid URL");
        }
    } else if method == "POST" && path.starts_with("/pc_file") {
        let Some((seq, plain)) = (if is_paired { aes_gcm_decrypt_v2(&keys.p2c, "p2c", "/pc_file", &body) } else { None }) else {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        };
        if !state.lock().ok().is_some_and(|mut s| s.p2c_replay.check_and_record(seq)) {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        let raw_name = {
            let hdr = get_hdr("X-File-Name");
            if !hdr.is_empty() { percent_decode(&hdr) }
            else if let Some((_, q)) = path.split_once("name=") { percent_decode(q) }
            else { "shared_file.bin".to_string() }
        };
        let safe_name = sanitize_filename(&raw_name);
        let dest = unique_dest_path(&downloads_phonelink_dir(), &safe_name);
        if !plain.is_empty() && std::fs::write(&dest, &plain).is_ok() {
            write_motw(&dest);
            let saved_name = dest.file_name().and_then(|n| n.to_str()).unwrap_or(&safe_name).to_string();
            if let Ok(mut s) = state.lock() {
                s.incoming_event_title = "File Received from Phone".into();
                s.incoming_event_body = format!("Saved {saved_name} to Downloads\\PhoneLink");
                s.incoming_event_seq = s.incoming_event_seq.wrapping_add(1);
            }
            on_update();
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK");
        } else {
            let _ = stream.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    } else if method == "POST" && path.starts_with("/photo_full") {
        let Some((seq, plain)) = (if is_paired { aes_gcm_decrypt_v2(&keys.p2c, "p2c", "/photo_full", &body) } else { None }) else {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        };
        if !state.lock().ok().is_some_and(|mut s| s.p2c_replay.check_and_record(seq)) {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        let Some(ext) = detect_image_ext(&plain) else {
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 13\r\nConnection: close\r\n\r\nInvalid image");
            return;
        };
        let raw_name = path.split_once("name=").map(|(_, v)| percent_decode(v)).unwrap_or_else(|| "photo.jpg".into());
        let safe_name = safe_image_filename(&raw_name, ext);
        if std::fs::write(full_photos_dir().join(&safe_name), &plain).is_ok() {
            if let Ok(mut s) = state.lock() {
                s.full_photo_seq = s.full_photo_seq.wrapping_add(1);
            }
            on_update();
        }
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK");
    } else if method == "POST" && path.starts_with("/photo") {
        let Some((seq, plain)) = (if is_paired { aes_gcm_decrypt_v2(&keys.p2c, "p2c", "/photo", &body) } else { None }) else {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        };
        if !state.lock().ok().is_some_and(|mut s| s.p2c_replay.check_and_record(seq)) {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        let Some(ext) = detect_image_ext(&plain) else {
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 13\r\nConnection: close\r\n\r\nInvalid image");
            return;
        };
        let raw_name = path.split_once("name=").map(|(_, v)| percent_decode(v)).unwrap_or_else(|| "photo.jpg".into());
        let safe_name = safe_image_filename(&raw_name, ext);
        if std::fs::write(photos_dir().join(&safe_name), &plain).is_ok() {
            if let Ok(mut s) = state.lock() { s.photos = scan_cached_photos(); }
            on_update();
        }
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK");
    } else if method == "GET" && path == "/state" {
        if !is_local_authed {
            let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        let snap = state.lock().ok().map(|s| s.serialize_snapshot()).unwrap_or_default();
        let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", snap.len(), snap);
        let _ = stream.write_all(resp.as_bytes());
    } else if method == "POST" && path == "/cmd" && is_local_authed {
        let cmd = String::from_utf8_lossy(&body).trim().to_string();
        if !cmd.is_empty() {
            if let Ok(mut s) = state.lock() {
                if cmd == "pair:open" {
                    s.pair_pin = generate_pin();
                    s.pair_ecdh = EcdhKeyPair::generate();
                    s.pending_sas = None;
                    s.pair_until = Some(Instant::now() + Duration::from_secs(180));
                    s.pair_attempts_by_ip.clear();
                    on_update();
                } else if let Some(expected_sas) = cmd.strip_prefix("pair:approve_sas:") {
                    if let Some(ref mut ps) = s.pending_sas {
                        if ps.created.elapsed() < Duration::from_secs(120) && constant_time_eq(&ps.sas, expected_sas.trim()) {
                            ps.approved = true;
                            on_update();
                        }
                    }
                } else if cmd == "pair:deny_sas" {
                    s.pending_sas = None;
                    on_update();
                } else if cmd == "pair:unpair" {
                    s.pair_cfg.unpair_and_rotate();
                    s.pair_pin = generate_pin();
                    s.pair_ecdh = EcdhKeyPair::generate();
                    s.pending_sas = None;
                    s.pair_until = Some(Instant::now() + Duration::from_secs(180));
                    s.pair_attempts_by_ip.clear();
                    s.p2c_replay.reset();
                    s.cam_replay.reset();
                    s.transport = Transport::None;
                    s.wifi_last_seen = None;
                    s.status_line = "Unpaired — key rotated".into();
                    on_update();
                } else if let Some(fpath) = cmd.strip_prefix("localfile:") {
                    let p = PathBuf::from(fpath);
                    let fname = p.file_name().and_then(|x| x.to_str()).unwrap_or("file").to_string();
                    s.pending_file = Some(PendingFile { name: fname.clone(), path: p });
                    s.pending_cmds.push_back(format!("file:{fname}"));
                } else if let Some(rot_s) = cmd.strip_prefix("camrot:") {
                    if let Ok(r) = rot_s.parse::<i32>() {
                        s.camera_user_rot = ((r % 360) + 360) % 360;
                        if !s.camera_jpeg.is_empty() {
                            let jpg = s.camera_jpeg.clone();
                            let tr = s.total_camera_rot();
                            push_frame_to_shm(&jpg, tr);
                        }
                    }
                } else {
                    s.pending_cmds.push_back(cmd);
                }
            }
        }
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK");
    } else if method == "GET" && path == "/file" {
        let ts_str = get_hdr("X-PL-Ts");
        let auth_hex = get_hdr("X-PL-Auth");
        let ts_val: u64 = ts_str.parse().unwrap_or(0);
        let now = unix_now_secs();
        let ts_fresh = ts_val > 0 && now.abs_diff(ts_val) <= 60;
        let auth_ok = is_paired && ts_fresh && hex_decode(&auth_hex).is_some_and(|given| {
            let msg = format!("GET /file:{pair_id}:{ts_val}");
            hmac_sha256(&keys.p2c, msg.as_bytes()).is_some_and(|exp| constant_time_eq_bytes(&exp, &given))
        });
        if !auth_ok {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        if let Some(pf) = state.lock().ok().and_then(|mut s| s.pending_file.take()) {
            if let Ok(bytes) = std::fs::read(&pf.path) {
                if let Some(enc) = aes_gcm_encrypt_v2(&keys.c2p, next_c2p_seq(), "c2p", "/file", &bytes) {
                    let safe_hdr_name = sanitize_filename(&pf.name);
                    let hdr = format!("HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nX-PL-Enc: 2\r\nX-File-Name: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", safe_hdr_name, enc.len());
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&enc);
                    return;
                }
            }
        }
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    } else {
        let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }
}

fn parse_sync_payload(text: &str, peer_ip: &str, state: &Arc<Mutex<PhoneState>>) {
    let (mut name, mut battery, mut charging) = (String::new(), -1, false);
    let (mut dnd, mut ringer) = (false, String::from("Sound"));
    let (mut cam_active, mut cam_lens, mut cam_torch) = (false, String::from("Back"), false);
    let (mut cam_rot, mut cam_user_rot) = (None::<i32>, None::<i32>);
    let mut media = MediaState::default();
    let (mut notifs, mut messages, mut calls, mut contacts) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());

    for line in text.lines() {
        if let Some(v) = line.strip_prefix("name=") { name = v.trim().to_string(); }
        else if let Some(v) = line.strip_prefix("battery=") { if let Ok(n) = v.trim().parse::<i32>() { battery = n.clamp(0, 100); } }
        else if let Some(v) = line.strip_prefix("charging=") { charging = v.trim() == "1" || v.trim().eq_ignore_ascii_case("true"); }
        else if let Some(v) = line.strip_prefix("dnd=") { dnd = v.trim() == "1" || v.trim().eq_ignore_ascii_case("true"); }
        else if let Some(v) = line.strip_prefix("ringer=") {
            let r = v.trim();
            if !r.is_empty() { ringer = r.to_string(); }
        } else if let Some(v) = line.strip_prefix("camera=") {
            cam_active = v.trim() == "1";
        } else if let Some(v) = line.strip_prefix("camera_lens=") {
            let l = v.trim();
            if !l.is_empty() { cam_lens = l.to_string(); }
        } else if let Some(v) = line.strip_prefix("torch=") {
            cam_torch = v.trim() == "1";
        } else if let Some(v) = line.strip_prefix("camera_rot=") {
            cam_rot = v.trim().parse::<i32>().ok();
        } else if let Some(v) = line.strip_prefix("camera_user_rot=") {
            cam_user_rot = v.trim().parse::<i32>().ok();
        } else if let Some(v) = line.strip_prefix("media=") {
            let p: Vec<&str> = v.splitn(4, '\t').collect();
            if p.len() == 4 {
                media = MediaState {
                    playing: p[0].trim() == "1",
                    app: p[1].trim().to_string(),
                    title: p[2].trim().to_string(),
                    artist: p[3].trim().to_string(),
                };
            }
        } else if let Some(v) = line.strip_prefix("notif=") {
            let p: Vec<&str> = v.splitn(6, '\t').collect();
            if p.len() >= 6 {
                notifs.push(NotificationItem {
                    key: p[0].trim().into(), app: p[1].trim().into(), title: p[2].trim().into(),
                    body: p[3].trim().into(), can_reply: p[4].trim() == "1", time_str: p[5].trim().into(),
                });
            } else if p.len() == 4 {
                notifs.push(NotificationItem {
                    key: p[0].trim().into(), app: p[1].trim().into(), title: p[2].trim().into(),
                    body: p[3].trim().into(), can_reply: false, time_str: String::new(),
                });
            } else if p.len() == 3 {
                notifs.push(NotificationItem {
                    key: String::new(), app: p[0].trim().into(), title: p[1].trim().into(),
                    body: p[2].trim().into(), can_reply: false, time_str: String::new(),
                });
            }
        } else if let Some(v) = line.strip_prefix("sms=") {
            let p: Vec<&str> = v.splitn(6, '\t').collect();
            if p.len() >= 4 {
                let address = p[0].trim().to_string();
                let sender = if p[1].trim().is_empty() { address.clone() } else { p[1].trim().to_string() };
                let is_me = p[2].trim() == "1";
                let body = p[3].trim().to_string();
                let time_str = if p.len() >= 5 { p[4].trim().to_string() } else { String::new() };
                let date_sec = if p.len() >= 6 { p[5].trim().parse().unwrap_or(0) } else { 0 };
                if !address.is_empty() && !body.is_empty() {
                    messages.push(MessageItem { address, sender, body, is_me, time_str, date_sec });
                }
            }
        } else if let Some(v) = line.strip_prefix("call=") {
            let p: Vec<&str> = v.splitn(5, '\t').collect();
            if p.len() >= 4 {
                let number = p[0].trim().to_string();
                let cname = if p[1].trim().is_empty() { number.clone() } else { p[1].trim().to_string() };
                let time_str = if p.len() >= 5 { p[4].trim().to_string() } else { String::new() };
                if !number.is_empty() {
                    calls.push(CallItem { number, name: cname, call_type: p[2].trim().into(), duration_s: p[3].trim().parse().unwrap_or(0), time_str });
                }
            }
        } else if let Some(v) = line.strip_prefix("contact=") {
            let p: Vec<&str> = v.splitn(2, '\t').collect();
            if p.len() == 2 {
                let cname = p[0].trim().to_string();
                let cnum = p[1].trim().to_string();
                if !cname.is_empty() && !cnum.is_empty() {
                    contacts.push(ContactItem { name: cname, number: cnum });
                }
            }
        }
    }

    if let Ok(mut s) = state.lock() {
        s.transport = Transport::WifiApp;
        if !name.is_empty() { s.device_name = name; }
        s.wifi_ip = peer_ip.to_string();
        s.wifi_last_seen = Some(Instant::now());
        if battery >= 0 { s.battery_pct = battery; }
        s.charging = charging;
        s.dnd_enabled = dnd;
        s.ringer_mode = ringer;
        s.camera_active = cam_active;
        s.camera_lens = cam_lens;
        s.camera_torch = cam_torch;
        if let Some(r) = cam_rot { s.camera_auto_rot = r; }
        if let Some(ur) = cam_user_rot { s.camera_user_rot = ur; }
        s.media = media;
        s.notifications = notifs;
        s.messages = messages;
        s.calls = calls;
        if !contacts.is_empty() {
            s.contacts = contacts;
        }
        s.status_line = format!("Connected over Wi-Fi ({peer_ip})");
    }
}

pub fn poll_adb_once(state: &Arc<Mutex<PhoneState>>) {
    if state.lock().ok().is_some_and(|s| s.wifi_is_fresh()) { return; }
    let Some(adb) = find_adb() else { return };
    let Some(devs_out) = run_adb(&adb, &["devices", "-l"]) else { return };
    let (mut serial, mut model) = (String::new(), String::new());
    for line in devs_out.lines().skip(1) {
        let line = line.trim();
        if line.is_empty() || (!line.contains("\tdevice") && !line.contains(" device ")) { continue; }
        let mut parts = line.split_whitespace();
        if let Some(ser) = parts.next() { serial = ser.to_string(); }
        for tok in parts { if let Some(m) = tok.strip_prefix("model:") { model = m.replace('_', " "); } }
        if !serial.is_empty() { break; }
    }
    if serial.is_empty() { return; }
    if model.is_empty() {
        model = run_adb(&adb, &["-s", &serial, "shell", "getprop", "ro.product.model"]).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).unwrap_or_else(|| serial.clone());
    }
    let (mut battery_pct, mut charging) = (-1, false);
    if let Some(bat) = run_adb(&adb, &["-s", &serial, "shell", "dumpsys", "battery"]) {
        for line in bat.lines() {
            let l = line.trim();
            if let Some(v) = l.strip_prefix("level:") { if let Ok(n) = v.trim().parse::<i32>() { battery_pct = n.clamp(0, 100); } }
            else if l.starts_with("AC powered: true") || l.starts_with("USB powered: true") || l.starts_with("Wireless powered: true") { charging = true; }
        }
    }
    if let Ok(mut s) = state.lock() {
        if s.wifi_is_fresh() { return; }
        s.adb_available = true;
        s.transport = Transport::Adb;
        s.device_name = model;
        s.device_serial = serial.clone();
        s.battery_pct = battery_pct;
        s.charging = charging;
        s.status_line = format!("Connected via ADB ({serial})");
    }
}

pub fn spawn_kde_connect_discovery(state: Arc<Mutex<PhoneState>>) {
    std::thread::spawn(move || {
        let Ok(sock) = UdpSocket::bind(("0.0.0.0", KDE_PORT)).or_else(|_| UdpSocket::bind(("0.0.0.0", 0))) else { return };
        let _ = sock.set_broadcast(true);
        let _ = sock.set_read_timeout(Some(Duration::from_millis(600)));
        let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WinRust-PC".to_string());
        let identity = format!("{{\"id\":1,\"type\":\"kdeconnect.identity\",\"body\":{{\"deviceId\":\"winrust_phonelink_{}\",\"deviceName\":\"{} (PhoneLink Rust)\",\"deviceType\":\"desktop\",\"protocolVersion\":7,\"tcpPort\":{}}}}}\n", host.to_lowercase(), host, KDE_PORT);
        let mut last_bcast = Instant::now() - Duration::from_secs(60);
        let mut buf = [0u8; 4096];
        loop {
            if last_bcast.elapsed() >= Duration::from_secs(8) {
                let _ = sock.send_to(identity.as_bytes(), SocketAddr::from(([255, 255, 255, 255], KDE_PORT)));
                last_bcast = Instant::now();
            }
            if let Ok((n, src)) = sock.recv_from(&mut buf) {
                if let Ok(txt) = std::str::from_utf8(&buf[..n]) {
                    if txt.contains("kdeconnect.identity") && !txt.contains("winrust_phonelink_") {
                        let ip = src.ip().to_string();
                        if let Ok(mut s) = state.lock() {
                            if !s.kde_devices.iter().any(|d| d.ip == ip) {
                                s.kde_devices.push(KdeDevice { id: ip.clone(), name: "KDE Connect Device".into(), ip: ip.clone(), last_seen: Instant::now() });
                            }
                        }
                    }
                }
            }
            if let Ok(mut s) = state.lock() { s.kde_devices.retain(|d| d.last_seen.elapsed() < Duration::from_secs(60)); }
        }
    });
}

fn queue_wifi_cmd(state: &Arc<Mutex<PhoneState>>, cmd: String) -> bool {
    let (fresh, is_owner) = state.lock().ok().map(|s| (s.wifi_is_fresh(), s.is_server_owner)).unwrap_or((false, false));
    if !fresh { return false; }
    if is_owner { state.lock().ok().map(|mut s| s.pending_cmds.push_back(cmd)).is_some() } else { forward_cmd_to_local_daemon(&cmd) }
}

pub fn action_send_sms(state: &Arc<Mutex<PhoneState>>, number: &str, body: &str) -> String {
    let (num, msg) = (number.trim(), body.trim().replace(['\t', '\r', '\n'], " "));
    if num.is_empty() || msg.is_empty() { return "Enter a phone number and message".into(); }
    if queue_wifi_cmd(state, format!("sms:{num}\t{msg}")) {
        if let Ok(mut s) = state.lock() {
            let sender = s.messages.iter().find(|m| norm_addr(&m.address) == norm_addr(num)).map(|m| m.sender.clone()).unwrap_or_else(|| num.into());
            s.messages.insert(0, MessageItem { address: num.into(), sender, body: msg, is_me: true, time_str: "Now".into(), date_sec: unix_now_secs() });
        }
        return format!("Sent SMS to {num}");
    }
    "Connect PhoneLink Companion over Wi-Fi to send SMS".into()
}

pub fn action_place_call(state: &Arc<Mutex<PhoneState>>, number: &str) -> String {
    let num = number.trim();
    if num.is_empty() { return "Enter a phone number to call".into(); }
    if queue_wifi_cmd(state, format!("call:{num}")) { return format!("Calling {num} on your phone..."); }
    "Connect phone via Wi-Fi to place calls".into()
}

pub fn action_dismiss_notif(state: &Arc<Mutex<PhoneState>>, key: &str) -> String {
    if !key.is_empty() && queue_wifi_cmd(state, format!("dismiss:{key}")) {
        if let Ok(mut s) = state.lock() { s.notifications.retain(|n| n.key != key); }
        return "Dismissed notification".into();
    }
    "Connect over Wi-Fi to dismiss notifications".into()
}

pub fn action_clear_all_notifs(state: &Arc<Mutex<PhoneState>>) -> String {
    if queue_wifi_cmd(state, "clear_notifs".into()) {
        if let Ok(mut s) = state.lock() { s.notifications.clear(); }
        return "Cleared all notifications".into();
    }
    "Connect over Wi-Fi to clear notifications".into()
}

pub fn action_reply_notif(state: &Arc<Mutex<PhoneState>>, key: &str, reply: &str) -> String {
    let text = reply.trim().replace(['\t', '\r', '\n'], " ");
    if key.is_empty() || text.is_empty() { return "Type a reply first".into(); }
    if queue_wifi_cmd(state, format!("reply:{key}\t{text}")) {
        return "Sent reply to notification".into();
    }
    "Connect over Wi-Fi to reply".into()
}

pub fn action_toggle_dnd(state: &Arc<Mutex<PhoneState>>) -> String {
    if queue_wifi_cmd(state, "dnd:toggle".into()) {
        if let Ok(mut s) = state.lock() {
            s.dnd_enabled = !s.dnd_enabled;
            return if s.dnd_enabled { "Do Not Disturb: On".into() } else { "Do Not Disturb: Off".into() };
        }
    }
    "Connect over Wi-Fi to toggle Do Not Disturb".into()
}

pub fn action_cycle_ringer(state: &Arc<Mutex<PhoneState>>) -> String {
    if queue_wifi_cmd(state, "ringer:cycle".into()) {
        if let Ok(mut s) = state.lock() {
            s.ringer_mode = match s.ringer_mode.as_str() {
                "Sound" => "Vibrate".into(),
                "Vibrate" => "Silent".into(),
                _ => "Sound".into(),
            };
            return format!("Ringer: {}", s.ringer_mode);
        }
    }
    "Connect over Wi-Fi to change ringer".into()
}

pub fn action_media_cmd(state: &Arc<Mutex<PhoneState>>, which: &str) -> String {
    if queue_wifi_cmd(state, format!("media:{which}")) {
        if which == "play_pause" {
            if let Ok(mut s) = state.lock() { s.media.playing = !s.media.playing; }
        }
        return match which {
            "prev" => "Previous track".into(),
            "next" => "Next track".into(),
            _ => "Play / Pause".into(),
        };
    }
    "Connect over Wi-Fi for media controls".into()
}

pub fn action_push_file(state: &Arc<Mutex<PhoneState>>, path: &str) -> String {
    let (fresh, is_owner) = state.lock().ok().map(|s| (s.wifi_is_fresh(), s.is_server_owner)).unwrap_or((false, false));
    if fresh {
        let fname = std::path::Path::new(path).file_name().and_then(|x| x.to_str()).unwrap_or("file").to_string();
        if is_owner {
            if let Ok(mut s) = state.lock() {
                s.pending_file = Some(PendingFile { name: fname.clone(), path: PathBuf::from(path) });
                s.pending_cmds.push_back(format!("file:{fname}"));
            }
            return format!("Sending {fname} over Wi-Fi...");
        } else if forward_cmd_to_local_daemon(&format!("localfile:{path}")) {
            return format!("Sending {fname} over Wi-Fi...");
        }
    }
    if let Some(adb) = find_adb() {
        let serial = state.lock().ok().map(|s| s.device_serial.clone()).unwrap_or_default();
        if !serial.is_empty() && run_adb(&adb, &["-s", &serial, "push", path, "/sdcard/Download/"]).is_some() {
            return "Sent file via ADB → /sdcard/Download/".into();
        }
    }
    "Connect phone via Wi-Fi or ADB to send files".into()
}

pub fn action_screenshot(state: &Arc<Mutex<PhoneState>>) -> String {
    let Some(adb) = find_adb() else { return "ADB not found".into() };
    let serial = state.lock().ok().map(|s| s.device_serial.clone()).unwrap_or_default();
    if serial.is_empty() { return "Plug in via USB/Wireless ADB for screenshot".into(); }
    let Ok(out) = Command::new(&adb).args(["-s", &serial, "exec-out", "screencap", "-p"]).creation_flags(CREATE_NO_WINDOW).output() else { return "Screenshot failed".into() };
    if !out.status.success() || out.stdout.len() < 100 { return "Screenshot failed".into(); }
    let pics = std::env::var("USERPROFILE").map(|h| PathBuf::from(h).join("Pictures")).unwrap_or_else(|_| PathBuf::from("."));
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let dest = pics.join(format!("PhoneLink_{ts}.png"));
    if std::fs::write(&dest, &out.stdout).is_ok() {
        let op: Vec<u16> = "open\0".encode_utf16().collect();
        let target: Vec<u16> = dest.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            );
        }
        return format!("Saved {}", dest.file_name().unwrap_or_default().to_string_lossy());
    }
    "Could not write screenshot".into()
}

pub fn action_ring_phone(state: &Arc<Mutex<PhoneState>>) -> String {
    if queue_wifi_cmd(state, "ring".into()) { return "Ringing phone over Wi-Fi!".into(); }
    "Connect phone via Wi-Fi to ring".into()
}

pub fn action_start_pairing(state: &Arc<Mutex<PhoneState>>) -> String {
    let is_owner = state.lock().ok().map(|s| s.is_server_owner).unwrap_or(false);
    if is_owner {
        if let Ok(mut s) = state.lock() {
            s.pair_pin = generate_pin();
            s.pair_ecdh = EcdhKeyPair::generate();
            s.pending_sas = None;
            s.pair_until = Some(Instant::now() + Duration::from_secs(180));
            s.pair_attempts_by_ip.clear();
            return "Pairing open — scan QR or tap Pair on phone".into();
        }
    } else if forward_cmd_to_local_daemon("pair:open") {
        let _ = pull_local_daemon_state(state);
        return "Pairing open — scan QR or tap Pair on phone".into();
    }
    "Could not open pairing window".into()
}

pub fn action_approve_sas(state: &Arc<Mutex<PhoneState>>, expected_sas: &str) -> String {
    let sas = expected_sas.trim();
    if sas.len() != 6 { return "No pending pairing code".into(); }
    let is_owner = state.lock().ok().map(|s| s.is_server_owner).unwrap_or(false);
    if is_owner {
        if let Ok(mut s) = state.lock() {
            if let Some(ref mut ps) = s.pending_sas {
                if ps.created.elapsed() < Duration::from_secs(120) && constant_time_eq(&ps.sas, sas) {
                    ps.approved = true;
                    return "Approved phone pairing!".into();
                }
            }
        }
    } else if forward_cmd_to_local_daemon(&format!("pair:approve_sas:{sas}")) {
        if let Ok(mut s) = state.lock() { s.pending_sas_remote.clear(); }
        return "Approved phone pairing!".into();
    }
    "No matching pending pairing request".into()
}

pub fn action_deny_sas(state: &Arc<Mutex<PhoneState>>) -> String {
    let is_owner = state.lock().ok().map(|s| s.is_server_owner).unwrap_or(false);
    if is_owner {
        if let Ok(mut s) = state.lock() {
            s.pending_sas = None;
            return "Denied pairing request".into();
        }
    } else if forward_cmd_to_local_daemon("pair:deny_sas") {
        if let Ok(mut s) = state.lock() { s.pending_sas_remote.clear(); }
        return "Denied pairing request".into();
    }
    "No pending pairing request".into()
}

pub fn action_unpair_phone(state: &Arc<Mutex<PhoneState>>) -> String {
    let is_owner = state.lock().ok().map(|s| s.is_server_owner).unwrap_or(false);
    if is_owner {
        if let Ok(mut s) = state.lock() {
            s.pair_cfg.unpair_and_rotate();
            s.pair_pin = generate_pin();
            s.pair_ecdh = EcdhKeyPair::generate();
            s.pending_sas = None;
            s.pair_until = Some(Instant::now() + Duration::from_secs(180));
            s.pair_attempts_by_ip.clear();
            s.p2c_replay.reset();
            s.cam_replay.reset();
            s.transport = Transport::None;
            s.wifi_last_seen = None;
            s.status_line = "Unpaired — key rotated".into();
            return "Key rotated! Scan new QR to pair".into();
        }
    } else if forward_cmd_to_local_daemon("pair:unpair") {
        let _ = pull_local_daemon_state(state);
        return "Unpaired & rotated encryption key".into();
    }
    "Could not unpair".into()
}

pub fn action_send_clipboard(state: &Arc<Mutex<PhoneState>>, text: &str) -> String {
    if text.trim().is_empty() { return "PC clipboard is empty".into(); }
    let one_line = text.replace(['\r', '\n'], " ");
    if queue_wifi_cmd(state, format!("clipboard:{one_line}")) { return "Sent clipboard over Wi-Fi!".into(); }
    "Connect phone via Wi-Fi to sync clipboard".into()
}

pub fn pull_local_camera_frame(state: &Arc<Mutex<PhoneState>>) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], WIFI_SYNC_PORT)), Duration::from_millis(300)) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(600)));
    let req = format!("GET /camera_latest.jpg HTTP/1.1\r\nHost: localhost\r\nX-PL-Local-Token: {}\r\nConnection: close\r\n\r\n", local_token());
    if stream.write_all(req.as_bytes()).is_err() { return false; }
    let mut buf = Vec::new();
    let _ = stream.read_to_end(&mut buf);
    let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { return false };
    let body = &buf[pos + 4..];
    if body.len() < 100 { return false; }
    if let Ok(mut s) = state.lock() {
        if s.camera_jpeg.len() != body.len() || s.camera_jpeg.first() != body.first() {
            s.camera_jpeg = body.to_vec();
            s.camera_seq = s.camera_seq.wrapping_add(1);
            return true;
        }
    }
    false
}

pub fn action_camera_toggle(state: &Arc<Mutex<PhoneState>>) -> String {
    let active = state.lock().ok().map(|s| s.camera_active).unwrap_or(false);
    let cmd = if active { "camera:stop" } else { "camera:start" };
    if queue_wifi_cmd(state, cmd.into()) {
        if let Ok(mut s) = state.lock() { s.camera_active = !active; }
        return if active { "Stopping Phone Camera...".into() } else { "Starting Phone Camera...".into() };
    }
    "Connect phone over Wi-Fi for Camera Link".into()
}

pub fn action_camera_switch(state: &Arc<Mutex<PhoneState>>) -> String {
    if queue_wifi_cmd(state, "camera:switch".into()) {
        if let Ok(mut s) = state.lock() {
            s.camera_lens = if s.camera_lens == "Back" { "Front".into() } else { "Back".into() };
            return format!("Switched to {} camera", s.camera_lens);
        }
    }
    "Connect phone over Wi-Fi to switch lens".into()
}

pub fn action_camera_torch(state: &Arc<Mutex<PhoneState>>) -> String {
    if queue_wifi_cmd(state, "camera:torch".into()) {
        if let Ok(mut s) = state.lock() {
            s.camera_torch = !s.camera_torch;
            return if s.camera_torch { "Flashlight: On".into() } else { "Flashlight: Off".into() };
        }
    }
    "Connect phone over Wi-Fi to toggle flashlight".into()
}

pub fn action_camera_rotate(state: &Arc<Mutex<PhoneState>>) -> String {
    let (new_rot, is_owner, jpg, total_rot) = if let Ok(mut s) = state.lock() {
        s.camera_user_rot = (s.camera_user_rot + 90) % 360;
        s.camera_seq = s.camera_seq.wrapping_add(1);
        (s.camera_user_rot, s.is_server_owner, s.camera_jpeg.clone(), s.total_camera_rot())
    } else {
        return "Rotate failed".into();
    };
    if is_owner {
        if !jpg.is_empty() { push_frame_to_shm(&jpg, total_rot); }
    } else {
        let _ = forward_cmd_to_local_daemon(&format!("camrot:{new_rot}"));
    }
    format!("Rotation: {total_rot}° (Auto + {new_rot}°)")
}

pub fn action_camera_snapshot(state: &Arc<Mutex<PhoneState>>) -> String {
    let jpg = state.lock().ok().map(|s| s.camera_jpeg.clone()).unwrap_or_default();
    if jpg.len() < 100 { return "Start Camera Link first to take a snapshot".into(); }
    let pics = std::env::var("USERPROFILE").map(|h| PathBuf::from(h).join("Pictures")).unwrap_or_else(|_| PathBuf::from("."));
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let dest = pics.join(format!("PhoneLink_Cam_{ts}.jpg"));
    if std::fs::write(&dest, &jpg).is_ok() {
        let op: Vec<u16> = "open\0".encode_utf16().collect();
        let target: Vec<u16> = dest.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            );
        }
        return format!("Saved {}", dest.file_name().unwrap_or_default().to_string_lossy());
    }
    "Failed to save snapshot".into()
}

pub fn action_fetch_full_photo(state: &Arc<Mutex<PhoneState>>, name: &str) -> String {
    if name.trim().is_empty() { return "No photo selected".into(); }
    if full_photo_path(name).is_some() { return "Full-res photo ready".into(); }
    if queue_wifi_cmd(state, format!("photo_full:{name}")) {
        return "Fetching full-res photo...".into();
    }
    "Connect phone over Wi-Fi for full-res".into()
}

pub fn action_save_photo_to_pc(name: &str, thumb_path: &str) -> String {
    let src = full_photo_path(name).unwrap_or_else(|| PathBuf::from(thumb_path));
    let safe_name = sanitize_filename(name);
    let dest = unique_dest_path(&downloads_phonelink_dir(), &safe_name);
    if std::fs::copy(&src, &dest).is_ok() {
        write_motw(&dest);
        let saved = dest.file_name().and_then(|n| n.to_str()).unwrap_or(&safe_name);
        return format!("Saved {saved} to Downloads\\PhoneLink");
    }
    "Failed to save photo".into()
}
