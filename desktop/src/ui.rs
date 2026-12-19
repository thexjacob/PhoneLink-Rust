use std::collections::HashMap;
use std::ptr;

use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Graphics::GdiPlus::*;

use crate::phone::{norm_addr, ContactItem, PhoneState};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AppTab {
    Notifications,
    Messages,
    Calls,
    Contacts,
    Photos,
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
    NotifReplyInput,
    NotifReplySendBtn,
    SmsNewBtn,
    SmsRow(usize),
    SmsToInput,
    SmsBodyInput,
    SmsAttachBtn,
    SmsSendBtn,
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
    pub winrust_theme: WinRustTheme,
    pub active_tab: AppTab,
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
    pub list_scroll: f32,
    pub chat_scroll: f32,
    pub toast: String,
    pub photo_cache: HashMap<String, *mut GpImage>,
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
            winrust_theme: WinRustTheme::load(),
            active_tab: AppTab::Messages,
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
            list_scroll: 0.0,
            chat_scroll: 0.0,
            toast: String::new(),
            photo_cache: HashMap::new(),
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
        if q.is_empty() || self.active_tab != AppTab::Messages {
            return all;
        }
        all.into_iter()
            .filter(|(addr, sender, body, _)| {
                addr.to_lowercase().contains(&q)
                    || sender.to_lowercase().contains(&q)
                    || body.to_lowercase().contains(&q)
            })
            .collect()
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
            hits.push(HitRect { id: ControlId::TileDnd, x: 14.0, y: ty, w: tw, h: 42.0 });
            hits.push(HitRect { id: ControlId::TileRinger, x: 22.0 + tw, y: ty, w: tw, h: 42.0 });
            hits.push(HitRect { id: ControlId::TileFindPhone, x: 14.0, y: ty + 48.0, w: tw, h: 42.0 });
            hits.push(HitRect { id: ControlId::TileSendFiles, x: 22.0 + tw, y: ty + 48.0, w: tw, h: 42.0 });

            // Media buttons in side pane
            let my = h - 108.0;
            hits.push(HitRect { id: ControlId::MediaPrev, x: w * 0.5 - 52.0, y: my + 24.0, w: 30.0, h: 24.0 });
            hits.push(HitRect { id: ControlId::MediaPlayPause, x: w * 0.5 - 15.0, y: my + 24.0, w: 30.0, h: 24.0 });
            hits.push(HitRect { id: ControlId::MediaNext, x: w * 0.5 + 22.0, y: my + 24.0, w: 30.0, h: 24.0 });

            // Bottom Open App + Refresh
            hits.push(HitRect { id: ControlId::OpenFullApp, x: 14.0, y: h - 46.0, w: w - 68.0, h: 34.0 });
            hits.push(HitRect { id: ControlId::Refresh, x: w - 48.0, y: h - 46.0, w: 34.0, h: 34.0 });
            return hits;
        }

        // === 3-Column Full App Layout ===
        const SIDE_W: f32 = 236.0;
        const LIST_W: f32 = 272.0;

        // 1. Left Sidebar: 2x3 Quick Control Tiles
        let tile_w = (SIDE_W - 32.0) * 0.5;
        let tile_h = 44.0;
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
            let ty = tile_y0 + row as f32 * (tile_h + 7.0);
            hits.push(HitRect { id, x: tx, y: ty, w: tile_w, h: tile_h });
        }

        // 2. Left Sidebar: Nav items
        let nav_y0 = tile_y0 + 3.0 * (tile_h + 7.0) + 14.0;
        let nav_items = [
            ControlId::TabNotifications,
            ControlId::TabMessages,
            ControlId::TabCalls,
            ControlId::TabContacts,
            ControlId::TabPhotos,
        ];
        for (i, id) in nav_items.iter().enumerate() {
            hits.push(HitRect { id: *id, x: 10.0, y: nav_y0 + i as f32 * 34.0, w: SIDE_W - 20.0, h: 30.0 });
        }

        // 3. Left Sidebar: Bottom Now Playing card buttons
        let media_y = h - 98.0;
        let btn_y = media_y + 56.0;
        let mid_x = SIDE_W * 0.5;
        hits.push(HitRect { id: ControlId::MediaPrev, x: mid_x - 54.0, y: btn_y, w: 32.0, h: 24.0 });
        hits.push(HitRect { id: ControlId::MediaPlayPause, x: mid_x - 16.0, y: btn_y, w: 32.0, h: 24.0 });
        hits.push(HitRect { id: ControlId::MediaNext, x: mid_x + 22.0, y: btn_y, w: 32.0, h: 24.0 });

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
                // Right detail top-right Pin & Dismiss buttons
                hits.push(HitRect { id: ControlId::NotifPinBtn, x: w - 84.0, y: 14.0, w: 30.0, h: 30.0 });
                hits.push(HitRect { id: ControlId::NotifDismissBtn, x: w - 46.0, y: 14.0, w: 30.0, h: 30.0 });
                // Bottom Reply pill
                hits.push(HitRect { id: ControlId::NotifReplyInput, x: detail_x + 18.0, y: h - 50.0, w: detail_w - 72.0, h: 34.0 });
                hits.push(HitRect { id: ControlId::NotifReplySendBtn, x: w - 46.0, y: h - 48.0, w: 30.0, h: 30.0 });
            }
            AppTab::Messages => {
                let threads = self.filtered_threads(phone);
                let mut ry = 54.0 - self.list_scroll;
                for (i, _) in threads.iter().enumerate() {
                    if ry + 62.0 > 46.0 && ry < h - 8.0 {
                        hits.push(HitRect { id: ControlId::SmsRow(i), x: SIDE_W + 8.0, y: ry, w: LIST_W - 16.0, h: 60.0 });
                    }
                    ry += 64.0;
                }
                // Top-right Compose + Search pill
                let sw = 200.0f32.min(detail_w * 0.45);
                hits.push(HitRect { id: ControlId::SmsNewBtn, x: w - sw - 54.0, y: 12.0, w: 30.0, h: 30.0 });
                hits.push(HitRect { id: ControlId::SearchInput, x: w - sw - 16.0, y: 12.0, w: sw, h: 30.0 });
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

unsafe fn draw_phone_mini_icon(g: *mut GpGraphics, x: f32, y: f32) {
    // Mini smartphone with wallpaper preview (just like nnnlog/phone-link!)
    fill_round_rect(g, argb(255, 22, 24, 28), x, y, 24.0, 40.0, 5.0);
    stroke_round_rect(g, argb(180, 180, 190, 204), 1.2, x, y, 24.0, 40.0, 5.0);
    fill_round_rect(g, argb(255, 118, 182, 232), x + 2.5, y + 3.0, 19.0, 22.0, 3.0);
    fill_round_rect(g, argb(255, 86, 152, 92), x + 2.5, y + 21.0, 19.0, 16.0, 3.0);
    fill_ellipse(g, argb(255, 245, 235, 180), x + 13.0, y + 6.0, 5.0, 5.0);
}

unsafe fn draw_sidebar_bg(g: *mut GpGraphics, w: f32, h: f32) {
    // Subtle frosted-glass dark gradient mimicking wallpaper-tinted translucency
    fill_rect(g, argb(255, 44, 48, 52), 0.0, 0.0, w, h);
    fill_ellipse(g, argb(42, 160, 116, 86), w * 0.38, 18.0, 140.0, 140.0);
    fill_ellipse(g, argb(38, 92, 134, 102), -20.0, h * 0.56, 220.0, 240.0);
    fill_rect(g, argb(80, 28, 30, 34), 0.0, 0.0, w, h);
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
            let tile_bg = argb(150, 74, 78, 84);
            let tile_hov = argb(190, 90, 94, 102);
            let accent = argb(255, 10, 132, 255);
            let border = argb(255, 48, 48, 52);
            let white = argb(255, 245, 245, 247);
            let muted = argb(255, 152, 152, 160);
            let dim = argb(255, 106, 106, 114);
            let green = argb(255, 48, 209, 88);
            let red = argb(255, 255, 69, 58);

            let hits = ui.layout_hits(phone);

            if ui.pane_mode {
                // === WINRUST START MENU SIDE PANE (Follows live WinRust theme!) ===
                let th = ui.winrust_theme;
                let r_outer = if th.square { 0.5 } else { 14.0 };
                let r_card = if th.square { 0.5 } else { 10.0 };
                let r_btn = if th.square { 0.5 } else { 9.0 };
                let on_acc = th.on_accent();
                let status_ok = if th.light { argb(255, 22, 148, 62) } else { green };

                fill_rect(g, th.bg, 0.0, 0.0, w, h);
                if th.glass {
                    let sheen = if th.light { argb(30, 255, 255, 255) } else { argb(18, 255, 255, 255) };
                    fill_ellipse(g, sheen, -30.0, -40.0, w + 60.0, 180.0);
                }
                stroke_round_rect(g, th.line, 1.0, 0.5, 0.5, w - 1.0, h - 1.0, r_outer);

                draw_phone_mini_icon(g, 16.0, 18.0);
                draw_text(g, &phone.device_name, 14.5, true, th.text, 50.0, 18.0, w - 64.0, 22.0, false);
                let sub = if phone.battery_pct >= 0 {
                    format!("{}  •  {}%{}", phone.transport.label(), phone.battery_pct, if phone.charging { " ⚡" } else { "" })
                } else {
                    phone.transport.label().to_string()
                };
                draw_text(g, &sub, 11.5, false, if phone.wifi_is_fresh() { status_ok } else { th.dim }, 50.0, 39.0, w - 64.0, 18.0, false);

                // 2x2 Quick Tiles
                for r in hits.iter() {
                    let (t1, t2, active) = match r.id {
                        ControlId::TileDnd => ("Do Not Disturb", if phone.dnd_enabled { "On" } else { "Off" }, phone.dnd_enabled),
                        ControlId::TileRinger => ("Ringer", phone.ringer_mode.as_str(), phone.ringer_mode != "Sound"),
                        ControlId::TileFindPhone => ("Find Phone", "Ring", false),
                        ControlId::TileSendFiles => ("Send Files", "Pick", false),
                        _ => continue,
                    };
                    let hov = ui.hover_id == Some(r.id);
                    fill_round_rect(g, if active { th.accent } else if hov { th.active } else { th.hover }, r.x, r.y, r.w, r.h, r_card);
                    stroke_round_rect(g, th.line, 0.8, r.x, r.y, r.w, r.h, r_card);
                    draw_text(g, t1, 11.5, true, if active { on_acc } else { th.text }, r.x + 10.0, r.y + 5.0, r.w - 16.0, 16.0, false);
                    draw_text(g, t2, 10.5, false, if active { on_acc } else { th.dim }, r.x + 10.0, r.y + 21.0, r.w - 16.0, 15.0, false);
                }

                // Recent Notifications / Messages feed
                let mut y = 178.0;
                draw_text(g, "Recent Activity", 11.5, true, th.dim, 16.0, y, w - 32.0, 18.0, false);
                y += 22.0;
                if phone.notifications.is_empty() && phone.messages.is_empty() {
                    fill_round_rect(g, th.hover, 14.0, y, w - 28.0, 56.0, r_card);
                    draw_text(g, "No recent notifications or texts", 12.0, false, th.dim, 24.0, y, w - 48.0, 56.0, true);
                } else {
                    for n in phone.notifications.iter().take(4) {
                        if y + 54.0 > h - 116.0 { break; }
                        fill_round_rect(g, th.hover, 14.0, y, w - 28.0, 50.0, r_card);
                        draw_app_badge(g, 22.0, y + 11.0, 26.0, &n.app);
                        draw_text(g, &n.title, 12.0, true, th.text, 56.0, y + 7.0, w - 122.0, 17.0, false);
                        draw_text_right(g, &n.time_str, 10.0, false, th.dim, w - 66.0, y + 7.0, 44.0, 16.0);
                        draw_text(g, &n.body, 11.0, false, th.dim, 56.0, y + 25.0, w - 80.0, 17.0, false);
                        y += 56.0;
                    }
                    for (addr, sender, body, tstr) in phone.sms_threads().into_iter().take(3) {
                        if y + 54.0 > h - 116.0 { break; }
                        fill_round_rect(g, th.hover, 14.0, y, w - 28.0, 50.0, r_card);
                        let disp = if sender == addr { format_phone(&addr) } else { sender };
                        draw_avatar(g, 35.0, y + 25.0, 13.0, &disp);
                        draw_text(g, &disp, 12.0, true, th.text, 56.0, y + 7.0, w - 122.0, 17.0, false);
                        draw_text_right(g, &tstr, 10.0, false, th.dim, w - 66.0, y + 7.0, 44.0, 16.0);
                        draw_text(g, &body, 11.0, false, th.dim, 56.0, y + 25.0, w - 80.0, 17.0, false);
                        y += 56.0;
                    }
                }

                // Mini Now Playing bar
                let my = h - 108.0;
                fill_round_rect(g, th.hover, 14.0, my, w - 28.0, 52.0, r_card);
                stroke_round_rect(g, th.line, 0.8, 14.0, my, w - 28.0, 52.0, r_card);
                let mt = if phone.media.title.is_empty() { "No Media Playing" } else { &phone.media.title };
                draw_text(g, mt, 11.5, true, th.text, 24.0, my + 5.0, w - 48.0, 17.0, true);
                for (id, lbl) in [(ControlId::MediaPrev, "⏮"), (ControlId::MediaPlayPause, if phone.media.playing { "⏸" } else { "▶" }), (ControlId::MediaNext, "⏭")] {
                    if let Some(r) = hits.iter().find(|h| h.id == id) {
                        if ui.hover_id == Some(id) { fill_round_rect(g, th.active, r.x, r.y, r.w, r.h, 6.0); }
                        draw_text(g, lbl, 13.0, true, th.text, r.x, r.y, r.w, r.h, true);
                    }
                }

                // Bottom Open App + Refresh
                for (id, lbl, is_acc) in [(ControlId::OpenFullApp, "Open PhoneLink", true), (ControlId::Refresh, "↻", false)] {
                    if let Some(r) = hits.iter().find(|h| h.id == id) {
                        let bg_col = if is_acc { th.accent } else if ui.hover_id == Some(id) { th.active } else { th.hover };
                        let fg_col = if is_acc { on_acc } else { th.text };
                        fill_round_rect(g, bg_col, r.x, r.y, r.w, r.h, r_btn);
                        draw_text(g, lbl, 12.5, true, fg_col, r.x, r.y, r.w, r.h, true);
                    }
                }
            } else {
                // =============================================================
                // FULL 3-COLUMN APP (nnnlog/phone-link design)
                // =============================================================
                const SIDE_W: f32 = 236.0;
                const LIST_W: f32 = 272.0;
                let detail_x = SIDE_W + LIST_W;
                let detail_w = (w - detail_x).max(320.0);

                // Column 1: Left Frosted Sidebar
                draw_sidebar_bg(g, SIDE_W, h);
                fill_rect(g, argb(255, 56, 58, 62), SIDE_W - 1.0, 0.0, 1.0, h);

                // Device header
                draw_phone_mini_icon(g, 16.0, 18.0);
                draw_text(g, &phone.device_name, 14.0, true, white, 48.0, 18.0, SIDE_W - 60.0, 20.0, false);
                let bat_txt = if phone.battery_pct >= 0 {
                    format!("{}%{}", phone.battery_pct, if phone.charging { " ⚡" } else { "" })
                } else {
                    phone.transport.label().to_string()
                };
                let wifi_dot = if phone.wifi_is_fresh() { green } else { muted };
                fill_ellipse(g, wifi_dot, 49.0, 44.0, 7.0, 7.0);
                draw_text(g, &bat_txt, 11.5, false, argb(230, 220, 224, 230), 61.0, 38.0, SIDE_W - 72.0, 18.0, false);

                // 2x3 Quick Control Tiles
                for r in hits.iter() {
                    let (t1, t2, active) = match r.id {
                        ControlId::TileDnd => ("Do Not Disturb", if phone.dnd_enabled { "On" } else { "Off" }, phone.dnd_enabled),
                        ControlId::TileRinger => ("Ringer", phone.ringer_mode.as_str(), phone.ringer_mode != "Sound"),
                        ControlId::TileClipboard => ("Clipboard", "Send PC", false),
                        ControlId::TileFindPhone => ("Find Phone", "Ring", false),
                        ControlId::TileSendFiles => ("Send Files", "Pick/Drop", false),
                        ControlId::TileScreenshot => ("Screenshot", "Capture", false),
                        _ => continue,
                    };
                    let hov = ui.hover_id == Some(r.id);
                    fill_round_rect(g, if active { accent } else if hov { tile_hov } else { tile_bg }, r.x, r.y, r.w, r.h, 10.0);
                    draw_text(g, t1, 11.0, true, white, r.x + 9.0, r.y + 6.0, r.w - 14.0, 16.0, false);
                    draw_text(g, t2, 10.5, false, if active { argb(235, 255, 255, 255) } else { argb(200, 200, 204, 212) }, r.x + 9.0, r.y + 22.0, r.w - 14.0, 15.0, false);
                }

                // Nav items with right-aligned badge counts
                let nav_meta = [
                    (ControlId::TabNotifications, AppTab::Notifications, "Notifications", phone.notifications.len()),
                    (ControlId::TabMessages, AppTab::Messages, "Messages", phone.sms_threads().len()),
                    (ControlId::TabCalls, AppTab::Calls, "Calls", phone.calls.len()),
                    (ControlId::TabContacts, AppTab::Contacts, "Contacts", phone.contacts.len()),
                    (ControlId::TabPhotos, AppTab::Photos, "Photos", phone.photos.len()),
                ];
                for (id, tab, label, count) in nav_meta {
                    if let Some(r) = hits.iter().find(|h| h.id == id) {
                        let sel = ui.active_tab == tab;
                        let hov = ui.hover_id == Some(id);
                        if sel { fill_round_rect(g, argb(170, 96, 100, 106), r.x, r.y, r.w, r.h, 8.0); }
                        else if hov { fill_round_rect(g, argb(90, 96, 100, 106), r.x, r.y, r.w, r.h, 8.0); }
                        // Accent dot/glyph
                        fill_ellipse(g, if sel { white } else { accent }, r.x + 12.0, r.y + 11.0, 8.0, 8.0);
                        draw_text(g, label, 13.0, sel, white, r.x + 28.0, r.y, r.w - 64.0, r.h, false);
                        if count > 0 {
                            draw_text_right(g, &count.to_string(), 11.5, false, argb(190, 210, 214, 222), r.x + r.w - 42.0, r.y, 32.0, r.h);
                        }
                    }
                }

                // Bottom Now Playing card
                let media_y = h - 98.0;
                fill_round_rect(g, argb(150, 56, 62, 58), 12.0, media_y, SIDE_W - 24.0, 86.0, 12.0);
                // Album art square (warm gradient coral/orange)
                fill_round_rect(g, argb(255, 206, 92, 68), 22.0, media_y + 10.0, 42.0, 42.0, 8.0);
                stroke_round_rect(g, argb(140, 255, 220, 200), 1.2, 29.0, media_y + 17.0, 28.0, 28.0, 14.0);
                fill_ellipse(g, argb(180, 255, 235, 220), 40.0, media_y + 28.0, 6.0, 6.0);
                let mtitle = if phone.media.title.is_empty() { "Nothing Playing" } else { &phone.media.title };
                let martist = if phone.media.artist.is_empty() {
                    if phone.media.app.is_empty() { "Phone Media" } else { &phone.media.app }
                } else { &phone.media.artist };
                draw_text(g, mtitle, 12.0, true, white, 72.0, media_y + 11.0, SIDE_W - 92.0, 18.0, false);
                draw_text(g, martist, 11.0, false, argb(200, 210, 214, 218), 72.0, media_y + 29.0, SIDE_W - 92.0, 16.0, false);
                for (id, lbl) in [(ControlId::MediaPrev, "⏮"), (ControlId::MediaPlayPause, if phone.media.playing { "⏸" } else { "▶" }), (ControlId::MediaNext, "⏭")] {
                    if let Some(r) = hits.iter().find(|h| h.id == id) {
                        if ui.hover_id == Some(id) { fill_round_rect(g, tile_hov, r.x, r.y, r.w, r.h, 6.0); }
                        draw_text(g, lbl, 13.5, true, white, r.x, r.y, r.w, r.h, true);
                    }
                }

                // Column 2 & 3 Backgrounds
                if ui.active_tab == AppTab::Photos {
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
                            for (id, lbl, act) in [(ControlId::NotifPinBtn, "📌", pinned), (ControlId::NotifDismissBtn, "×", false)] {
                                if let Some(r) = hits.iter().find(|h| h.id == id) {
                                    fill_round_rect(g, if act { accent } else if ui.hover_id == Some(id) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 15.0);
                                    draw_text(g, lbl, 13.0, true, white, r.x, r.y, r.w, r.h, true);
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
                        draw_text(g, "Messages", 15.0, true, white, SIDE_W + 14.0, 14.0, 180.0, 26.0, false);
                        let threads = ui.filtered_threads(phone);
                        if ui.selected_thread.is_empty() && ui.focus != FocusField::SmsTo {
                            if let Some((a, _, _, _)) = threads.first() { ui.selected_thread = a.clone(); }
                        }
                        if threads.is_empty() {
                            draw_text(g, "Syncing SMS threads over Wi-Fi...", 12.5, false, dim, SIDE_W + 14.0, 68.0, LIST_W - 28.0, 24.0, false);
                        } else {
                            for r in hits.iter() {
                                if let ControlId::SmsRow(i) = r.id {
                                    if let Some((addr, sender, body, tstr)) = threads.get(i) {
                                        let sel = !ui.selected_thread.is_empty() && norm_addr(&ui.selected_thread) == norm_addr(addr);
                                        let hov = ui.hover_id == Some(r.id);
                                        if sel { fill_round_rect(g, sel_bg, r.x, r.y, r.w, r.h, 10.0); }
                                        else if hov { fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 10.0); }
                                        let disp = if sender == addr { format_phone(addr) } else { sender.clone() };
                                        draw_avatar(g, r.x + 26.0, r.y + r.h * 0.5, 18.0, &disp);
                                        draw_text(g, &disp, 13.0, true, white, r.x + 52.0, r.y + 8.0, r.w - 110.0, 18.0, false);
                                        draw_text_right(g, tstr, 10.5, false, dim, r.x + r.w - 58.0, r.y + 8.0, 50.0, 18.0);
                                        draw_text(g, body, 11.5, false, muted, r.x + 52.0, r.y + 28.0, r.w - 62.0, 24.0, false);
                                    }
                                }
                            }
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
                            if let Some(r) = hits.iter().find(|h| h.id == ControlId::HeaderCallBtn) {
                                fill_round_rect(g, if ui.hover_id == Some(ControlId::HeaderCallBtn) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 16.0);
                                draw_text(g, "☎", 14.0, false, white, r.x, r.y, r.w, r.h, true);
                            }
                        }
                        fill_rect(g, border, detail_x, 102.0, detail_w, 1.0);

                        // Chat bubbles (iMessage style: gray left #2C2C2E, blue right #0A84FF)
                        if !ui.selected_thread.is_empty() {
                            let conv = phone.conversation_for(&ui.selected_thread);
                            let mut by = h - 66.0 + ui.chat_scroll;
                            let max_bw = (detail_w * 0.66).clamp(180.0, 440.0);
                            for m in conv.iter().rev() {
                                let cpl = ((max_bw - 26.0) / 7.1).max(16.0) as usize;
                                let lines = ((m.body.chars().count() + cpl - 1) / cpl).clamp(1, 6);
                                let bh = 16.0 + lines as f32 * 18.0;
                                by -= bh + 8.0;
                                if by + bh < 106.0 { break; }
                                if by > h - 60.0 { continue; }
                                let bw = ((m.body.chars().count() as f32 * 7.2 + 28.0).min(max_bw)).max(64.0);
                                let bx = if m.is_me { w - 20.0 - bw } else { detail_x + 20.0 };
                                fill_round_rect(g, if m.is_me { accent } else { argb(255, 44, 44, 46) }, bx, by, bw, bh, 15.0);
                                draw_text_wrap(g, &m.body, 12.5, false, white, bx + 12.0, by + 7.0, bw - 24.0, bh - 12.0);
                            }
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
                                draw_text(g, "☎  Call", 14.0, true, white, r.x, r.y, r.w, r.h, true);
                            }
                        } else if !ui.selected_call_number.is_empty() {
                            let history = phone.calls_for(&ui.selected_call_number);
                            let disp = history.first().map(|c| if c.name == c.number { format_phone(&c.number) } else { c.name.clone() }).unwrap_or_else(|| format_phone(&ui.selected_call_number));
                            let cx = detail_x + detail_w * 0.5;
                            draw_avatar(g, cx, 114.0, 34.0, &disp);
                            draw_text(g, &disp, 17.5, true, white, detail_x + 20.0, 158.0, detail_w - 40.0, 24.0, true);
                            draw_text(g, &format_phone(&ui.selected_call_number), 12.5, false, muted, detail_x + 20.0, 182.0, detail_w - 40.0, 18.0, true);

                            for (id, lbl) in [(ControlId::CallDetailCallBtn, "☎ Call"), (ControlId::CallDetailMsgBtn, "💬 Message"), (ControlId::CallDetailCopyBtn, "Copy")] {
                                if let Some(r) = hits.iter().find(|h| h.id == id) {
                                    fill_round_rect(g, if ui.hover_id == Some(id) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 16.0);
                                    draw_text(g, lbl, 12.0, true, white, r.x, r.y, r.w, r.h, true);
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
                                for (id, lbl) in [(ControlId::ContactCallBtn, "☎  Call"), (ControlId::ContactMsgBtn, "💬  Message")] {
                                    if let Some(r) = hits.iter().find(|h| h.id == id) {
                                        fill_round_rect(g, if ui.hover_id == Some(id) { sel_bg } else { card_bg }, r.x, r.y, r.w, r.h, 17.0);
                                        draw_text(g, lbl, 12.5, true, white, r.x, r.y, r.w, r.h, true);
                                    }
                                }
                            }
                        }
                    }
                    AppTab::Photos => {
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
