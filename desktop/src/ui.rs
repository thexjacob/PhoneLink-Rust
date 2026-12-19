use std::collections::HashMap;
use std::ptr;

use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Graphics::GdiPlus::*;

use crate::camera::{apply_rotation, is_vcam_registered, load_image_from_jpeg_bytes};
use crate::phone::{full_photo_path, local_lan_ipv4, norm_addr, ContactItem, PhoneState};
use crate::qr::encode_qr_v5_l;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct AppSettings {
    pub start_menu_pane: bool,
    pub quick_settings_pane: bool,
    pub follow_winrust_theme: bool,
    pub run_at_startup: bool,
    pub minimize_to_tray: bool,
    pub windows_notifs: bool,
    pub auto_clipboard: bool,
    pub hide_old_unnamed: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            start_menu_pane: true,
            quick_settings_pane: false,
            follow_winrust_theme: true,
            run_at_startup: true,
            minimize_to_tray: true,
            windows_notifs: true,
            auto_clipboard: true,
            hide_old_unnamed: false,
        }
    }
}

impl AppSettings {
    fn path() -> std::path::PathBuf {
        let base = std::env::var("LOCALAPPDATA")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| std::path::PathBuf::from("."));
        let dir = base.join(r"Programs\PhoneLink Rust");
        let _ = std::fs::create_dir_all(&dir);
        dir.join("settings.txt")
    }

    pub fn load() -> Self {
        let mut s = Self::default();
        if let std::result::Result::Ok(txt) = std::fs::read_to_string(Self::path()) {
            for line in txt.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    let on = v.trim() == "1" || v.trim().eq_ignore_ascii_case("true");
                    match k.trim() {
                        "start_menu_pane" => s.start_menu_pane = on,
                        "quick_settings_pane" => s.quick_settings_pane = on,
                        "follow_winrust_theme" => s.follow_winrust_theme = on,
                        "run_at_startup" => s.run_at_startup = on,
                        "minimize_to_tray" => s.minimize_to_tray = on,
                        "windows_notifs" => s.windows_notifs = on,
                        "auto_clipboard" => s.auto_clipboard = on,
                        "hide_old_unnamed" => s.hide_old_unnamed = on,
                        _ => {}
                    }
                }
            }
        }
        s
    }

    pub fn save(&self) {
        let txt = format!(
            "start_menu_pane={}\nquick_settings_pane={}\nfollow_winrust_theme={}\nrun_at_startup={}\nminimize_to_tray={}\nwindows_notifs={}\nauto_clipboard={}\nhide_old_unnamed={}\n",
            if self.start_menu_pane { 1 } else { 0 },
            if self.quick_settings_pane { 1 } else { 0 },
            if self.follow_winrust_theme { 1 } else { 0 },
            if self.run_at_startup { 1 } else { 0 },
            if self.minimize_to_tray { 1 } else { 0 },
            if self.windows_notifs { 1 } else { 0 },
            if self.auto_clipboard { 1 } else { 0 },
            if self.hide_old_unnamed { 1 } else { 0 },
        );
        let _ = std::fs::write(Self::path(), txt);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MsgCategory {
    All,
    Personal,
    Codes,
    Promo,
}

impl MsgCategory {
    pub fn label(self) -> &'static str {
        match self {
            MsgCategory::All => "All",
            MsgCategory::Personal => "Personal",
            MsgCategory::Codes => "Codes",
            MsgCategory::Promo => "Promo",
        }
    }
}

/// Extracts a 4-8 digit security/2FA/OTP code from a message if OTP context is present.
pub fn extract_otp_code(text: &str) -> Option<String> {
    let low = text.to_ascii_lowercase();
    let has_otp_hint = [
        "code", "otp", "pin", "verify", "verification", "passcode", "security",
        "login", "log in", "sign in", "sign-in", "2fa", "auth", "one-time",
        "one time", "confirm", "g-", "token", "mfa",
    ]
    .iter()
    .any(|kw| low.contains(kw));
    if !has_otp_hint {
        return None;
    }

    for raw_tok in text.split(|c: char| c.is_whitespace() || matches!(c, ':' | '.' | ',' | ';' | '(' | ')' | '[' | ']' | '"' | '\'' | '!' | '?')) {
        let tok = raw_tok.trim();
        if tok.is_empty() || tok.starts_with('$') || tok.starts_with('+') {
            continue;
        }
        // Handle Google-style "G-123456"
        if let Some(rest) = tok.strip_prefix("G-").or_else(|| tok.strip_prefix("g-")) {
            if (4..=8).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_digit()) {
                return Some(rest.to_string());
            }
        }
        // Handle hyphenated "123-456"
        if let Some((a, b)) = tok.split_once('-') {
            if a.len() == 3 && b.len() == 3 && a.bytes().all(|x| x.is_ascii_digit()) && b.bytes().all(|x| x.is_ascii_digit()) {
                return Some(format!("{a}{b}"));
            }
        }
        // Standalone 4-8 digit code (skip obvious years 2020-2035)
        if (4..=8).contains(&tok.len()) && tok.bytes().all(|b| b.is_ascii_digit()) {
            if tok.len() == 4 {
                if let std::result::Result::Ok(yr) = tok.parse::<u32>() {
                    if (2020..=2035).contains(&yr) {
                        continue;
                    }
                }
            }
            return Some(tok.to_string());
        }
    }
    None
}

pub fn classify_thread(addr: &str, sender: &str, body: &str) -> MsgCategory {
    if extract_otp_code(body).is_some() {
        return MsgCategory::Codes;
    }
    let digits: String = addr.chars().filter(|c| c.is_ascii_digit()).collect();
    let is_shortcode = !digits.is_empty() && digits.len() <= 6;
    let is_alphanum_sender = digits.len() < 7 && addr.chars().any(|c| c.is_ascii_alphabetic());
    let has_contact_name = !sender.is_empty() && sender != addr;

    let low = body.to_ascii_lowercase();
    let has_promo_marker = [
        "reply stop", "text stop", "stop to opt", "opt out", "opt-out", "unsubscribe",
        "msg&data", "msg & data", "data rates may apply", "% off", "promo", "offer expires",
        "use code", "do not reply", "noreply", "no-reply", "auto-pay", "autopay",
        "your order", "has shipped", "out for delivery", "delivered", "appointment reminder",
        "reply y to", "reply c to", "confirm your appointment",
    ]
    .iter()
    .any(|kw| low.contains(kw));

    if has_promo_marker || ((is_shortcode || is_alphanum_sender) && !has_contact_name) {
        MsgCategory::Promo
    } else {
        MsgCategory::Personal
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AppTab {
    Notifications,
    Messages,
    Calls,
    Contacts,
    Photos,
    Camera,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FocusField {
    None,
    Search,
    NotifReply,
    SmsTo,
    SmsBody,
    CallNumber,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ControlId {
    // Sidebar nav
    TabNotifications,
    TabMessages,
    TabCalls,
    TabContacts,
    TabPhotos,
    TabCamera,
    TabSettings,
    // Sidebar 2x3 quick tiles
    TileDnd,
    TileRinger,
    TileClipboard,
    TileFindPhone,
    TileSendFiles,
    TileScreenshot,
    // Sidebar Now Playing
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    // Master list & detail actions
    SearchInput,
    ClearAllNotifs,
    NotifRow(usize),
    NotifPinBtn,
    NotifDismissBtn,
    NotifCopyCodeBtn,
    NotifReplyInput,
    NotifReplySendBtn,
    MsgCat(MsgCategory),
    SmsNewBtn,
    SmsRow(usize),
    SmsToInput,
    SmsBodyInput,
    SmsAttachBtn,
    SmsSendBtn,
    SmsCopyCodeBtn,
    HeaderCallBtn,
    CallRow(usize),
    CallDialpadToggle,
    CallNumberInput,
    CallDialBtn,
    CallDetailCallBtn,
    CallDetailMsgBtn,
    CallDetailCopyBtn,
    DialKey(char),
    ContactRow(usize),
    ContactCallBtn,
    ContactMsgBtn,
    PhotoTile(usize),
    PhotoCloseBtn,
    PhotoCopyBtn,
    PhotoSaveBtn,
    PhotoOpenExtBtn,
    // Camera Link controls
    CamToggle,
    CamSwitchLens,
    CamToggleTorch,
    CamRotate,
    CamSnapshot,
    CamCopyUrl,
    PairPhone,
    UnpairPhone,
    ApproveSas,
    DenySas,
    // Settings toggles
    ToggleStartPane,
    ToggleQuickPane,
    ToggleWinRustTheme,
    ToggleRunAtStartup,
    ToggleMinimizeToTray,
    ToggleWindowsNotifs,
    ToggleAutoClipboard,
    ToggleHideOldUnnamed,
    // Side-pane specific
    OpenFullApp,
    Refresh,
}

#[derive(Clone, Copy, Debug)]
pub struct HitRect {
    pub id: ControlId,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl HitRect {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WinRustTheme {
    pub bg: u32,
    pub line: u32,
    pub hover: u32,
    pub active: u32,
    pub accent: u32,
    pub text: u32,
    pub dim: u32,
    pub square: bool,
    pub light: bool,
    pub glass: bool,
}

impl WinRustTheme {
    pub fn load() -> Self {
        let dir = std::env::var_os("ProgramData")
            .map(|p| std::path::PathBuf::from(p).join("WinRust"));
        let read = |name: &str| -> String {
            dir.as_ref()
                .and_then(|d| std::fs::read_to_string(d.join(name)).ok())
                .unwrap_or_default()
        };

        let style_raw = read("style.txt").trim().to_ascii_lowercase();
        let glass_txt = read("glass.txt");
        let mut mac_light = false;
        for line in glass_txt.lines() {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim().eq_ignore_ascii_case("appearance") && v.trim() == "2" {
                    mac_light = true;
                }
            }
        }

        let c = |r: u8, g: u8, b: u8| argb(255, r, g, b);
        let mut t = match style_raw.as_str() {
            "terminal" => Self {
                bg: c(8, 11, 9), line: c(30, 48, 35), hover: c(16, 28, 20), active: c(22, 38, 27),
                accent: c(74, 222, 128), text: c(204, 232, 212), dim: c(98, 132, 108),
                square: true, light: false, glass: false,
            },
            "dock" => Self {
                bg: c(17, 18, 25), line: c(40, 42, 56), hover: c(29, 31, 42), active: c(37, 40, 54),
                accent: c(124, 134, 255), text: c(240, 241, 246), dim: c(138, 142, 160),
                square: false, light: false, glass: false,
            },
            "tiling" => Self {
                bg: c(16, 17, 20), line: c(38, 40, 46), hover: c(27, 29, 34), active: c(35, 37, 43),
                accent: c(245, 182, 82), text: c(224, 226, 231), dim: c(120, 125, 138),
                square: false, light: false, glass: false,
            },
            "road" => Self {
                bg: c(247, 245, 240), line: c(226, 220, 207), hover: c(238, 233, 222), active: c(232, 225, 210),
                accent: c(176, 134, 52), text: c(28, 26, 22), dim: c(124, 117, 104),
                square: false, light: true, glass: false,
            },
            "ruby" => Self {
                bg: c(26, 7, 13), line: c(72, 22, 36), hover: c(46, 13, 24), active: c(60, 17, 31),
                accent: c(232, 52, 84), text: c(252, 238, 241), dim: c(178, 126, 139),
                square: false, light: false, glass: false,
            },
            "win98" => Self {
                bg: c(192, 192, 192), line: c(128, 128, 128), hover: c(212, 208, 200), active: c(160, 160, 160),
                accent: c(0, 0, 128), text: c(0, 0, 0), dim: c(64, 64, 64),
                square: true, light: true, glass: false,
            },
            "win7" => Self {
                bg: c(31, 58, 96), line: c(72, 108, 154), hover: c(58, 92, 138), active: c(74, 112, 160),
                accent: c(120, 190, 255), text: c(255, 255, 255), dim: c(176, 198, 226),
                square: false, light: false, glass: true,
            },
            "win11-light" => Self {
                bg: c(243, 243, 243), line: c(229, 229, 229), hover: c(234, 234, 234), active: c(214, 214, 214),
                accent: c(0, 103, 192), text: c(26, 26, 26), dim: c(97, 97, 97),
                square: false, light: true, glass: false,
            },
            "win11-dark" => Self {
                bg: c(32, 32, 32), line: c(59, 59, 59), hover: c(42, 42, 42), active: c(51, 51, 51),
                accent: c(96, 205, 255), text: c(255, 255, 255), dim: c(157, 157, 157),
                square: false, light: false, glass: false,
            },
            "oxid" | "macos" => {
                if mac_light {
                    Self {
                        bg: c(236, 238, 242), line: c(204, 206, 212), hover: c(224, 226, 231), active: c(212, 215, 221),
                        accent: c(0, 122, 255), text: c(28, 28, 30), dim: c(98, 100, 108),
                        square: false, light: true, glass: true,
                    }
                } else {
                    Self {
                        bg: c(30, 30, 32), line: c(62, 62, 66), hover: c(50, 50, 54), active: c(64, 64, 68),
                        accent: c(10, 132, 255), text: c(242, 242, 247), dim: c(152, 152, 158),
                        square: false, light: false, glass: true,
                    }
                }
            }
            _ => Self {
                bg: c(22, 22, 24), line: c(46, 46, 50), hover: c(36, 36, 40), active: c(44, 44, 49),
                accent: c(10, 132, 255), text: c(245, 245, 247), dim: c(142, 142, 147),
                square: false, light: false, glass: false,
            },
        };

        // Apply custom %ProgramData%\WinRust\colors.txt overrides if present
        let colors_txt = read("colors.txt");
        for part in colors_txt.split(|ch| ch == '\n' || ch == ';') {
            if let Some((k, v)) = part.split_once('=') {
                let hex = v.trim().trim_start_matches('#');
                if hex.len() == 6 {
                    if let std::result::Result::Ok(rgb) = u32::from_str_radix(hex, 16) {
                        let col = argb(255, ((rgb >> 16) & 0xFF) as u8, ((rgb >> 8) & 0xFF) as u8, (rgb & 0xFF) as u8);
                        match k.trim().to_ascii_lowercase().as_str() {
                            "bg" => t.bg = col,
                            "line" => t.line = col,
                            "hover" => t.hover = col,
                            "active" => t.active = col,
                            "accent" => t.accent = col,
                            "text" => t.text = col,
                            "dim" => t.dim = col,
                            _ => {}
                        }
                    }
                }
            }
        }
        t
    }

    pub fn on_accent(&self) -> u32 {
        let r = ((self.accent >> 16) & 0xFF) as f32;
        let g = ((self.accent >> 8) & 0xFF) as f32;
        let b = (self.accent & 0xFF) as f32;
        let lum = 0.299 * r + 0.587 * g + 0.114 * b;
        if lum > 165.0 { argb(255, 16, 16, 18) } else { argb(255, 255, 255, 255) }
    }
}

pub struct UiState {
    pub width: i32,
    pub height: i32,
    pub phys_width: i32,
    pub phys_height: i32,
    pub dpi_scale: f32,
    pub pane_mode: bool,
    pub settings: AppSettings,
    pub winrust_theme: WinRustTheme,
    pub active_tab: AppTab,
    pub msg_category: MsgCategory,
    pub hover_id: Option<ControlId>,
    pub focus: FocusField,
    pub search_query: String,
    pub selected_notif_key: String,
    pub notif_reply_text: String,
    pub selected_thread: String,
    pub sms_to: String,
    pub sms_body: String,
    pub selected_call_number: String,
    pub show_dialpad: bool,
    pub call_number: String,
    pub selected_contact_idx: usize,
    pub selected_photo_idx: Option<usize>,
    pub list_scroll: f32,
    pub chat_scroll: f32,
    pub toast: String,
    pub photo_cache: HashMap<String, *mut GpImage>,
    pub cam_img: *mut GpImage,
    pub cam_img_seq: u64,
    pub cam_img_rot: i32,
}

impl UiState {
    pub fn new(pane_mode: bool) -> Self {
        Self {
            width: if pane_mode { 316 } else { 1080 },
            height: if pane_mode { 640 } else { 700 },
            phys_width: if pane_mode { 316 } else { 1080 },
            phys_height: if pane_mode { 640 } else { 700 },
            dpi_scale: 1.0,
            pane_mode,
            settings: AppSettings::load(),
            winrust_theme: WinRustTheme::load(),
            active_tab: AppTab::Messages,
            msg_category: MsgCategory::All,
            hover_id: None,
            focus: FocusField::None,
            search_query: String::new(),
            selected_notif_key: String::new(),
            notif_reply_text: String::new(),
            selected_thread: String::new(),
            sms_to: String::new(),
            sms_body: String::new(),
            selected_call_number: String::new(),
            show_dialpad: false,
            call_number: String::new(),
            selected_contact_idx: 0,
            selected_photo_idx: None,
            list_scroll: 0.0,
            chat_scroll: 0.0,
            toast: String::new(),
            photo_cache: HashMap::new(),
            cam_img: ptr::null_mut(),
            cam_img_seq: 0,
            cam_img_rot: -1,
        }
    }

    pub fn get_or_load_photo(&mut self, path: &str) -> *mut GpImage {
        if let Some(&img) = self.photo_cache.get(path) {
            return img;
        }
        let w = wide_str(path);
        let mut img: *mut GpImage = ptr::null_mut();
        unsafe {
            GdipLoadImageFromFile(w.as_ptr(), &mut img);
        }
        if !img.is_null() {
            self.photo_cache.insert(path.to_string(), img);
        }
        img
    }

    pub fn filtered_threads(&self, phone: &PhoneState) -> Vec<(String, String, String, String)> {
        let q = self.search_query.trim().to_lowercase();
        let all = phone.sms_threads();
        let now_sec = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let cutoff = now_sec.saturating_sub(30 * 86400);
        all.into_iter()
            .filter(|(addr, sender, body, _)| {
                if self.settings.hide_old_unnamed && sender == addr {
                    let latest_ts = phone
                        .messages
                        .iter()
                        .find(|m| norm_addr(&m.address) == norm_addr(addr))
                        .map(|m| m.date_sec)
                        .unwrap_or(0);
                    if latest_ts > 0 && latest_ts < cutoff {
                        return false;
                    }
                }
                let cat_ok = match self.msg_category {
                    MsgCategory::All => true,
                    want => classify_thread(addr, sender, body) == want,
                };
                if !cat_ok {
                    return false;
                }
                if q.is_empty() || self.active_tab != AppTab::Messages {
                    return true;
                }
                addr.to_lowercase().contains(&q)
                    || sender.to_lowercase().contains(&q)
                    || body.to_lowercase().contains(&q)
            })
            .collect()
    }

    pub fn active_thread_otp(&self, phone: &PhoneState) -> Option<String> {
        if self.selected_thread.is_empty() {
            return None;
        }
        let conv = phone.conversation_for(&self.selected_thread);
        for m in conv.iter().rev().take(4) {
            if let Some(code) = extract_otp_code(&m.body) {
                return Some(code);
            }
        }
        None
    }

    pub fn active_notif_otp(&self, phone: &PhoneState) -> Option<String> {
        let n = phone
            .notifications
            .iter()
            .find(|x| x.key == self.selected_notif_key)
            .or_else(|| phone.notifications.first())?;
        extract_otp_code(&n.body).or_else(|| extract_otp_code(&n.title))
    }

    pub fn filtered_contacts<'a>(&self, phone: &'a PhoneState) -> Vec<&'a ContactItem> {
        let q = self.search_query.trim().to_lowercase();
        if q.is_empty() || self.active_tab != AppTab::Contacts {
            return phone.contacts.iter().collect();
        }
        phone
            .contacts
            .iter()
            .filter(|c| c.name.to_lowercase().contains(&q) || c.number.to_lowercase().contains(&q))
            .collect()
    }

    pub fn ordered_notifs(&self, phone: &PhoneState) -> Vec<usize> {
        let mut pinned = Vec::new();
        let mut rest = Vec::new();
        for (i, n) in phone.notifications.iter().enumerate() {
            if phone.is_pinned(&n.key) {
                pinned.push(i);
            } else {
                rest.push(i);
            }
        }
        pinned.extend(rest);
        pinned
    }

    pub fn layout_hits(&self, phone: &PhoneState) -> Vec<HitRect> {
        let mut hits = Vec::new();
        let w = self.width as f32;
        let h = self.height as f32;

        if self.pane_mode {
            // 2x2 Quick Tiles in WinRust side pane
            let tw = (w - 36.0) * 0.5;
            let ty = 74.0;
            hits.push(HitRect { id: ControlId::TileDnd, x: 14.0, y: ty, w: tw, h: 46.0 });
            hits.push(HitRect { id: ControlId::TileRinger, x: 22.0 + tw, y: ty, w: tw, h: 46.0 });
            hits.push(HitRect { id: ControlId::TileFindPhone, x: 14.0, y: ty + 54.0, w: tw, h: 46.0 });
            hits.push(HitRect { id: ControlId::TileSendFiles, x: 22.0 + tw, y: ty + 54.0, w: tw, h: 46.0 });

            // Clear All Notifications button beside "Recent Activity"
            hits.push(HitRect { id: ControlId::ClearAllNotifs, x: w - 82.0, y: 184.0, w: 68.0, h: 22.0 });

            // Media buttons in side pane (inline on right side of Now Playing bar)
            let my = h - 104.0;
            hits.push(HitRect { id: ControlId::MediaPrev, x: w - 108.0, y: my + 11.0, w: 28.0, h: 26.0 });
            hits.push(HitRect { id: ControlId::MediaPlayPause, x: w - 78.0, y: my + 11.0, w: 28.0, h: 26.0 });
            hits.push(HitRect { id: ControlId::MediaNext, x: w - 48.0, y: my + 11.0, w: 28.0, h: 26.0 });

            // Bottom Open App + Refresh
            hits.push(HitRect { id: ControlId::OpenFullApp, x: 14.0, y: h - 46.0, w: w - 68.0, h: 34.0 });
            hits.push(HitRect { id: ControlId::Refresh, x: w - 48.0, y: h - 46.0, w: 34.0, h: 34.0 });
            return hits;
        }

        // === 3-Column Full App Layout ===
        const SIDE_W: f32 = 248.0;
        const LIST_W: f32 = 272.0;

        // 0. Top-right Pair / Lock button in sidebar header
        hits.push(HitRect { id: ControlId::PairPhone, x: SIDE_W - 42.0, y: 18.0, w: 30.0, h: 30.0 });

        // 1. Left Sidebar: 2x3 Quick Control Tiles (icon over text, matching GitHub showcase)
        let tile_w = (SIDE_W - 32.0) * 0.5;
        let tile_h = 60.0;
        let tile_y0 = 76.0;
        let tiles = [
            (ControlId::TileDnd, 0, 0),
            (ControlId::TileRinger, 1, 0),
            (ControlId::TileClipboard, 0, 1),
            (ControlId::TileFindPhone, 1, 1),
            (ControlId::TileSendFiles, 0, 2),
            (ControlId::TileScreenshot, 1, 2),
        ];
        for (id, col, row) in tiles {
            let tx = 12.0 + col as f32 * (tile_w + 8.0);
            let ty = tile_y0 + row as f32 * (tile_h + 8.0);
            hits.push(HitRect { id, x: tx, y: ty, w: tile_w, h: tile_h });
        }

        // 2. Left Sidebar: Nav items
        let nav_y0 = tile_y0 + 3.0 * (tile_h + 8.0) + 10.0;
        let nav_items = [
            ControlId::TabNotifications,
            ControlId::TabMessages,
            ControlId::TabCalls,
            ControlId::TabContacts,
            ControlId::TabPhotos,
            ControlId::TabCamera,
            ControlId::TabSettings,
        ];
        for (i, id) in nav_items.iter().enumerate() {
            hits.push(HitRect { id: *id, x: 10.0, y: nav_y0 + i as f32 * 31.0, w: SIDE_W - 20.0, h: 28.0 });
        }

        // 3. Left Sidebar: Compact Bottom Now Playing card (inline controls on right)
        let media_y = h - 72.0;
        let btn_y = media_y + 17.0;
        hits.push(HitRect { id: ControlId::MediaPrev, x: SIDE_W - 94.0, y: btn_y, w: 24.0, h: 24.0 });
        hits.push(HitRect { id: ControlId::MediaPlayPause, x: SIDE_W - 68.0, y: btn_y, w: 24.0, h: 24.0 });
        hits.push(HitRect { id: ControlId::MediaNext, x: SIDE_W - 42.0, y: btn_y, w: 24.0, h: 24.0 });

        // 4. Middle Master List & Right Detail Pane
        let detail_x = SIDE_W + LIST_W;
        let detail_w = (w - detail_x).max(320.0);

        match self.active_tab {
            AppTab::Notifications => {
                hits.push(HitRect { id: ControlId::ClearAllNotifs, x: SIDE_W + LIST_W - 84.0, y: 14.0, w: 72.0, h: 26.0 });
                let ordered = self.ordered_notifs(phone);
                let mut ny = 56.0 - self.list_scroll;
                for (vis_idx, _) in ordered.iter().enumerate() {
                    if ny + 68.0 > 46.0 && ny < h - 8.0 {
                        hits.push(HitRect { id: ControlId::NotifRow(vis_idx), x: SIDE_W + 8.0, y: ny, w: LIST_W - 16.0, h: 66.0 });
                    }
                    ny += 72.0;
                }
                // Right detail top-right Pin, Dismiss & optional Copy Code buttons
                if self.active_notif_otp(phone).is_some() {
                    hits.push(HitRect { id: ControlId::NotifCopyCodeBtn, x: w - 216.0, y: 14.0, w: 122.0, h: 30.0 });
                }
                hits.push(HitRect { id: ControlId::NotifPinBtn, x: w - 84.0, y: 14.0, w: 30.0, h: 30.0 });
                hits.push(HitRect { id: ControlId::NotifDismissBtn, x: w - 46.0, y: 14.0, w: 30.0, h: 30.0 });
                // Bottom Reply pill
                hits.push(HitRect { id: ControlId::NotifReplyInput, x: detail_x + 18.0, y: h - 50.0, w: detail_w - 72.0, h: 34.0 });
                hits.push(HitRect { id: ControlId::NotifReplySendBtn, x: w - 46.0, y: h - 48.0, w: 30.0, h: 30.0 });
            }
            AppTab::Messages => {
                // 4 Category Filter Pills (All / Personal / Codes / Promo)
                let cats = [MsgCategory::All, MsgCategory::Personal, MsgCategory::Codes, MsgCategory::Promo];
                let gap = 4.0;
                let pw = (LIST_W - 20.0 - gap * 3.0) / 4.0;
                for (ci, cat) in cats.iter().enumerate() {
                    hits.push(HitRect {
                        id: ControlId::MsgCat(*cat),
                        x: SIDE_W + 10.0 + ci as f32 * (pw + gap),
                        y: 44.0,
                        w: pw,
                        h: 24.0,
                    });
                }
                let threads = self.filtered_threads(phone);
                let mut ry = 76.0 - self.list_scroll;
                for (i, _) in threads.iter().enumerate() {
                    if ry + 62.0 > 70.0 && ry < h - 8.0 {
                        hits.push(HitRect { id: ControlId::SmsRow(i), x: SIDE_W + 8.0, y: ry, w: LIST_W - 16.0, h: 60.0 });
                    }
                    ry += 64.0;
                }
                // Top-right Compose + Search pill
                let sw = 200.0f32.min(detail_w * 0.45);
                hits.push(HitRect { id: ControlId::SmsNewBtn, x: w - sw - 54.0, y: 12.0, w: 30.0, h: 30.0 });
                hits.push(HitRect { id: ControlId::SearchInput, x: w - sw - 16.0, y: 12.0, w: sw, h: 30.0 });
                if self.active_thread_otp(phone).is_some() {
                    hits.push(HitRect { id: ControlId::SmsCopyCodeBtn, x: w - 182.0, y: 61.0, w: 124.0, h: 30.0 });
                }
                // Contact header: either "To:" input or Call button
                if self.selected_thread.is_empty() {
                    hits.push(HitRect { id: ControlId::SmsToInput, x: detail_x + 52.0, y: 60.0, w: detail_w - 76.0, h: 30.0 });
                } else {
                    hits.push(HitRect { id: ControlId::HeaderCallBtn, x: w - 48.0, y: 60.0, w: 32.0, h: 32.0 });
                }
                // Bottom composer: + attach, text input, send arrow
                hits.push(HitRect { id: ControlId::SmsAttachBtn, x: detail_x + 16.0, y: h - 48.0, w: 30.0, h: 30.0 });
                hits.push(HitRect { id: ControlId::SmsBodyInput, x: detail_x + 54.0, y: h - 50.0, w: detail_w - 108.0, h: 34.0 });
                hits.push(HitRect { id: ControlId::SmsSendBtn, x: w - 46.0, y: h - 48.0, w: 30.0, h: 30.0 });
            }
            AppTab::Calls => {
                let mut ry = 54.0 - self.list_scroll;
                for (i, _) in phone.calls.iter().enumerate() {
                    if ry + 56.0 > 46.0 && ry < h - 8.0 {
                        hits.push(HitRect { id: ControlId::CallRow(i), x: SIDE_W + 8.0, y: ry, w: LIST_W - 16.0, h: 54.0 });
                    }
                    ry += 58.0;
                }
                // Top-right Dialpad toggle + Search
                let sw = 190.0f32.min(detail_w * 0.44);
                hits.push(HitRect { id: ControlId::CallDialpadToggle, x: w - sw - 54.0, y: 12.0, w: 30.0, h: 30.0 });
                hits.push(HitRect { id: ControlId::SearchInput, x: w - sw - 16.0, y: 12.0, w: sw, h: 30.0 });

                if self.show_dialpad {
                    let cx = detail_x + detail_w * 0.5;
                    hits.push(HitRect { id: ControlId::CallNumberInput, x: cx - 120.0, y: 90.0, w: 240.0, h: 38.0 });
                    let keys = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '*', '0', '#'];
                    for (idx, ch) in keys.iter().enumerate() {
                        let col = (idx % 3) as f32;
                        let row = (idx / 3) as f32;
                        let kx = cx - 96.0 + col * 68.0;
                        let ky = 152.0 + row * 64.0;
                        hits.push(HitRect { id: ControlId::DialKey(*ch), x: kx, y: ky, w: 56.0, h: 56.0 });
                    }
                    hits.push(HitRect { id: ControlId::CallDialBtn, x: cx - 64.0, y: 420.0, w: 128.0, h: 40.0 });
                } else {
                    let cx = detail_x + detail_w * 0.5;
                    let py = 212.0;
                    hits.push(HitRect { id: ControlId::CallDetailCallBtn, x: cx - 146.0, y: py, w: 90.0, h: 32.0 });
                    hits.push(HitRect { id: ControlId::CallDetailMsgBtn, x: cx - 45.0, y: py, w: 96.0, h: 32.0 });
                    hits.push(HitRect { id: ControlId::CallDetailCopyBtn, x: cx + 62.0, y: py, w: 84.0, h: 32.0 });
                }
            }
            AppTab::Contacts => {
                hits.push(HitRect { id: ControlId::SearchInput, x: SIDE_W + 12.0, y: 48.0, w: LIST_W - 24.0, h: 30.0 });
                let contacts = self.filtered_contacts(phone);
                let mut ry = 88.0 - self.list_scroll;
                for (i, _) in contacts.iter().enumerate() {
                    if ry + 50.0 > 82.0 && ry < h - 8.0 {
                        hits.push(HitRect { id: ControlId::ContactRow(i), x: SIDE_W + 8.0, y: ry, w: LIST_W - 16.0, h: 48.0 });
                    }
                    ry += 52.0;
                }
                let cx = detail_x + detail_w * 0.5;
                hits.push(HitRect { id: ControlId::ContactCallBtn, x: cx - 102.0, y: 224.0, w: 94.0, h: 34.0 });
                hits.push(HitRect { id: ControlId::ContactMsgBtn, x: cx + 8.0, y: 224.0, w: 104.0, h: 34.0 });
            }
            AppTab::Photos => {
                if let Some(idx) = self.selected_photo_idx {
                    if idx < phone.photos.len() {
                        hits.push(HitRect { id: ControlId::PhotoCloseBtn, x: SIDE_W + 20.0, y: 14.0, w: 84.0, h: 32.0 });
                        hits.push(HitRect { id: ControlId::PhotoCopyBtn, x: w - 284.0, y: 14.0, w: 84.0, h: 32.0 });
                        hits.push(HitRect { id: ControlId::PhotoSaveBtn, x: w - 192.0, y: 14.0, w: 84.0, h: 32.0 });
                        hits.push(HitRect { id: ControlId::PhotoOpenExtBtn, x: w - 100.0, y: 14.0, w: 80.0, h: 32.0 });
                    }
                } else {
                    // Full right area (middle + right merged for wide photo gallery!)
                    let gx = SIDE_W + 20.0;
                    let gw = (w - SIDE_W - 40.0).max(300.0);
                    let cols = 4usize;
                    let gap = 12.0;
                    let tw = (gw - gap * (cols as f32 - 1.0)) / cols as f32;
                    let th = tw * 0.78;
                    for (i, _) in phone.photos.iter().enumerate() {
                        let c = i % cols;
                        let r = i / cols;
                        let x = gx + c as f32 * (tw + gap);
                        let y = 60.0 + r as f32 * (th + gap) - self.list_scroll;
                        if y + th > 50.0 && y < h - 12.0 {
                            hits.push(HitRect { id: ControlId::PhotoTile(i), x, y, w: tw, h: th });
                        }
                    }
                }
            }
            AppTab::Camera => {
                let cx = SIDE_W + (w - SIDE_W) * 0.5;
                let by = h - 114.0;
                hits.push(HitRect { id: ControlId::CamToggle, x: cx - 284.0, y: by, w: 128.0, h: 36.0 });
                hits.push(HitRect { id: ControlId::CamSwitchLens, x: cx - 148.0, y: by, w: 104.0, h: 36.0 });
                hits.push(HitRect { id: ControlId::CamRotate, x: cx - 36.0, y: by, w: 108.0, h: 36.0 });
                hits.push(HitRect { id: ControlId::CamToggleTorch, x: cx + 80.0, y: by, w: 94.0, h: 36.0 });
                hits.push(HitRect { id: ControlId::CamSnapshot, x: cx + 182.0, y: by, w: 102.0, h: 36.0 });
                hits.push(HitRect { id: ControlId::CamCopyUrl, x: cx - 150.0, y: by + 46.0, w: 300.0, h: 28.0 });
            }
            AppTab::Settings => {
                let sx = SIDE_W + 28.0;
                let sw = (w - SIDE_W - 56.0).min(640.0).max(300.0);
                let sc = self.list_scroll;
                hits.push(HitRect { id: ControlId::ToggleMinimizeToTray, x: sx, y: 74.0 - sc, w: sw, h: 56.0 });
                hits.push(HitRect { id: ControlId::ToggleWindowsNotifs, x: sx, y: 138.0 - sc, w: sw, h: 56.0 });
                hits.push(HitRect { id: ControlId::ToggleAutoClipboard, x: sx, y: 202.0 - sc, w: sw, h: 56.0 });
                hits.push(HitRect { id: ControlId::ToggleHideOldUnnamed, x: sx, y: 266.0 - sc, w: sw, h: 56.0 });
                hits.push(HitRect { id: ControlId::ToggleRunAtStartup, x: sx, y: 356.0 - sc, w: sw, h: 56.0 });
                hits.push(HitRect { id: ControlId::ToggleStartPane, x: sx, y: 420.0 - sc, w: sw, h: 56.0 });
                hits.push(HitRect { id: ControlId::ToggleQuickPane, x: sx, y: 484.0 - sc, w: sw, h: 56.0 });
                hits.push(HitRect { id: ControlId::ToggleWinRustTheme, x: sx, y: 548.0 - sc, w: sw, h: 56.0 });
                hits.push(HitRect { id: ControlId::PairPhone, x: sx + 16.0, y: 696.0 - sc, w: 210.0, h: 34.0 });
                hits.push(HitRect { id: ControlId::UnpairPhone, x: sx + 238.0, y: 696.0 - sc, w: 164.0, h: 34.0 });
                if phone.active_pending_sas().is_some() {
                    hits.push(HitRect { id: ControlId::ApproveSas, x: sx + 16.0, y: 742.0 - sc, w: 120.0, h: 32.0 });
                    hits.push(HitRect { id: ControlId::DenySas, x: sx + 146.0, y: 742.0 - sc, w: 96.0, h: 32.0 });
                }
            }
        }

        hits
    }

    pub fn hit_test(&self, phone: &PhoneState, px: f32, py: f32) -> Option<HitRect> {
        self.layout_hits(phone).into_iter().rev().find(|r| r.contains(px, py))
    }
}

pub struct GdiPlusGuard { token: usize }

impl GdiPlusGuard {
    pub fn init() -> Self {
        let mut token = 0usize;
        let input = GdiplusStartupInput { GdiplusVersion: 1, DebugEventCallback: 0, SuppressBackgroundThread: 0, SuppressExternalCodecs: 0 };
        unsafe { GdiplusStartup(&mut token, &input, ptr::null_mut()); }
        Self { token }
    }
}

impl Drop for GdiPlusGuard {
    fn drop(&mut self) { unsafe { GdiplusShutdown(self.token); } }
}

fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 { ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32) }
fn wide_str(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

pub fn format_phone(s: &str) -> String {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() == 11 && digits.starts_with('1') { format!("+1 {}-{}-{}", &digits[1..4], &digits[4..7], &digits[7..11]) }
    else if digits.len() == 10 { format!("({}) {}-{}", &digits[0..3], &digits[3..6], &digits[6..10]) }
    else { s.to_string() }
}

fn format_duration(sec: u64) -> String {
    if sec == 0 { return String::new(); }
    format!("{}:{:02}", sec / 60, sec % 60)
}

fn avatar_color(seed: &str) -> u32 {
    let palette = [
        argb(255, 224, 92, 138), // rose
        argb(255, 232, 134, 58), // amber
        argb(255, 114, 184, 198), // teal
        argb(255, 92, 184, 112), // green
        argb(255, 114, 146, 214), // periwinkle
        argb(255, 162, 118, 224), // violet
        argb(255, 128, 132, 142), // slate
    ];
    let mut h: usize = 5381;
    for b in seed.bytes() { h = h.wrapping_mul(33).wrapping_add(b as usize); }
    palette[h % palette.len()]
}

fn initials_of(name: &str) -> String {
    let parts: Vec<&str> = name.split_whitespace().filter(|p| !p.is_empty()).collect();
    if parts.len() >= 2 {
        let a = parts[0].chars().find(|c| c.is_alphanumeric()).unwrap_or('#');
        let b = parts[1].chars().find(|c| c.is_alphanumeric()).unwrap_or('#');
        format!("{}{}", a.to_uppercase(), b.to_uppercase())
    } else if let Some(first) = name.chars().find(|c| c.is_alphabetic()) {
        first.to_uppercase().to_string()
    } else {
        "#".to_string()
    }
}

unsafe fn make_round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut GpPath {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.5);
    let d = r * 2.0;
    let mut path: *mut GpPath = ptr::null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    if !path.is_null() {
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
    }
    path
}

unsafe fn fill_round_rect(g: *mut GpGraphics, color: u32, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let path = make_round_rect(x, y, w, h, r);
    if path.is_null() { return; }
    let mut brush: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(color, &mut brush);
    if !brush.is_null() { GdipFillPath(g, brush as *mut GpBrush, path); GdipDeleteBrush(brush as *mut GpBrush); }
    GdipDeletePath(path);
}

unsafe fn stroke_round_rect(g: *mut GpGraphics, color: u32, width: f32, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let path = make_round_rect(x, y, w, h, r);
    if path.is_null() { return; }
    let mut pen: *mut GpPen = ptr::null_mut();
    GdipCreatePen1(color, width, UnitPixel, &mut pen);
    if !pen.is_null() { GdipDrawPath(g, pen, path); GdipDeletePen(pen); }
    GdipDeletePath(path);
}

unsafe fn fill_rect(g: *mut GpGraphics, color: u32, x: f32, y: f32, w: f32, h: f32) {
    let mut brush: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(color, &mut brush);
    if !brush.is_null() { GdipFillRectangle(g, brush as *mut GpBrush, x, y, w, h); GdipDeleteBrush(brush as *mut GpBrush); }
}

unsafe fn fill_ellipse(g: *mut GpGraphics, color: u32, x: f32, y: f32, w: f32, h: f32) {
    let mut brush: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(color, &mut brush);
    if !brush.is_null() { GdipFillEllipse(g, brush as *mut GpBrush, x, y, w, h); GdipDeleteBrush(brush as *mut GpBrush); }
}

unsafe fn draw_avatar(g: *mut GpGraphics, cx: f32, cy: f32, r: f32, seed: &str) {
    fill_ellipse(g, avatar_color(seed), cx - r, cy - r, r * 2.0, r * 2.0);
    let init = initials_of(seed);
    let fs = (r * 0.78).clamp(11.0, 26.0);
    draw_text(g, &init, fs, true, argb(255, 255, 255, 255), cx - r, cy - r, r * 2.0, r * 2.0, true);
}

unsafe fn draw_app_badge(g: *mut GpGraphics, x: f32, y: f32, sz: f32, app: &str) {
    fill_round_rect(g, avatar_color(app), x, y, sz, sz, sz * 0.28);
    let init = app.chars().find(|c| c.is_alphabetic()).unwrap_or('•').to_uppercase().to_string();
    draw_text(g, &init, sz * 0.56, true, argb(255, 255, 255, 255), x, y, sz, sz, true);
}

unsafe fn draw_text_align(g: *mut GpGraphics, text: &str, size_px: f32, bold: bool, color: u32, x: f32, y: f32, w: f32, h: f32, align: i32, wrap: bool) {
    if text.is_empty() || w <= 1.0 || h <= 1.0 { return; }
    let fam_w = wide_str("Segoe UI");
    let mut fam: *mut GpFontFamily = ptr::null_mut();
    GdipCreateFontFamilyFromName(fam_w.as_ptr(), ptr::null_mut(), &mut fam);
    if fam.is_null() { return; }
    let mut font: *mut GpFont = ptr::null_mut();
    GdipCreateFont(fam, size_px, if bold { 1 } else { 0 }, UnitPixel, &mut font);
    let mut fmt: *mut GpStringFormat = ptr::null_mut();
    GdipCreateStringFormat(if wrap { 0 } else { 0x0000_1000 }, 0, &mut fmt);
    if !fmt.is_null() {
        GdipSetStringFormatTrimming(fmt, StringTrimmingEllipsisCharacter);
        GdipSetStringFormatAlign(fmt, align);
        GdipSetStringFormatLineAlign(fmt, if wrap { StringAlignmentNear } else { StringAlignmentCenter });
    }
    let mut brush: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(color, &mut brush);
    if !font.is_null() && !brush.is_null() {
        let tw = wide_str(text);
        let rect = RectF { X: x, Y: y, Width: w, Height: h };
        GdipDrawString(g, tw.as_ptr(), (tw.len() - 1) as i32, font, &rect, fmt, brush as *mut GpBrush);
    }
    if !brush.is_null() { GdipDeleteBrush(brush as *mut GpBrush); }
    if !fmt.is_null() { GdipDeleteStringFormat(fmt); }
    if !font.is_null() { GdipDeleteFont(font); }
    GdipDeleteFontFamily(fam);
}

unsafe fn draw_text(g: *mut GpGraphics, text: &str, size_px: f32, bold: bool, color: u32, x: f32, y: f32, w: f32, h: f32, center: bool) {
    draw_text_align(g, text, size_px, bold, color, x, y, w, h, if center { StringAlignmentCenter } else { StringAlignmentNear }, false);
}

unsafe fn draw_text_right(g: *mut GpGraphics, text: &str, size_px: f32, bold: bool, color: u32, x: f32, y: f32, w: f32, h: f32) {
    draw_text_align(g, text, size_px, bold, color, x, y, w, h, StringAlignmentFar, false);
}

unsafe fn draw_text_wrap(g: *mut GpGraphics, text: &str, size_px: f32, bold: bool, color: u32, x: f32, y: f32, w: f32, h: f32) {
    draw_text_align(g, text, size_px, bold, color, x, y, w, h, StringAlignmentNear, true);
}

unsafe fn draw_image_cover(g: *mut GpGraphics, img: *mut GpImage, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let (mut iw, mut ih) = (0u32, 0u32);
    GdipGetImageWidth(img, &mut iw);
    GdipGetImageHeight(img, &mut ih);
    if iw == 0 || ih == 0 { return; }
    let path = make_round_rect(x, y, w, h, r);
    if path.is_null() { return; }
    let mut state = 0u32;
    GdipSaveGraphics(g, &mut state);
    GdipSetClipPath(g, path, CombineModeIntersect);
    let scale = (w / iw as f32).max(h / ih as f32);
    let (dw, dh) = (iw as f32 * scale, ih as f32 * scale);
    GdipDrawImageRect(g, img, x + (w - dw) * 0.5, y + (h - dh) * 0.5, dw, dh);
    GdipRestoreGraphics(g, state);
    GdipDeletePath(path);
}

unsafe fn draw_glyph(g: *mut GpGraphics, glyph: &str, size_px: f32, color: u32, x: f32, y: f32, w: f32, h: f32) {
    let mut fam: *mut GpFontFamily = ptr::null_mut();
    for name in ["Segoe Fluent Icons", "Segoe MDL2 Assets", "Segoe UI Symbol"] {
        let fam_w = wide_str(name);
        GdipCreateFontFamilyFromName(fam_w.as_ptr(), ptr::null_mut(), &mut fam);
        if !fam.is_null() { break; }
    }
    if fam.is_null() { return; }
    let mut font: *mut GpFont = ptr::null_mut();
    GdipCreateFont(fam, size_px, 0, UnitPixel, &mut font);
    let mut fmt: *mut GpStringFormat = ptr::null_mut();
    GdipCreateStringFormat(0x0000_1000, 0, &mut fmt);
    if !fmt.is_null() {
        GdipSetStringFormatAlign(fmt, StringAlignmentCenter);
        GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
    }
    let mut brush: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(color, &mut brush);
    if !font.is_null() && !brush.is_null() {
        let tw = wide_str(glyph);
        let rect = RectF { X: x, Y: y, Width: w, Height: h };
        GdipDrawString(g, tw.as_ptr(), (tw.len() - 1) as i32, font, &rect, fmt, brush as *mut GpBrush);
    }
    if !brush.is_null() { GdipDeleteBrush(brush as *mut GpBrush); }
    if !fmt.is_null() { GdipDeleteStringFormat(fmt); }
    if !font.is_null() { GdipDeleteFont(font); }
    GdipDeleteFontFamily(fam);
}

unsafe fn draw_phone_mini_icon(g: *mut GpGraphics, x: f32, y: f32) {
    // Sleek dark monochrome smartphone icon (matching GitHub showcase)
    fill_round_rect(g, argb(255, 42, 48, 58), x, y, 22.0, 38.0, 5.0);
    stroke_round_rect(g, argb(200, 148, 160, 178), 1.3, x, y, 22.0, 38.0, 5.0);
    fill_round_rect(g, argb(255, 24, 28, 36), x + 2.5, y + 4.0, 17.0, 30.0, 3.0);
    fill_round_rect(g, argb(180, 160, 172, 190), x + 8.0, y + 1.8, 6.0, 1.5, 0.8);
}

unsafe fn draw_sidebar_bg(g: *mut GpGraphics, w: f32, h: f32) {
    // Clean deep slate-navy frosted surface (zero blobs/circles!)
    fill_rect(g, argb(255, 29, 34, 43), 0.0, 0.0, w, h);
}

pub fn paint_window(hdc: HDC, ui: &mut UiState, phone: &PhoneState) {
    unsafe {
        let (pw, ph) = (ui.phys_width.max(1), ui.phys_height.max(1));
        let (w, h) = (ui.width as f32, ui.height as f32);
        let mem_dc = CreateCompatibleDC(hdc);
        let mem_bmp = CreateCompatibleBitmap(hdc, pw, ph);
        let old_bmp = SelectObject(mem_dc, mem_bmp);

        let mut g: *mut GpGraphics = ptr::null_mut();
        GdipCreateFromHDC(mem_dc, &mut g);
        if !g.is_null() {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(g, TextRenderingHintClearTypeGridFit);
            GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
            GdipScaleWorldTransform(g, ui.dpi_scale, ui.dpi_scale, MatrixOrderPrepend);

            // Palette (nnnlog/phone-link macOS Dark Glass)
            let list_bg = argb(255, 28, 28, 30);
            let detail_bg = argb(255, 22, 22, 24);
            let card_bg = argb(255, 36, 36, 39);
            let sel_bg = argb(255, 52, 52, 56);
            let accent = argb(255, 10, 132, 255);
            let border = argb(255, 48, 48, 52);
            let white = argb(255, 245, 245, 247);
            let muted = argb(255, 152, 152, 160);
            let dim = argb(255, 106, 106, 114);
            let green = argb(255, 48, 209, 88);
            let red = argb(255, 255, 69, 58);

            let hits = ui.layout_hits(phone);

            if ui.pane_mode {
                // === WINRUST START MENU SIDE PANE (Follows live WinRust theme when enabled!) ===
                let th = if ui.settings.follow_winrust_theme {
                    ui.winrust_theme
                } else {
                    WinRustTheme {
                        bg: argb(255, 29, 34, 43),
                        line: argb(255, 54, 62, 76),
                        hover: argb(255, 39, 46, 57),
                        active: argb(255, 50, 58, 72),
                        accent: argb(255, 10, 132, 255),
                        text: argb(255, 245, 245, 247),
                        dim: argb(255, 152, 158, 172),
                        square: false,
                        light: false,
                        glass: true,
                    }
                };
                let r_outer = if th.square { 0.5 } else { 14.0 };
                let r_card = if th.square { 0.5 } else { 10.0 };
                let r_btn = if th.square { 0.5 } else { 9.0 };
                let on_acc = th.on_accent();
                let status_ok = if th.light { argb(255, 22, 148, 62) } else { green };

                fill_rect(g, th.bg, 0.0, 0.0, w, h);
                stroke_round_rect(g, th.line, 1.0, 0.5, 0.5, w - 1.0, h - 1.0, r_outer);

                draw_phone_mini_icon(g, 16.0, 18.0);
                draw_text(g, &phone.device_name, 14.5, true, th.text, 48.0, 17.0, w - 62.0, 22.0, false);
                fill_ellipse(g, if phone.wifi_is_fresh() { status_ok } else { th.dim }, 49.0, 44.0, 7.0, 7.0);
                let sub = if phone.battery_pct >= 0 {
                    format!("{} • {}%", phone.transport.label(), phone.battery_pct)
                } else {
                    phone.transport.label().to_string()
                };
                draw_text(g, &sub, 11.5, false, th.dim, 61.0, 38.0, w - 74.0, 18.0, false);

                // 2x2 Quick Tiles with crisp Fluent icons
                for r in hits.iter() {
                    let (glyph, t1, t2, active) = match r.id {
                        ControlId::TileDnd => ("\u{E708}", "Do Not Disturb", if phone.dnd_enabled { "On" } else { "Off" }, phone.dnd_enabled),
                        ControlId::TileRinger => ("\u{E767}", "Ringer", phone.ringer_mode.as_str(), false),
                        ControlId::TileFindPhone => ("\u{E8EA}", "Find Phone", "Ring", false),
                        ControlId::TileSendFiles => ("\u{E72D}", "Send Files", "Pick", false),
                        _ => continue,
                    };
                    let hov = ui.hover_id == Some(r.id);
                    fill_round_rect(g, if active { th.accent } else if hov { th.active } else { th.hover }, r.x, r.y, r.w, r.h, r_card);
                    stroke_round_rect(g, th.line, 0.9, r.x, r.y, r.w, r.h, r_card);
                    let fg = if active { on_acc } else { th.text };
                    draw_glyph(g, glyph, 15.0, fg, r.x + 8.0, r.y, 24.0, r.h);
                    draw_text(g, t1, 11.5, true, fg, r.x + 34.0, r.y + 7.0, r.w - 40.0, 16.0, false);
                    draw_text(g, t2, 10.5, false, if active { on_acc } else { th.dim }, r.x + 34.0, r.y + 23.0, r.w - 40.0, 15.0, false);
                }

                // Recent Activity header + Clear All button
                let mut y = 186.0;
                draw_text(g, "Recent Activity", 11.5, true, th.dim, 16.0, y, w - 106.0, 18.0, false);
                if let Some(r) = hits.iter().find(|h| h.id == ControlId::ClearAllNotifs) {
                    fill_round_rect(g, if ui.hover_id == Some(ControlId::ClearAllNotifs) { th.active } else { th.hover }, r.x, r.y, r.w, r.h, if th.square { 0.5 } else { 11.0 });
                    stroke_round_rect(g, th.line, 0.8, r.x, r.y, r.w, r.h, if th.square { 0.5 } else { 11.0 });
                    draw_text(g, "Clear All", 10.5, true, th.text, r.x, r.y, r.w, r.h, true);
                }
                y += 26.0;
                if phone.notifications.is_empty() && phone.messages.is_empty() {
                    fill_round_rect(g, th.hover, 14.0, y, w - 28.0, 56.0, r_card);
                    draw_text(g, "No recent notifications or texts", 12.0, false, th.dim, 24.0, y, w - 48.0, 56.0, true);
                } else {
                    for n in phone.notifications.iter().take(4) {
                        if y + 54.0 > h - 114.0 { break; }
                        fill_round_rect(g, th.hover, 14.0, y, w - 28.0, 50.0, r_card);
                        draw_app_badge(g, 22.0, y + 11.0, 26.0, &n.app);
                        draw_text(g, &n.title, 12.0, true, th.text, 56.0, y + 7.0, w - 122.0, 17.0, false);
                        draw_text_right(g, &n.time_str, 10.0, false, th.dim, w - 66.0, y + 7.0, 44.0, 16.0);
                        draw_text(g, &n.body, 11.0, false, th.dim, 56.0, y + 25.0, w - 80.0, 17.0, false);
                        y += 56.0;
                    }
                    for (addr, sender, body, tstr) in phone.sms_threads().into_iter().take(3) {
                        if y + 54.0 > h - 114.0 { break; }
                        fill_round_rect(g, th.hover, 14.0, y, w - 28.0, 50.0, r_card);
                        let disp = if sender == addr { format_phone(&addr) } else { sender };
                        draw_avatar(g, 35.0, y + 25.0, 13.0, &disp);
                        draw_text(g, &disp, 12.0, true, th.text, 56.0, y + 7.0, w - 122.0, 17.0, false);
                        draw_text_right(g, &tstr, 10.0, false, th.dim, w - 66.0, y + 7.0, 44.0, 16.0);
                        draw_text(g, &body, 11.0, false, th.dim, 56.0, y + 25.0, w - 80.0, 17.0, false);
                        y += 56.0;
                    }
                }

                // Sleek inline Now Playing bar (matches GitHub showcase)
                let my = h - 104.0;
                fill_round_rect(g, th.hover, 14.0, my, w - 28.0, 48.0, r_card);
                stroke_round_rect(g, th.line, 0.8, 14.0, my, w - 28.0, 48.0, r_card);
                draw_glyph(g, "\u{E8D6}", 14.0, th.accent, 22.0, my, 22.0, 48.0);
                let mt = if phone.media.title.is_empty() { "Now Playing" } else { &phone.media.title };
                draw_text(g, mt, 12.0, true, th.text, 46.0, my, w - 160.0, 48.0, false);
                for (id, glyph) in [(ControlId::MediaPrev, "\u{E892}"), (ControlId::MediaPlayPause, if phone.media.playing { "\u{E769}" } else { "\u{E768}" }), (ControlId::MediaNext, "\u{E893}")] {
                    if let Some(r) = hits.iter().find(|h| h.id == id) {
                        if ui.hover_id == Some(id) { fill_round_rect(g, th.active, r.x, r.y, r.w, r.h, 6.0); }
                        draw_glyph(g, glyph, 12.5, th.text, r.x, r.y, r.w, r.h);
                    }
                }

                // Bottom Open App + Refresh
                for (id, lbl, is_acc) in [(ControlId::OpenFullApp, "Open PhoneLink", true), (ControlId::Refresh, "\u{E72C}", false)] {
                    if let Some(r) = hits.iter().find(|h| h.id == id) {
                        let bg_col = if is_acc { th.accent } else if ui.hover_id == Some(id) { th.active } else { th.hover };
                        let fg_col = if is_acc { on_acc } else { th.text };
                        fill_round_rect(g, bg_col, r.x, r.y, r.w, r.h, r_btn);
                        if is_acc {
                            draw_text(g, lbl, 12.5, true, fg_col, r.x, r.y, r.w, r.h, true);
                        } else {
                            draw_glyph(g, lbl, 13.5, fg_col, r.x, r.y, r.w, r.h);
                        }
                    }
                }
            } else {
                // =============================================================
                // FULL 3-COLUMN APP (Matches GitHub Showcase!)
                // =============================================================
                const SIDE_W: f32 = 248.0;
                const LIST_W: f32 = 272.0;
                let detail_x = SIDE_W + LIST_W;
                let detail_w = (w - detail_x).max(320.0);

                // Column 1: Left Frosted Slate-Navy Sidebar
                draw_sidebar_bg(g, SIDE_W, h);
                fill_rect(g, argb(255, 44, 50, 60), SIDE_W - 1.0, 0.0, 1.0, h);

                // Device header + Pair/E2EE lock button
                draw_phone_mini_icon(g, 18.0, 18.0);
                draw_text(g, &phone.device_name, 14.5, true, white, 50.0, 17.0, SIDE_W - 96.0, 21.0, false);
                let bat_txt = if let Some(pin) = phone.active_pair_pin() {
                    format!("Pair PIN: {pin}")
                } else if phone.battery_pct >= 0 {
                    format!("{} • {}%", phone.transport.label(), phone.battery_pct)
                } else {
                    phone.transport.label().to_string()
                };
                let wifi_dot = if phone.active_pair_pin().is_some() { argb(255, 245, 180, 36) } else if phone.wifi_is_fresh() { green } else { muted };
                fill_ellipse(g, wifi_dot, 51.0, 44.0, 7.0, 7.0);
                draw_text(g, &bat_txt, 11.5, phone.active_pair_pin().is_some(), if phone.active_pair_pin().is_some() { argb(255, 255, 214, 102) } else { argb(215, 190, 200, 216) }, 63.0, 38.0, SIDE_W - 106.0, 18.0, false);
                if let Some(r) = hits.iter().find(|h| h.id == ControlId::PairPhone) {
                    let active = phone.active_pair_pin().is_some();
                    fill_round_rect(g, if active { accent } else if ui.hover_id == Some(ControlId::PairPhone) { argb(255, 50, 58, 72) } else { argb(255, 39, 46, 57) }, r.x, r.y, r.w, r.h, 8.0);
                    draw_glyph(g, "\u{E72E}", 13.0, white, r.x, r.y, r.w, r.h);
                }

                // 2x3 Quick Control Tiles (centered Fluent icon + bold title + muted sublabel)
                let qtile_bg = argb(255, 39, 46, 57);
                let qtile_hov = argb(255, 50, 58, 72);
                let qtile_bdr = argb(255, 54, 62, 76);
                for r in hits.iter() {
                    let (glyph, t1, t2, active) = match r.id {
                        ControlId::TileDnd => ("\u{E708}", "Do Not Disturb", if phone.dnd_enabled { "On" } else { "Off" }, phone.dnd_enabled),
                        ControlId::TileRinger => ("\u{E767}", "Ringer", phone.ringer_mode.as_str(), false),
                        ControlId::TileClipboard => ("\u{E77F}", "Clipboard", "Send PC", false),
                        ControlId::TileFindPhone => ("\u{E8EA}", "Find Phone", "Ring", false),
                        ControlId::TileSendFiles => ("\u{E72D}", "Send Files", "Pick", false),
                        ControlId::TileScreenshot => ("\u{E722}", "Screenshot", "Capture", false),
                        _ => continue,
                    };
                    let hov = ui.hover_id == Some(r.id);
                    fill_round_rect(g, if active { accent } else if hov { qtile_hov } else { qtile_bg }, r.x, r.y, r.w, r.h, 10.0);
                    stroke_round_rect(g, if active { accent } else { qtile_bdr }, 1.0, r.x, r.y, r.w, r.h, 10.0);
                    draw_glyph(g, glyph, 15.0, white, r.x, r.y + 6.0, r.w, 20.0);
                    draw_text(g, t1, 11.0, true, white, r.x + 4.0, r.y + 27.0, r.w - 8.0, 15.0, true);
                    draw_text(g, t2, 10.0, false, if active { argb(235, 255, 255, 255) } else { argb(200, 166, 176, 192) }, r.x + 4.0, r.y + 42.0, r.w - 8.0, 14.0, true);
                }

                // Nav items with Fluent Icons, left accent bar, and rounded badge pills
                let nav_meta = [
                    (ControlId::TabNotifications, AppTab::Notifications, "\u{EA8F}", "Notifications", phone.notifications.len()),
                    (ControlId::TabMessages, AppTab::Messages, "\u{E8BD}", "Messages", phone.sms_threads().len()),
                    (ControlId::TabCalls, AppTab::Calls, "\u{E717}", "Calls", phone.calls.len()),
                    (ControlId::TabContacts, AppTab::Contacts, "\u{E77B}", "Contacts", phone.contacts.len()),
                    (ControlId::TabPhotos, AppTab::Photos, "\u{EB9F}", "Photos", phone.photos.len()),
                    (ControlId::TabCamera, AppTab::Camera, "\u{E722}", "Camera Link", if phone.camera_active { 1 } else { 0 }),
                    (ControlId::TabSettings, AppTab::Settings, "\u{E713}", "Settings", 0),
                ];
                for (id, tab, glyph, label, count) in nav_meta {
                    if let Some(r) = hits.iter().find(|h| h.id == id) {
                        let sel = ui.active_tab == tab;
                        let hov = ui.hover_id == Some(id);
                        if sel {
                            fill_round_rect(g, argb(255, 44, 52, 65), r.x, r.y, r.w, r.h, 8.0);
                            fill_round_rect(g, accent, r.x + 2.0, r.y + 7.0, 3.0, r.h - 14.0, 1.5);
                        } else if hov {
                            fill_round_rect(g, argb(160, 44, 52, 65), r.x, r.y, r.w, r.h, 8.0);
                        }
                        draw_glyph(g, glyph, 14.0, accent, r.x + 12.0, r.y, 20.0, r.h);
                        draw_text(g, label, 12.5, sel, white, r.x + 38.0, r.y, r.w - 76.0, r.h, false);
                        if count > 0 {
                            let badge = count.to_string();
                            let bw = if badge.len() >= 3 { 32.0 } else if badge.len() == 2 { 26.0 } else { 22.0 };
                            fill_round_rect(g, argb(255, 48, 56, 70), r.x + r.w - bw - 8.0, r.y + 7.0, bw, 18.0, 9.0);
                            draw_text(g, &badge, 10.5, true, argb(220, 210, 220, 234), r.x + r.w - bw - 8.0, r.y + 7.0, bw, 18.0, true);
                        }
                    }
                }

                // Compact Bottom Now Playing card (inline transport controls on right)
                let media_y = h - 72.0;
                fill_round_rect(g, qtile_bg, 12.0, media_y, SIDE_W - 24.0, 58.0, 12.0);
                stroke_round_rect(g, qtile_bdr, 1.0, 12.0, media_y, SIDE_W - 24.0, 58.0, 12.0);
                fill_round_rect(g, argb(255, 226, 102, 78), 20.0, media_y + 11.0, 36.0, 36.0, 8.0);
                fill_ellipse(g, argb(170, 255, 215, 190), 31.0, media_y + 22.0, 14.0, 14.0);
                let mtitle = if phone.media.title.is_empty() { "Nothing Playing" } else { &phone.media.title };
                let martist = if phone.media.artist.is_empty() {
                    if phone.media.app.is_empty() { "Phone Media" } else { &phone.media.app }
                } else { &phone.media.artist };
                draw_text(g, mtitle, 11.5, true, white, 64.0, media_y + 12.0, SIDE_W - 162.0, 17.0, false);
                draw_text(g, martist, 10.5, false, argb(200, 176, 186, 202), 64.0, media_y + 29.0, SIDE_W - 162.0, 15.0, false);
                for (id, glyph) in [(ControlId::MediaPrev, "\u{E892}"), (ControlId::MediaPlayPause, if phone.media.playing { "\u{E769}" } else { "\u{E768}" }), (ControlId::MediaNext, "\u{E893}")] {
                    if let Some(r) = hits.iter().find(|h| h.id == id) {
                        if ui.hover_id == Some(id) { fill_round_rect(g, qtile_hov, r.x, r.y, r.w, r.h, 6.0); }
                        draw_glyph(g, glyph, 12.0, white, r.x, r.y, r.w, r.h);
                    }
                }

                // Column 2 & 3 Backgrounds
                if ui.active_tab == AppTab::Photos || ui.active_tab == AppTab::Camera || ui.active_tab == AppTab::Settings {
                    fill_rect(g, detail_bg, SIDE_W, 0.0, w - SIDE_W, h);
                } else {
                    fill_rect(g, list_bg, SIDE_W, 0.0, LIST_W, h);
                    fill_rect(g, border, detail_x - 1.0, 0.0, 1.0, h);
                    fill_rect(g, detail_bg, detail_x, 0.0, detail_w, h);
                }

                match ui.active_tab {
                    AppTab::Notifications => {
                        // Middle column header
                        draw_text(g, "Notifications", 15.0, true, white, SIDE_W + 14.0, 14.0, 140.0, 26.0, false);
                        if let Some(r) = hits.iter().find(|h| h.id == ControlId::ClearAllNotifs) {
                            fill_round_rect(g, if ui.hover_id == Some(ControlId::ClearAllNotifs) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 13.0);
                            stroke_round_rect(g, border, 1.0, r.x, r.y, r.w, r.h, 13.0);
                            draw_text(g, "Clear All", 11.5, true, white, r.x, r.y, r.w, r.h, true);
                        }
                        let ordered = ui.ordered_notifs(phone);
                        if ordered.is_empty() {
                            draw_text(g, "No active notifications", 12.5, false, dim, SIDE_W + 16.0, 72.0, LIST_W - 32.0, 24.0, false);
                        } else {
                            if ui.selected_notif_key.is_empty() {
                                ui.selected_notif_key = phone.notifications[ordered[0]].key.clone();
                            }
                            for r in hits.iter() {
                                if let ControlId::NotifRow(vi) = r.id {
                                    if let Some(&ni) = ordered.get(vi) {
                                        let n = &phone.notifications[ni];
                                        let sel = n.key == ui.selected_notif_key;
                                        let hov = ui.hover_id == Some(r.id);
                                        if sel { fill_round_rect(g, sel_bg, r.x, r.y, r.w, r.h, 10.0); }
                                        else if hov { fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 10.0); }
                                        draw_app_badge(g, r.x + 10.0, r.y + 10.0, 18.0, &n.app);
                                        let app_lbl = if phone.is_pinned(&n.key) { format!("{} • Pinned", n.app) } else { n.app.clone() };
                                        draw_text(g, &app_lbl, 11.0, false, muted, r.x + 34.0, r.y + 9.0, r.w - 94.0, 18.0, false);
                                        draw_text_right(g, &n.time_str, 10.5, false, dim, r.x + r.w - 58.0, r.y + 9.0, 50.0, 18.0);
                                        draw_text(g, &n.title, 12.5, true, white, r.x + 10.0, r.y + 28.0, r.w - 20.0, 17.0, false);
                                        draw_text(g, &n.body, 11.5, false, muted, r.x + 10.0, r.y + 45.0, r.w - 20.0, 16.0, false);
                                    }
                                }
                            }
                        }

                        // Right detail view for selected notification
                        if let Some(n) = phone.notifications.iter().find(|x| x.key == ui.selected_notif_key).or_else(|| phone.notifications.first()) {
                            let pinned = phone.is_pinned(&n.key);
                            if let Some(code) = ui.active_notif_otp(phone) {
                                if let Some(r) = hits.iter().find(|h| h.id == ControlId::NotifCopyCodeBtn) {
                                    fill_round_rect(g, if ui.hover_id == Some(ControlId::NotifCopyCodeBtn) { accent } else { green }, r.x, r.y, r.w, r.h, 15.0);
                                    draw_text(g, &format!("Copy {code}"), 11.5, true, white, r.x, r.y, r.w, r.h, true);
                                }
                            }
                            for (id, glyph, act) in [(ControlId::NotifPinBtn, "\u{E718}", pinned), (ControlId::NotifDismissBtn, "\u{E711}", false)] {
                                if let Some(r) = hits.iter().find(|h| h.id == id) {
                                    fill_round_rect(g, if act { accent } else if ui.hover_id == Some(id) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 15.0);
                                    draw_glyph(g, glyph, 12.5, white, r.x, r.y, r.w, r.h);
                                }
                            }
                            draw_app_badge(g, detail_x + 28.0, 62.0, 32.0, &n.app);
                            draw_text(g, &n.app, 13.0, true, white, detail_x + 70.0, 60.0, detail_w - 100.0, 18.0, false);
                            draw_text(g, &n.time_str, 11.5, false, muted, detail_x + 70.0, 78.0, detail_w - 100.0, 16.0, false);
                            draw_text(g, &n.title, 18.0, true, white, detail_x + 28.0, 114.0, detail_w - 56.0, 28.0, false);
                            draw_text_wrap(g, &n.body, 13.5, false, argb(235, 228, 228, 234), detail_x + 28.0, 150.0, detail_w - 56.0, h - 230.0);

                            // Bottom Reply pill
                            if let Some(r) = hits.iter().find(|h| h.id == ControlId::NotifReplyInput) {
                                fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 17.0);
                                stroke_round_rect(g, if ui.focus == FocusField::NotifReply { accent } else { border }, 1.0, r.x, r.y, r.w, r.h, 17.0);
                                let ph = if n.can_reply { "Reply..." } else { "Quick reply (supported apps)..." };
                                let disp = if ui.notif_reply_text.is_empty() && ui.focus != FocusField::NotifReply { ph.to_string() }
                                    else if ui.focus == FocusField::NotifReply { format!("{}|", ui.notif_reply_text) }
                                    else { ui.notif_reply_text.clone() };
                                draw_text(g, &disp, 12.5, false, if ui.notif_reply_text.is_empty() { dim } else { white }, r.x + 14.0, r.y, r.w - 24.0, r.h, false);
                            }
                            if let Some(r) = hits.iter().find(|h| h.id == ControlId::NotifReplySendBtn) {
                                fill_round_rect(g, if !ui.notif_reply_text.is_empty() { accent } else { card_bg }, r.x, r.y, r.w, r.h, 15.0);
                                draw_text(g, "↑", 15.0, true, white, r.x, r.y, r.w, r.h, true);
                            }
                        } else {
                            draw_text(g, "Select a notification to view details", 13.0, false, dim, detail_x, h * 0.45, detail_w, 28.0, true);
                        }
                    }
                    AppTab::Messages => {
                        draw_text(g, "Messages", 15.0, true, white, SIDE_W + 14.0, 12.0, 180.0, 26.0, false);
                        // Category Filter Pills
                        for r in hits.iter() {
                            if let ControlId::MsgCat(cat) = r.id {
                                let act = ui.msg_category == cat;
                                let bg = if act { accent } else if ui.hover_id == Some(r.id) { sel_bg } else { card_bg };
                                fill_round_rect(g, bg, r.x, r.y, r.w, r.h, 12.0);
                                draw_text(g, cat.label(), 10.5, act, if act { white } else { muted }, r.x, r.y, r.w, r.h, true);
                            }
                        }
                        let threads = ui.filtered_threads(phone);
                        if ui.selected_thread.is_empty() && ui.focus != FocusField::SmsTo {
                            if let Some((a, _, _, _)) = threads.first() { ui.selected_thread = a.clone(); }
                        }
                        if threads.is_empty() {
                            let empty_msg = if phone.messages.is_empty() {
                                "Syncing SMS/RCS threads over Wi-Fi..."
                            } else {
                                "No messages in this category"
                            };
                            draw_text(g, empty_msg, 12.5, false, dim, SIDE_W + 14.0, 88.0, LIST_W - 28.0, 24.0, false);
                        } else {
                            GdipSetClipRect(g, SIDE_W, 72.0, LIST_W, (h - 72.0).max(1.0), CombineModeReplace);
                            for r in hits.iter() {
                                if let ControlId::SmsRow(i) = r.id {
                                    if let Some((addr, sender, body, tstr)) = threads.get(i) {
                                        let sel = !ui.selected_thread.is_empty() && norm_addr(&ui.selected_thread) == norm_addr(addr);
                                        let hov = ui.hover_id == Some(r.id);
                                        if sel { fill_round_rect(g, sel_bg, r.x, r.y, r.w, r.h, 10.0); }
                                        else if hov { fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 10.0); }
                                        let disp = if sender == addr { format_phone(addr) } else { sender.clone() };
                                        draw_avatar(g, r.x + 26.0, r.y + r.h * 0.5, 18.0, &disp);
                                        let has_code = extract_otp_code(body).is_some();
                                        draw_text(g, &disp, 13.0, true, white, r.x + 52.0, r.y + 8.0, r.w - if has_code { 142.0 } else { 110.0 }, 18.0, false);
                                        if has_code {
                                            fill_round_rect(g, argb(220, 22, 163, 74), r.x + r.w - 92.0, r.y + 8.0, 32.0, 16.0, 8.0);
                                            draw_text(g, "2FA", 9.5, true, white, r.x + r.w - 92.0, r.y + 8.0, 32.0, 16.0, true);
                                        }
                                        draw_text_right(g, tstr, 10.5, false, dim, r.x + r.w - 58.0, r.y + 8.0, 50.0, 18.0);
                                        draw_text(g, body, 11.5, false, muted, r.x + 52.0, r.y + 28.0, r.w - 62.0, 24.0, false);
                                    }
                                }
                            }
                            GdipResetClip(g);
                        }

                        // Right top bar: Compose + Search pill
                        if let Some(r) = hits.iter().find(|h| h.id == ControlId::SmsNewBtn) {
                            fill_round_rect(g, if ui.hover_id == Some(ControlId::SmsNewBtn) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 15.0);
                            draw_text(g, "✎", 13.5, true, white, r.x, r.y, r.w, r.h, true);
                        }
                        if let Some(r) = hits.iter().find(|h| h.id == ControlId::SearchInput) {
                            fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 15.0);
                            stroke_round_rect(g, if ui.focus == FocusField::Search { accent } else { border }, 1.0, r.x, r.y, r.w, r.h, 15.0);
                            let sdisp = if ui.search_query.is_empty() && ui.focus != FocusField::Search { "Search".to_string() }
                                else if ui.focus == FocusField::Search { format!("{}|", ui.search_query) }
                                else { ui.search_query.clone() };
                            draw_text(g, &sdisp, 12.0, false, if ui.search_query.is_empty() { dim } else { white }, r.x + 12.0, r.y, r.w - 22.0, r.h, false);
                        }
                        fill_rect(g, border, detail_x, 50.0, detail_w, 1.0);

                        // Contact sub-header
                        if ui.selected_thread.is_empty() {
                            draw_text(g, "To:", 13.0, true, muted, detail_x + 18.0, 60.0, 32.0, 30.0, false);
                            if let Some(r) = hits.iter().find(|h| h.id == ControlId::SmsToInput) {
                                fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 8.0);
                                stroke_round_rect(g, if ui.focus == FocusField::SmsTo { accent } else { border }, 1.0, r.x, r.y, r.w, r.h, 8.0);
                                let td = if ui.sms_to.is_empty() && ui.focus != FocusField::SmsTo { "Phone number...".to_string() }
                                    else if ui.focus == FocusField::SmsTo { format!("{}|", ui.sms_to) }
                                    else { ui.sms_to.clone() };
                                draw_text(g, &td, 12.5, false, if ui.sms_to.is_empty() { dim } else { white }, r.x + 10.0, r.y, r.w - 16.0, r.h, false);
                            }
                        } else {
                            let cname = phone.messages.iter().find(|m| norm_addr(&m.address) == norm_addr(&ui.selected_thread)).map(|m| m.sender.clone()).unwrap_or_else(|| ui.selected_thread.clone());
                            let disp = if cname == ui.selected_thread { format_phone(&ui.selected_thread) } else { cname };
                            draw_avatar(g, detail_x + 34.0, 76.0, 16.0, &disp);
                            draw_text(g, &disp, 13.5, true, white, detail_x + 58.0, 58.0, detail_w - 120.0, 19.0, false);
                            draw_text(g, &format_phone(&ui.selected_thread), 11.0, false, muted, detail_x + 58.0, 77.0, detail_w - 120.0, 16.0, false);
                            if let Some(code) = ui.active_thread_otp(phone) {
                                if let Some(r) = hits.iter().find(|h| h.id == ControlId::SmsCopyCodeBtn) {
                                    fill_round_rect(g, if ui.hover_id == Some(ControlId::SmsCopyCodeBtn) { accent } else { green }, r.x, r.y, r.w, r.h, 15.0);
                                    draw_text(g, &format!("Copy {code}"), 11.5, true, white, r.x, r.y, r.w, r.h, true);
                                }
                            }
                            if let Some(r) = hits.iter().find(|h| h.id == ControlId::HeaderCallBtn) {
                                fill_round_rect(g, if ui.hover_id == Some(ControlId::HeaderCallBtn) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 16.0);
                                draw_text(g, "☎", 14.0, false, white, r.x, r.y, r.w, r.h, true);
                            }
                        }
                        fill_rect(g, border, detail_x, 102.0, detail_w, 1.0);

                        // Chat bubbles (iMessage style: gray left #2C2C2E, blue right #0A84FF) — clipped with soft top/bottom edge fades
                        if !ui.selected_thread.is_empty() {
                            let conv = phone.conversation_for(&ui.selected_thread);
                            let clip_top = 103.0_f32;
                            let clip_bot = (h - 58.0).max(clip_top + 1.0);
                            GdipSetClipRect(g, detail_x, clip_top, detail_w, clip_bot - clip_top, CombineModeReplace);
                            let mut by = clip_bot - 10.0 + ui.chat_scroll;
                            let max_bw = (detail_w * 0.66).clamp(180.0, 440.0);
                            for m in conv.iter().rev() {
                                let cpl = ((max_bw - 26.0) / 7.1).max(16.0) as usize;
                                let lines = ((m.body.chars().count() + cpl - 1) / cpl).clamp(1, 6);
                                let bh = 16.0 + lines as f32 * 18.0;
                                by -= bh + 8.0;
                                if by + bh < clip_top - 4.0 { break; }
                                if by > clip_bot + 4.0 { continue; }
                                let bw = ((m.body.chars().count() as f32 * 7.2 + 28.0).min(max_bw)).max(64.0);
                                let bx = if m.is_me { w - 20.0 - bw } else { detail_x + 20.0 };
                                fill_round_rect(g, if m.is_me { accent } else { argb(255, 44, 44, 46) }, bx, by, bw, bh, 15.0);
                                draw_text_wrap(g, &m.body, 12.5, false, white, bx + 12.0, by + 7.0, bw - 24.0, bh - 12.0);
                            }
                            // Soft 18px fade at top & bottom edges so messages glide in smoothly
                            let bg_r = ((detail_bg >> 16) & 0xFF) as u8;
                            let bg_g = ((detail_bg >> 8) & 0xFF) as u8;
                            let bg_b = (detail_bg & 0xFF) as u8;
                            for step in 0..6 {
                                let a = (220 - step * 36).max(0) as u8;
                                let col = argb(a, bg_r, bg_g, bg_b);
                                let sy = step as f32 * 3.0;
                                fill_rect(g, col, detail_x, clip_top + sy, detail_w, 3.2);
                                fill_rect(g, col, detail_x, clip_bot - 3.0 - sy, detail_w, 3.2);
                            }
                            GdipResetClip(g);
                            // Solid bottom composer bar backdrop + top divider
                            fill_rect(g, detail_bg, detail_x, clip_bot, detail_w, h - clip_bot);
                            fill_rect(g, border, detail_x, clip_bot, detail_w, 1.0);
                        }

                        // Bottom composer
                        if let Some(r) = hits.iter().find(|h| h.id == ControlId::SmsAttachBtn) {
                            fill_round_rect(g, if ui.hover_id == Some(ControlId::SmsAttachBtn) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 15.0);
                            draw_text(g, "+", 17.0, false, muted, r.x, r.y - 1.0, r.w, r.h, true);
                        }
                        if let Some(r) = hits.iter().find(|h| h.id == ControlId::SmsBodyInput) {
                            fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 17.0);
                            stroke_round_rect(g, if ui.focus == FocusField::SmsBody { accent } else { border }, 1.0, r.x, r.y, r.w, r.h, 17.0);
                            let bd = if ui.sms_body.is_empty() && ui.focus != FocusField::SmsBody { "Text Message".to_string() }
                                else if ui.focus == FocusField::SmsBody { format!("{}|", ui.sms_body) }
                                else { ui.sms_body.clone() };
                            draw_text(g, &bd, 12.5, false, if ui.sms_body.is_empty() { dim } else { white }, r.x + 14.0, r.y, r.w - 24.0, r.h, false);
                        }
                        if let Some(r) = hits.iter().find(|h| h.id == ControlId::SmsSendBtn) {
                            fill_round_rect(g, if !ui.sms_body.is_empty() { accent } else { card_bg }, r.x, r.y, r.w, r.h, 15.0);
                            draw_text(g, "↑", 15.0, true, white, r.x, r.y, r.w, r.h, true);
                        }
                    }
                    AppTab::Calls => {
                        draw_text(g, "Calls", 15.0, true, white, SIDE_W + 14.0, 14.0, 160.0, 26.0, false);
                        if ui.selected_call_number.is_empty() {
                            if let Some(c) = phone.calls.first() { ui.selected_call_number = c.number.clone(); }
                        }
                        for r in hits.iter() {
                            if let ControlId::CallRow(i) = r.id {
                                if let Some(c) = phone.calls.get(i) {
                                    let sel = !ui.selected_call_number.is_empty() && norm_addr(&ui.selected_call_number) == norm_addr(&c.number);
                                    let hov = ui.hover_id == Some(r.id);
                                    if sel { fill_round_rect(g, sel_bg, r.x, r.y, r.w, r.h, 10.0); }
                                    else if hov { fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 10.0); }
                                    let disp = if c.name == c.number { format_phone(&c.number) } else { c.name.clone() };
                                    draw_avatar(g, r.x + 24.0, r.y + r.h * 0.5, 16.0, &disp);
                                    let name_col = if c.call_type == "Missed" { red } else { white };
                                    draw_text(g, &disp, 13.0, true, name_col, r.x + 48.0, r.y + 8.0, r.w - 104.0, 18.0, false);
                                    draw_text_right(g, &c.time_str, 10.5, false, dim, r.x + r.w - 58.0, r.y + 8.0, 50.0, 18.0);
                                    draw_text(g, &c.call_type, 11.5, false, if c.call_type == "Missed" { red } else { muted }, r.x + 48.0, r.y + 27.0, r.w - 64.0, 16.0, false);
                                }
                            }
                        }

                        // Top-right Dialpad toggle + Search
                        if let Some(r) = hits.iter().find(|h| h.id == ControlId::CallDialpadToggle) {
                            fill_round_rect(g, if ui.show_dialpad { accent } else if ui.hover_id == Some(ControlId::CallDialpadToggle) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 15.0);
                            draw_text(g, "#", 14.0, true, white, r.x, r.y, r.w, r.h, true);
                        }
                        if let Some(r) = hits.iter().find(|h| h.id == ControlId::SearchInput) {
                            fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 15.0);
                            draw_text(g, "Search", 12.0, false, dim, r.x + 12.0, r.y, r.w - 22.0, r.h, false);
                        }

                        if ui.show_dialpad {
                            if let Some(r) = hits.iter().find(|h| h.id == ControlId::CallNumberInput) {
                                fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 10.0);
                                stroke_round_rect(g, if ui.focus == FocusField::CallNumber { accent } else { border }, 1.0, r.x, r.y, r.w, r.h, 10.0);
                                let cd = if ui.call_number.is_empty() { "Enter number...".to_string() } else { ui.call_number.clone() };
                                draw_text(g, &cd, 16.0, true, if ui.call_number.is_empty() { dim } else { white }, r.x, r.y, r.w, r.h, true);
                            }
                            for r in hits.iter() {
                                if let ControlId::DialKey(ch) = r.id {
                                    fill_round_rect(g, if ui.hover_id == Some(r.id) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 28.0);
                                    draw_text(g, &ch.to_string(), 19.0, true, white, r.x, r.y, r.w, r.h, true);
                                }
                            }
                            if let Some(r) = hits.iter().find(|h| h.id == ControlId::CallDialBtn) {
                                fill_round_rect(g, green, r.x, r.y, r.w, r.h, 20.0);
                                draw_glyph(g, "\u{E717}", 13.5, white, r.x + 26.0, r.y, 20.0, r.h);
                                draw_text(g, "Call", 14.0, true, white, r.x + 50.0, r.y, r.w - 56.0, r.h, false);
                            }
                        } else if !ui.selected_call_number.is_empty() {
                            let history = phone.calls_for(&ui.selected_call_number);
                            let disp = history.first().map(|c| if c.name == c.number { format_phone(&c.number) } else { c.name.clone() }).unwrap_or_else(|| format_phone(&ui.selected_call_number));
                            let cx = detail_x + detail_w * 0.5;
                            draw_avatar(g, cx, 114.0, 34.0, &disp);
                            draw_text(g, &disp, 17.5, true, white, detail_x + 20.0, 158.0, detail_w - 40.0, 24.0, true);
                            draw_text(g, &format_phone(&ui.selected_call_number), 12.5, false, muted, detail_x + 20.0, 182.0, detail_w - 40.0, 18.0, true);

                            for (id, glyph, lbl) in [(ControlId::CallDetailCallBtn, "\u{E717}", "Call"), (ControlId::CallDetailMsgBtn, "\u{E8BD}", "Message"), (ControlId::CallDetailCopyBtn, "\u{E8C8}", "Copy")] {
                                if let Some(r) = hits.iter().find(|h| h.id == id) {
                                    fill_round_rect(g, if ui.hover_id == Some(id) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 16.0);
                                    draw_glyph(g, glyph, 12.0, white, r.x + 12.0, r.y, 18.0, r.h);
                                    draw_text(g, lbl, 12.0, true, white, r.x + 32.0, r.y, r.w - 38.0, r.h, false);
                                }
                            }

                            // Call history card
                            let card_x = detail_x + 28.0;
                            let card_w = detail_w - 56.0;
                            let card_h = (history.len().min(6) as f32 * 48.0).max(56.0);
                            fill_round_rect(g, card_bg, card_x, 264.0, card_w, card_h, 12.0);
                            for (idx, c) in history.iter().take(6).enumerate() {
                                let cy = 264.0 + idx as f32 * 48.0;
                                if idx > 0 { fill_rect(g, border, card_x + 14.0, cy, card_w - 28.0, 1.0); }
                                let missed = c.call_type == "Missed";
                                draw_text(g, if c.time_str.is_empty() { &c.call_type } else { &c.time_str }, 12.5, true, if missed { red } else { white }, card_x + 16.0, cy + 7.0, card_w - 100.0, 18.0, false);
                                draw_text(g, &c.call_type, 11.5, false, if missed { red } else { muted }, card_x + 16.0, cy + 25.0, card_w - 100.0, 16.0, false);
                                draw_text_right(g, &format_duration(c.duration_s), 12.0, false, muted, card_x + card_w - 76.0, cy, 60.0, 48.0);
                            }
                        }
                    }
                    AppTab::Contacts => {
                        draw_text(g, "Contacts", 15.0, true, white, SIDE_W + 14.0, 14.0, 160.0, 26.0, false);
                        if let Some(r) = hits.iter().find(|h| h.id == ControlId::SearchInput) {
                            fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 8.0);
                            stroke_round_rect(g, if ui.focus == FocusField::Search { accent } else { border }, 1.0, r.x, r.y, r.w, r.h, 8.0);
                            let sdisp = if ui.search_query.is_empty() && ui.focus != FocusField::Search { "Search contacts".to_string() }
                                else if ui.focus == FocusField::Search { format!("{}|", ui.search_query) }
                                else { ui.search_query.clone() };
                            draw_text(g, &sdisp, 12.0, false, if ui.search_query.is_empty() { dim } else { white }, r.x + 10.0, r.y, r.w - 18.0, r.h, false);
                        }
                        let contacts = ui.filtered_contacts(phone);
                        if contacts.is_empty() {
                            draw_text(g, "Syncing contacts from phone...", 12.5, false, dim, SIDE_W + 14.0, 96.0, LIST_W - 28.0, 24.0, false);
                        } else {
                            for r in hits.iter() {
                                if let ControlId::ContactRow(i) = r.id {
                                    if let Some(ct) = contacts.get(i) {
                                        let sel = ui.selected_contact_idx == i;
                                        let hov = ui.hover_id == Some(r.id);
                                        if sel { fill_round_rect(g, sel_bg, r.x, r.y, r.w, r.h, 9.0); }
                                        else if hov { fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 9.0); }
                                        draw_avatar(g, r.x + 22.0, r.y + r.h * 0.5, 14.0, &ct.name);
                                        draw_text(g, &ct.name, 13.0, true, white, r.x + 44.0, r.y + 7.0, r.w - 52.0, 17.0, false);
                                        draw_text(g, &format_phone(&ct.number), 11.0, false, muted, r.x + 44.0, r.y + 25.0, r.w - 52.0, 15.0, false);
                                    }
                                }
                            }
                            if let Some(ct) = contacts.get(ui.selected_contact_idx).or_else(|| contacts.first()) {
                                let cx = detail_x + detail_w * 0.5;
                                draw_avatar(g, cx, 122.0, 36.0, &ct.name);
                                draw_text(g, &ct.name, 18.5, true, white, detail_x + 20.0, 168.0, detail_w - 40.0, 26.0, true);
                                draw_text(g, &format_phone(&ct.number), 13.0, false, muted, detail_x + 20.0, 194.0, detail_w - 40.0, 18.0, true);
                                for (id, glyph, lbl) in [(ControlId::ContactCallBtn, "\u{E717}", "Call"), (ControlId::ContactMsgBtn, "\u{E8BD}", "Message")] {
                                    if let Some(r) = hits.iter().find(|h| h.id == id) {
                                        fill_round_rect(g, if ui.hover_id == Some(id) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 17.0);
                                        draw_glyph(g, glyph, 12.5, white, r.x + 14.0, r.y, 18.0, r.h);
                                        draw_text(g, lbl, 12.5, true, white, r.x + 34.0, r.y, r.w - 40.0, r.h, false);
                                    }
                                }
                            }
                        }
                    }
                    AppTab::Photos => {
                        if let Some(p) = ui.selected_photo_idx.and_then(|i| phone.photos.get(i)) {
                            let full_path = full_photo_path(&p.name);
                            let is_full = full_path.is_some();
                            let display_path = full_path.as_ref().map(|fp| fp.to_string_lossy().into_owned()).unwrap_or_else(|| p.path.clone());

                            if let Some(r) = hits.iter().find(|h| h.id == ControlId::PhotoCloseBtn) {
                                fill_round_rect(g, if ui.hover_id == Some(ControlId::PhotoCloseBtn) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 16.0);
                                draw_text(g, "← Back", 12.5, true, white, r.x, r.y, r.w, r.h, true);
                            }
                            draw_text(g, &p.name, 13.5, true, white, SIDE_W + 114.0, 12.0, (w - SIDE_W - 410.0).max(120.0), 19.0, false);
                            let badge = if is_full { "Full-Res Ready" } else { "Thumbnail • Fetching Full-Res..." };
                            draw_text(g, badge, 11.0, false, if is_full { green } else { muted }, SIDE_W + 114.0, 31.0, 260.0, 16.0, false);

                            for (id, glyph, lbl) in [
                                (ControlId::PhotoCopyBtn, "\u{E8C8}", "Copy"),
                                (ControlId::PhotoSaveBtn, "\u{E74E}", "Save"),
                                (ControlId::PhotoOpenExtBtn, "\u{E8A7}", "Open"),
                            ] {
                                if let Some(r) = hits.iter().find(|h| h.id == id) {
                                    fill_round_rect(g, if ui.hover_id == Some(id) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 16.0);
                                    draw_glyph(g, glyph, 12.0, white, r.x + 10.0, r.y, 18.0, r.h);
                                    draw_text(g, lbl, 12.0, true, white, r.x + 30.0, r.y, r.w - 34.0, r.h, false);
                                }
                            }

                            let cx = SIDE_W + 20.0;
                            let cy = 58.0;
                            let cw = (w - SIDE_W - 40.0).max(260.0);
                            let ch = (h - 78.0).max(200.0);
                            fill_round_rect(g, argb(255, 14, 14, 17), cx, cy, cw, ch, 14.0);
                            let img = ui.get_or_load_photo(&display_path);
                            if !img.is_null() {
                                let (mut iw, mut ih) = (0u32, 0u32);
                                GdipGetImageWidth(img, &mut iw);
                                GdipGetImageHeight(img, &mut ih);
                                if iw > 0 && ih > 0 {
                                    let sc = ((cw - 24.0) / iw as f32).min((ch - 24.0) / ih as f32);
                                    let dw = iw as f32 * sc;
                                    let dh = ih as f32 * sc;
                                    draw_image_cover(g, img, cx + (cw - dw) * 0.5, cy + (ch - dh) * 0.5, dw, dh, 8.0);
                                }
                            }
                            stroke_round_rect(g, border, 1.0, cx, cy, cw, ch, 14.0);
                        } else {
                            draw_text(g, &format!("Photos ({})", phone.photos.len()), 16.0, true, white, SIDE_W + 20.0, 16.0, 260.0, 28.0, false);
                            if phone.photos.is_empty() {
                                draw_text(g, "Syncing recent phone photos over Wi-Fi...", 13.0, false, dim, SIDE_W + 20.0, 64.0, 360.0, 24.0, false);
                            } else {
                                for r in hits.iter() {
                                    if let ControlId::PhotoTile(i) = r.id {
                                        if let Some(p) = phone.photos.get(i) {
                                            fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 10.0);
                                            let img = ui.get_or_load_photo(&p.path);
                                            if !img.is_null() { draw_image_cover(g, img, r.x, r.y, r.w, r.h, 10.0); }
                                            if ui.hover_id == Some(r.id) { stroke_round_rect(g, accent, 2.0, r.x, r.y, r.w, r.h, 10.0); }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    AppTab::Camera => {
                        let area_w = (w - SIDE_W).max(320.0);
                        draw_text(g, "Camera Link (Virtual Webcam)", 16.0, true, white, SIDE_W + 24.0, 16.0, 340.0, 28.0, false);
                        let vcam_ok = is_vcam_registered();
                        let vcam_badge = if vcam_ok { "Virtual Webcam: PhoneLink Rust Camera (Ready)" } else { "MJPEG Stream Ready" };
                        draw_text_right(g, vcam_badge, 11.5, true, if vcam_ok { green } else { muted }, SIDE_W + 20.0, 20.0, area_w - 44.0, 22.0);

                        // 16:9 Live Preview Canvas
                        let max_pw = (area_w - 48.0).min(760.0);
                        let max_ph = (h - 196.0).max(200.0);
                        let mut pw_cam = max_pw;
                        let mut ph_cam = pw_cam * 9.0 / 16.0;
                        if ph_cam > max_ph {
                            ph_cam = max_ph;
                            pw_cam = ph_cam * 16.0 / 9.0;
                        }
                        let px_cam = SIDE_W + (area_w - pw_cam) * 0.5;
                        let py_cam = 58.0 + (max_ph - ph_cam) * 0.5;
                        fill_round_rect(g, argb(255, 14, 14, 17), px_cam, py_cam, pw_cam, ph_cam, 14.0);

                        let total_rot = phone.total_camera_rot();
                        if (phone.camera_seq != ui.cam_img_seq || total_rot != ui.cam_img_rot) && !phone.camera_jpeg.is_empty() {
                            if !ui.cam_img.is_null() { GdipDisposeImage(ui.cam_img); }
                            ui.cam_img = load_image_from_jpeg_bytes(&phone.camera_jpeg);
                            apply_rotation(ui.cam_img, total_rot);
                            ui.cam_img_seq = phone.camera_seq;
                            ui.cam_img_rot = total_rot;
                        }
                        if !ui.cam_img.is_null() && phone.camera_active {
                            // Aspect-fit inside the 16:9 frame so portrait & landscape never stretch!
                            let (mut iw, mut ih) = (0u32, 0u32);
                            GdipGetImageWidth(ui.cam_img, &mut iw);
                            GdipGetImageHeight(ui.cam_img, &mut ih);
                            if iw > 0 && ih > 0 {
                                let sc = (pw_cam / iw as f32).min(ph_cam / ih as f32);
                                let dw = iw as f32 * sc;
                                let dh = ih as f32 * sc;
                                draw_image_cover(g, ui.cam_img, px_cam + (pw_cam - dw) * 0.5, py_cam + (ph_cam - dh) * 0.5, dw, dh, 10.0);
                            }
                        } else {
                            draw_glyph(g, "\u{E722}", 42.0, dim, px_cam, py_cam + ph_cam * 0.34, pw_cam, 48.0);
                            draw_text(g, "Click Start Camera to stream your phone as a Windows webcam", 13.0, false, muted, px_cam + 20.0, py_cam + ph_cam * 0.56, pw_cam - 40.0, 24.0, true);
                        }
                        stroke_round_rect(g, if phone.camera_active { accent } else { border }, 1.2, px_cam, py_cam, pw_cam, ph_cam, 14.0);

                        // Action Buttons
                        let lens_lbl = format!("Lens: {}", phone.camera_lens);
                        let rot_lbl = format!("Rotate {}°", total_rot);
                        let torch_lbl = if phone.camera_torch { "Torch: On" } else { "Torch" };
                        let start_lbl = if phone.camera_active { "Stop Camera" } else { "Start Camera" };
                        for (id, glyph, lbl, active_col) in [
                            (ControlId::CamToggle, if phone.camera_active { "\u{E71A}" } else { "\u{E722}" }, start_lbl, if phone.camera_active { red } else { accent }),
                            (ControlId::CamSwitchLens, "\u{E895}", lens_lbl.as_str(), card_bg),
                            (ControlId::CamRotate, "\u{E7AD}", rot_lbl.as_str(), card_bg),
                            (ControlId::CamToggleTorch, "\u{E754}", torch_lbl, if phone.camera_torch { argb(255, 217, 119, 6) } else { card_bg }),
                            (ControlId::CamSnapshot, "\u{E722}", "Snapshot", card_bg),
                        ] {
                            if let Some(r) = hits.iter().find(|h| h.id == id) {
                                let bg = if active_col != card_bg { active_col } else if ui.hover_id == Some(id) { sel_bg } else { card_bg };
                                fill_round_rect(g, bg, r.x, r.y, r.w, r.h, 18.0);
                                draw_glyph(g, glyph, 12.5, white, r.x + 12.0, r.y, 18.0, r.h);
                                draw_text(g, lbl, 12.0, true, white, r.x + 32.0, r.y, r.w - 38.0, r.h, false);
                            }
                        }
                        if let Some(r) = hits.iter().find(|h| h.id == ControlId::CamCopyUrl) {
                            fill_round_rect(g, if ui.hover_id == Some(ControlId::CamCopyUrl) { sel_bg } else { argb(255, 28, 28, 32) }, r.x, r.y, r.w, r.h, 14.0);
                            draw_text(g, "OBS / Browser URL: http://127.0.0.1:41717/camera.mjpeg", 11.0, false, muted, r.x, r.y, r.w, r.h, true);
                        }
                    }
                    AppTab::Settings => {
                        let sx = SIDE_W + 28.0;
                        let sw = (w - SIDE_W - 56.0).min(640.0).max(300.0);
                        let sc = ui.list_scroll;
                        draw_text(g, "Settings", 18.0, true, white, sx, 18.0 - sc, 260.0, 28.0, false);
                        draw_text(g, "Background & Two-Way Sync", 12.0, true, muted, sx, 50.0 - sc, 320.0, 18.0, false);
                        draw_text(g, "Startup & WinRust Side Pane", 12.0, true, muted, sx, 332.0 - sc, 320.0, 18.0, false);

                        let rows = [
                            (ControlId::ToggleMinimizeToTray, "Minimize to System Tray on Close", "Keep PhoneLink Rust running in the tray when you close the window", ui.settings.minimize_to_tray),
                            (ControlId::ToggleWindowsNotifs, "Windows Notification Popups", "Show native Windows popups when new phone alerts or files arrive", ui.settings.windows_notifs),
                            (ControlId::ToggleAutoClipboard, "Auto Two-Way Clipboard Sync", "Automatically sync copied text between your PC and paired Android phone", ui.settings.auto_clipboard),
                            (ControlId::ToggleHideOldUnnamed, "Hide Old Unnamed Messages (>30d)", "Hide conversations from unsaved numbers older than 30 days", ui.settings.hide_old_unnamed),
                            (ControlId::ToggleRunAtStartup, "Run at Windows Startup", "Start PhoneLink Rust automatically in the background when you sign in", ui.settings.run_at_startup),
                            (ControlId::ToggleStartPane, "Start Menu Side Pane", "Show PhoneLink companion beside WinRust's Start Menu", ui.settings.start_menu_pane),
                            (ControlId::ToggleQuickPane, "Quick Settings Side Pane", "Show PhoneLink companion beside WinRust's Quick Settings panel", ui.settings.quick_settings_pane),
                            (ControlId::ToggleWinRustTheme, "Follow WinRust Theme", "Automatically match WinRust's active colors and corner style", ui.settings.follow_winrust_theme),
                        ];
                        for (id, title, desc, on) in rows {
                            if let Some(r) = hits.iter().find(|h| h.id == id) {
                                if r.y + r.h < 0.0 || r.y > h { continue; }
                                fill_round_rect(g, if ui.hover_id == Some(id) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 12.0);
                                stroke_round_rect(g, border, 1.0, r.x, r.y, r.w, r.h, 12.0);
                                draw_text(g, title, 13.0, true, white, r.x + 16.0, r.y + 9.0, r.w - 90.0, 19.0, false);
                                draw_text(g, desc, 11.5, false, muted, r.x + 16.0, r.y + 29.0, r.w - 90.0, 17.0, false);
                                let tx = r.x + r.w - 58.0;
                                let ty = r.y + (r.h - 24.0) * 0.5;
                                fill_round_rect(g, if on { accent } else { argb(255, 62, 64, 70) }, tx, ty, 42.0, 24.0, 12.0);
                                let kx = if on { tx + 21.0 } else { tx + 3.0 };
                                fill_ellipse(g, white, kx, ty + 3.0, 18.0, 18.0);
                            }
                        }

                        // Security & Pairing card
                        let sec_y = 622.0 - sc;
                        let active_pin = phone.active_pair_pin().map(|s| s.to_string());
                        let active_fp = phone.active_pair_fp().map(|s| s.to_string());
                        let pending_sas = phone.active_pending_sas().map(|s| s.to_string());
                        let sec_h = if pending_sas.is_some() { 172.0 } else if active_pin.is_some() { 268.0 } else { 102.0 };
                        draw_text(g, "Security & Privacy", 12.0, true, muted, sx, sec_y, 260.0, 18.0, false);
                        fill_round_rect(g, card_bg, sx, sec_y + 24.0, sw, sec_h, 12.0);
                        stroke_round_rect(g, border, 1.0, sx, sec_y + 24.0, sw, sec_h, 12.0);
                        let pstatus = if let Some(ref sas) = pending_sas {
                            format!("Verify Match Code on Phone: {} {}", &sas[..3], &sas[3..])
                        } else if active_pin.is_some() {
                            "Pairing Open — Scan QR below or tap Pair (Code) on Phone".to_string()
                        } else if phone.pair_cfg.paired {
                            format!("Paired & Encrypted (ECDH + AES-256-GCM) • PC ID: {}", phone.pair_cfg.pc_id)
                        } else {
                            "Not paired yet — click below to generate a Pairing QR".to_string()
                        };
                        draw_text(g, &pstatus, 12.5, true, if active_pin.is_some() || pending_sas.is_some() { argb(255, 255, 214, 102) } else { green }, sx + 16.0, sec_y + 36.0, sw - 32.0, 20.0, false);
                        draw_text(g, "Zero cloud accounts. ECDH P-256 + pubkey-pinned QR / SAS approval.", 11.5, false, muted, sx + 16.0, sec_y + 55.0, sw - 32.0, 16.0, false);
                        if let Some(r) = hits.iter().rev().find(|h| h.id == ControlId::PairPhone && h.y > 200.0 - sc) {
                            fill_round_rect(g, if ui.hover_id == Some(ControlId::PairPhone) { sel_bg } else { accent }, r.x, r.y, r.w, r.h, 17.0);
                            draw_text(g, "Generate Pairing QR", 12.0, true, white, r.x, r.y, r.w, r.h, true);
                        }
                        if let Some(r) = hits.iter().find(|h| h.id == ControlId::UnpairPhone) {
                            fill_round_rect(g, if ui.hover_id == Some(ControlId::UnpairPhone) { red } else { argb(255, 62, 34, 38) }, r.x, r.y, r.w, r.h, 17.0);
                            draw_text(g, "Unpair & Rotate Key", 12.0, true, white, r.x, r.y, r.w, r.h, true);
                        }
                        if pending_sas.is_some() {
                            if let Some(r) = hits.iter().find(|h| h.id == ControlId::ApproveSas) {
                                fill_round_rect(g, green, r.x, r.y, r.w, r.h, 16.0);
                                draw_text(g, "Approve Match", 12.0, true, white, r.x, r.y, r.w, r.h, true);
                            }
                            if let Some(r) = hits.iter().find(|h| h.id == ControlId::DenySas) {
                                fill_round_rect(g, red, r.x, r.y, r.w, r.h, 16.0);
                                draw_text(g, "Deny", 12.0, true, white, r.x, r.y, r.w, r.h, true);
                            }
                        } else if let (Some(ref pin), Some(ref fp)) = (active_pin, active_fp) {
                            let ip = if phone.pair_cfg.pc_id.starts_with("demo") { "192.168.1.42".to_string() } else { local_lan_ipv4() };
                            let uri = format!("phonelink://pair?ip={ip}&pin={pin}&id={}&fp={fp}", phone.pair_cfg.pc_id);
                            if let Some(qr) = encode_qr_v5_l(uri.as_bytes()) {
                                let cell = 3.5_f32;
                                let quiet = 10.0_f32;
                                let box_sz = qr.size as f32 * cell + quiet * 2.0;
                                let qx = sx + 16.0;
                                let qy = sec_y + 124.0;
                                fill_round_rect(g, argb(255, 255, 255, 255), qx, qy, box_sz, box_sz, 8.0);
                                let black = argb(255, 16, 16, 20);
                                for r_i in 0..qr.size {
                                    for c_i in 0..qr.size {
                                        if qr.get(r_i, c_i) {
                                            fill_rect(g, black, qx + quiet + c_i as f32 * cell, qy + quiet + r_i as f32 * cell, cell + 0.15, cell + 0.15);
                                        }
                                    }
                                }
                                let tx = qx + box_sz + 18.0;
                                let tw = (sw - box_sz - 50.0).max(120.0);
                                draw_text(g, "Scan with Phone Camera", 13.5, true, white, tx, qy + 16.0, tw, 22.0, false);
                                draw_text_wrap(
                                    g,
                                    &format!("Scan this pubkey-pinned QR code on your Android phone, or tap 'Pair (Verify Code)' in the app for 1-click SAS approval.\n\nPC IP: {ip}"),
                                    11.5,
                                    false,
                                    muted,
                                    tx,
                                    qy + 44.0,
                                    tw,
                                    100.0,
                                );
                            }
                        }
                    }
                }

                // Floating Toast Pill
                if !ui.toast.is_empty() {
                    fill_round_rect(g, argb(235, 34, 34, 38), w - 316.0, h - 92.0, 296.0, 30.0, 15.0);
                    stroke_round_rect(g, accent, 1.0, w - 316.0, h - 92.0, 296.0, 30.0, 15.0);
                    draw_text(g, &ui.toast, 12.0, true, white, w - 306.0, h - 92.0, 276.0, 30.0, true);
                }
            }

            GdipDeleteGraphics(g);
        }

        BitBlt(hdc, 0, 0, pw, ph, mem_dc, 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        DeleteObject(mem_bmp);
        DeleteDC(mem_dc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_otp_extraction_and_categories() {
        assert_eq!(extract_otp_code("G-482913 is your Google verification code."), Some("482913".into()));
        assert_eq!(extract_otp_code("Your one-time login code is 123-456."), Some("123456".into()));
        assert_eq!(extract_otp_code("Use security code 839201 to sign in."), Some("839201".into()));
        assert_eq!(extract_otp_code("See you in 2026! Total is $1250."), None);
        assert_eq!(classify_thread("22395", "22395", "G-482913 is your Google verification code."), MsgCategory::Codes);
        assert_eq!(classify_thread("89800", "89800", "20% off today! Reply STOP to opt out."), MsgCategory::Promo);
        assert_eq!(classify_thread("+15551234567", "Alex", "Hey are we still on for dinner?"), MsgCategory::Personal);
    }
}
