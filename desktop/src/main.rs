#![windows_subsystem = "windows"]

mod camera;
mod crypto;
mod phone;
mod qr;
mod ui;

use std::collections::HashSet;
use std::mem::{size_of, zeroed};
use std::os::windows::process::CommandExt;
use std::ptr;
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Graphics::GdiPlus::{
    GdipCreateBitmapFromFile, GdipCreateHBITMAPFromBitmap, GdipDisposeImage, GpBitmap, GpImage,
};
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW};
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(lp_mutex_attributes: *const core::ffi::c_void, b_initial_owner: i32, lp_name: *const u16) -> HANDLE;
}
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_ESCAPE, VK_RETURN, VK_TAB};
use windows_sys::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, ShellExecuteW, Shell_NotifyIconW, HDROP,
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::phone::*;
use crate::ui::*;

const WM_REFRESH_UI: u32 = WM_APP + 1;
const WM_TOAST: u32 = WM_APP + 2;
const WM_TRAYICON: u32 = WM_APP + 3;
const NIN_BALLOONUSERCLICK: u32 = 0x0405;
const TRAY_ICON_ID: u32 = 1;
const ID_TRAY_OPEN: usize = 2001;
const ID_TRAY_CLIP: usize = 2002;
const ID_TRAY_RING: usize = 2003;
const ID_TRAY_CAM: usize = 2004;
const ID_TRAY_QUIT: usize = 2005;
const TIMER_POLL: usize = 1;
const TIMER_SNAP: usize = 2;
const TIMER_CAM: usize = 3;
const TIMER_TOAST: usize = 4;

fn wide_null(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

fn is_clipboard_excluded() -> bool {
    unsafe {
        let f1 = RegisterClipboardFormatW(wide_null("ExcludeClipboardContentFromMonitorProcessing").as_ptr());
        if f1 != 0 && IsClipboardFormatAvailable(f1) != 0 {
            return true;
        }
        let f2 = RegisterClipboardFormatW(wide_null("CanIncludeInClipboardHistory").as_ptr());
        if f2 != 0 && IsClipboardFormatAvailable(f2) != 0 {
            if OpenClipboard(ptr::null_mut()) != 0 {
                let mut excluded = false;
                let h = GetClipboardData(f2);
                if !h.is_null() {
                    let p = GlobalLock(h) as *const u32;
                    if !p.is_null() {
                        if *p == 0 { excluded = true; }
                        GlobalUnlock(h);
                    }
                }
                CloseClipboard();
                if excluded { return true; }
            }
        }
        false
    }
}

fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd) == 0 { return None; }
        let handle = GetClipboardData(13);
        let mut out = None;
        if !handle.is_null() {
            let ptr = GlobalLock(handle) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while *ptr.add(len) != 0 && len < 65536 { len += 1; }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len)));
                GlobalUnlock(handle);
            }
        }
        CloseClipboard();
        out
    }
}

fn write_clipboard_text(hwnd: HWND, text: &str) {
    unsafe {
        if OpenClipboard(hwnd) == 0 { return; }
        EmptyClipboard();
        let w = wide_null(text);
        let bytes = w.len() * 2;
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if !hmem.is_null() {
            let p = GlobalLock(hmem) as *mut u16;
            if !p.is_null() {
                ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                GlobalUnlock(hmem);
                SetClipboardData(13, hmem);
            }
        }
        CloseClipboard();
    }
}

/// Writes sensitive text (such as a 2FA code) to the Windows clipboard while flagging it
/// to be excluded from Win+V Clipboard History, Cloud Clipboard, and clipboard monitors.
fn write_sensitive_clipboard_text(hwnd: HWND, text: &str) {
    unsafe {
        if OpenClipboard(hwnd) == 0 { return; }
        EmptyClipboard();
        let w = wide_null(text);
        let bytes = w.len() * 2;
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if !hmem.is_null() {
            let p = GlobalLock(hmem) as *mut u16;
            if !p.is_null() {
                ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                GlobalUnlock(hmem);
                SetClipboardData(13, hmem);
            }
        }
        for fmt_name in [
            "ExcludeClipboardContentFromMonitorProcessing",
            "CanIncludeInClipboardHistory",
            "CanUploadToCloudClipboard",
        ] {
            let fmt = RegisterClipboardFormatW(wide_null(fmt_name).as_ptr());
            if fmt != 0 {
                let hm = GlobalAlloc(GMEM_MOVEABLE, 4);
                if !hm.is_null() {
                    let p = GlobalLock(hm) as *mut u32;
                    if !p.is_null() {
                        *p = 0;
                        GlobalUnlock(hm);
                        SetClipboardData(fmt, hm);
                    }
                }
            }
        }
        CloseClipboard();
    }
}

fn copy_image_to_clipboard(hwnd: HWND, path: &str) -> bool {
    unsafe {
        let wpath = wide_null(path);
        let mut bmp: *mut GpBitmap = ptr::null_mut();
        if GdipCreateBitmapFromFile(wpath.as_ptr(), &mut bmp) != 0 || bmp.is_null() {
            return false;
        }
        let mut hbmp: HBITMAP = ptr::null_mut();
        let st = GdipCreateHBITMAPFromBitmap(bmp, &mut hbmp, 0xFF00_0000);
        GdipDisposeImage(bmp as *mut GpImage);
        if st != 0 || hbmp.is_null() {
            return false;
        }
        let mut bm: BITMAP = zeroed();
        if GetObjectW(hbmp as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut _) == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
            DeleteObject(hbmp as _);
            return false;
        }
        let img_bytes = (bm.bmWidth as usize) * (bm.bmHeight as usize) * 4;
        let hdr_size = size_of::<BITMAPINFOHEADER>();
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = hdr_size as u32;
        bmi.bmiHeader.biWidth = bm.bmWidth;
        bmi.bmiHeader.biHeight = bm.bmHeight;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let hmem = GlobalAlloc(GMEM_MOVEABLE, hdr_size + img_bytes);
        if hmem.is_null() {
            DeleteObject(hbmp as _);
            return false;
        }
        let p = GlobalLock(hmem) as *mut u8;
        let mut ok = false;
        if !p.is_null() {
            ptr::copy_nonoverlapping(&bmi.bmiHeader as *const _ as *const u8, p, hdr_size);
            let hdc = GetDC(ptr::null_mut());
            let rows = GetDIBits(hdc, hbmp, 0, bm.bmHeight as u32, p.add(hdr_size) as *mut _, &mut bmi, DIB_RGB_COLORS);
            ReleaseDC(ptr::null_mut(), hdc);
            GlobalUnlock(hmem);
            if rows > 0 && OpenClipboard(hwnd) != 0 {
                EmptyClipboard();
                if !SetClipboardData(8, hmem).is_null() { // CF_DIB = 8
                    ok = true;
                }
                CloseClipboard();
            }
        }
        if !ok {
            GlobalFree(hmem);
        }
        DeleteObject(hbmp as _);
        ok
    }
}

fn copy_wide_into(dst: &mut [u16], s: &str) {
    dst.fill(0);
    for (i, u) in s.encode_utf16().take(dst.len().saturating_sub(1)).enumerate() {
        dst[i] = u;
    }
}

unsafe fn add_tray_icon(hwnd: HWND, icon: HICON) {
    let mut nid: NOTIFYICONDATAW = zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAYICON;
    nid.hIcon = icon;
    copy_wide_into(&mut nid.szTip, "PhoneLink Rust");
    Shell_NotifyIconW(NIM_ADD, &nid);
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    Shell_NotifyIconW(NIM_DELETE, &nid);
}

unsafe fn show_tray_popup(hwnd: HWND, title: &str, body: &str) {
    let mut nid: NOTIFYICONDATAW = zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = NIIF_INFO;
    copy_wide_into(&mut nid.szInfoTitle, title);
    copy_wide_into(&mut nid.szInfo, body);
    Shell_NotifyIconW(NIM_MODIFY, &nid);
}

unsafe fn show_tray_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() { return; }
    let add = |id: usize, label: &str| {
        let w = wide_null(label);
        AppendMenuW(menu, MF_STRING, id, w.as_ptr());
    };
    add(ID_TRAY_OPEN, "Open PhoneLink Rust");
    add(ID_TRAY_CLIP, "Send PC Clipboard to Phone");
    add(ID_TRAY_RING, "Find Phone (Ring)");
    add(ID_TRAY_CAM, "Open Camera Link");
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    add(ID_TRAY_QUIT, "Quit PhoneLink Rust");

    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, ptr::null());
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
}

unsafe fn restore_window(hwnd: HWND) {
    ShowWindow(hwnd, SW_SHOW);
    ShowWindow(hwnd, SW_RESTORE);
    SetForegroundWindow(hwnd);
}

fn show_open_file(hwnd: HWND) -> Option<String> {
    let mut buf = [0u16; 1024];
    let filter: Vec<u16> = "All Files\0*.*\0\0".encode_utf16().collect();
    let title = wide_null("Send File to Phone");
    let mut ofn: OPENFILENAMEW = unsafe { zeroed() };
    ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = hwnd;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
    if unsafe { GetOpenFileNameW(&mut ofn) } != 0 {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    } else {
        None
    }
}

struct App {
    hwnd: HWND,
    ui: UiState,
    phone: Arc<Mutex<PhoneState>>,
    pane_visible: bool,
    last_start_rect: RECT,
    quitting: bool,
    last_synced_clip: String,
    last_phone_clip_seq: u64,
    last_event_seq: u64,
    seen_notif_keys: HashSet<String>,
    notifs_seeded: bool,
}

impl App {
    fn new(hwnd: HWND, pane_mode: bool, phone: Arc<Mutex<PhoneState>>) -> Self {
        Self {
            hwnd,
            ui: UiState::new(pane_mode),
            phone,
            pane_visible: !pane_mode,
            last_start_rect: unsafe { zeroed() },
            quitting: false,
            last_synced_clip: String::new(),
            last_phone_clip_seq: 0,
            last_event_seq: 0,
            seen_notif_keys: HashSet::new(),
            notifs_seeded: false,
        }
    }

    fn process_sync_updates(&mut self) {
        if self.ui.pane_mode { return; }
        let (clip_update, event_update, new_notif) = if let Ok(p) = self.phone.lock() {
            let cu = if p.phone_clip_seq != self.last_phone_clip_seq && !p.phone_clip_text.is_empty() {
                Some((p.phone_clip_seq, p.phone_clip_text.clone()))
            } else {
                None
            };
            let eu = if p.incoming_event_seq != self.last_event_seq && !p.incoming_event_title.is_empty() {
                Some((p.incoming_event_seq, p.incoming_event_title.clone(), p.incoming_event_body.clone()))
            } else {
                None
            };
            let mut nn = None;
            if !p.notifications.is_empty() {
                if !self.notifs_seeded {
                    for n in &p.notifications {
                        let k = if !n.key.is_empty() { n.key.clone() } else { format!("{}:{}:{}", n.app, n.title, n.body) };
                        self.seen_notif_keys.insert(k);
                    }
                    self.notifs_seeded = true;
                } else {
                    for n in &p.notifications {
                        let k = if !n.key.is_empty() { n.key.clone() } else { format!("{}:{}:{}", n.app, n.title, n.body) };
                        if self.seen_notif_keys.insert(k) && nn.is_none() {
                            let title = if n.title.is_empty() { n.app.clone() } else { format!("{} • {}", n.app, n.title) };
                            let body = if n.body.is_empty() { n.title.clone() } else { n.body.clone() };
                            nn = Some((title, body));
                        }
                    }
                    if self.seen_notif_keys.len() > 200 {
                        self.seen_notif_keys.clear();
                        for n in &p.notifications {
                            let k = if !n.key.is_empty() { n.key.clone() } else { format!("{}:{}:{}", n.app, n.title, n.body) };
                            self.seen_notif_keys.insert(k);
                        }
                    }
                }
            }
            (cu, eu, nn)
        } else {
            (None, None, None)
        };

        if let Some((seq, txt)) = clip_update {
            self.last_phone_clip_seq = seq;
            if self.ui.settings.auto_clipboard {
                self.last_synced_clip = txt.clone();
                write_clipboard_text(self.hwnd, &txt);
                self.set_toast("Clipboard synced from phone");
            }
        }
        if let Some((seq, title, body)) = event_update {
            self.last_event_seq = seq;
            self.set_toast(body.clone());
            if self.ui.settings.windows_notifs {
                unsafe { show_tray_popup(self.hwnd, &title, &body); }
            }
        } else if let Some((title, body)) = new_notif {
            if self.ui.settings.windows_notifs {
                unsafe { show_tray_popup(self.hwnd, &title, &body); }
            }
        }
    }

    fn update_dpi_and_size(&mut self) {
        unsafe {
            let dpi = GetDpiForWindow(self.hwnd);
            self.ui.dpi_scale = if dpi >= 96 { dpi as f32 / 96.0 } else { 1.0 };
            let mut rc: RECT = zeroed();
            GetClientRect(self.hwnd, &mut rc);
            self.ui.phys_width = (rc.right - rc.left).max(1);
            self.ui.phys_height = (rc.bottom - rc.top).max(1);
            self.ui.width = (self.ui.phys_width as f32 / self.ui.dpi_scale).round().max(1.0) as i32;
            self.ui.height = (self.ui.phys_height as f32 / self.ui.dpi_scale).round().max(1.0) as i32;
        }
    }

    fn invalidate(&self) { unsafe { InvalidateRect(self.hwnd, ptr::null(), 0); } }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.ui.toast = msg.into();
        if !self.ui.toast.is_empty() {
            unsafe { SetTimer(self.hwnd, TIMER_TOAST, 3500, None); }
        }
    }

    fn trigger_poll(&self) {
        let phone = Arc::clone(&self.phone);
        let hwnd_raw = self.hwnd as isize;
        std::thread::spawn(move || {
            poll_adb_once(&phone);
            unsafe { PostMessageW(hwnd_raw as HWND, WM_REFRESH_UI, 0, 0); }
        });
    }

    fn send_current_sms(&mut self) {
        let to = if !self.ui.selected_thread.is_empty() { self.ui.selected_thread.clone() } else { self.ui.sms_to.clone() };
        let body = self.ui.sms_body.clone();
        let msg = action_send_sms(&self.phone, &to, &body);
        if msg.starts_with("Sent SMS") {
            self.ui.sms_body.clear();
            if self.ui.selected_thread.is_empty() && !to.trim().is_empty() { self.ui.selected_thread = to.trim().to_string(); }
        }
        self.ui.toast = msg;
        self.invalidate();
    }

    fn send_notif_reply(&mut self) {
        let key = self.ui.selected_notif_key.clone();
        let text = self.ui.notif_reply_text.clone();
        let msg = action_reply_notif(&self.phone, &key, &text);
        if msg.starts_with("Sent reply") {
            self.ui.notif_reply_text.clear();
        }
        self.ui.toast = msg;
        self.invalidate();
    }

    fn dial_current_number(&mut self) {
        let num = self.ui.call_number.clone();
        self.ui.toast = action_place_call(&self.phone, &num);
        self.invalidate();
    }

    fn pick_and_send_file(&mut self) {
        if let Some(path) = show_open_file(self.hwnd) {
            self.ui.toast = "Sending file...".into();
            self.invalidate();
            let (phone, hwnd_raw) = (Arc::clone(&self.phone), self.hwnd as isize);
            std::thread::spawn(move || {
                let boxed = Box::new(action_push_file(&phone, &path));
                unsafe { PostMessageW(hwnd_raw as HWND, WM_TOAST, 0, Box::into_raw(boxed) as LPARAM); }
            });
        }
    }

    fn snap_to_winrust_start(&mut self) {
        unsafe {
            let cfg = AppSettings::load();
            self.ui.settings = cfg;
            if !cfg.start_menu_pane && !cfg.quick_settings_pane {
                if self.pane_visible {
                    ShowWindow(self.hwnd, SW_HIDE);
                    self.pane_visible = false;
                }
                return;
            }
            let cls = wide_null("topbar_fly");
            let mut show = false;
            let mut src_rc: RECT = zeroed();
            let mut after: HWND = ptr::null_mut();
            loop {
                let hw = FindWindowExW(ptr::null_mut(), after, cls.as_ptr(), ptr::null());
                if hw.is_null() { break; }
                after = hw;
                if IsWindowVisible(hw) != 0 && GetWindowRect(hw, &mut src_rc) != 0 {
                    let dpi = GetDpiForWindow(hw);
                    let scale = if dpi >= 96 { dpi as f32 / 96.0 } else { 1.0 };
                    let lw = (src_rc.right - src_rc.left) as f32 / scale;
                    let lh = (src_rc.bottom - src_rc.top) as f32 / scale;
                    let is_start = lw >= 470.0 && lh >= 340.0;
                    let is_quick = lw >= 350.0 && lw < 470.0 && lh >= 280.0;
                    if (is_start && cfg.start_menu_pane) || (is_quick && cfg.quick_settings_pane) {
                        show = true;
                        self.ui.dpi_scale = scale;
                        break;
                    }
                }
            }
            if show {
                let scale = self.ui.dpi_scale.max(1.0);
                let pane_w = (316.0 * scale).round() as i32;
                let pane_h = src_rc.bottom - src_rc.top;
                let gap = (10.0 * scale).round() as i32;
                let screen_w = GetSystemMetrics(SM_CXSCREEN);
                let mut x = src_rc.right + gap;
                if x + pane_w > screen_w - gap { x = (src_rc.left - pane_w - gap).max(gap); }
                let changed = src_rc.left != self.last_start_rect.left || src_rc.top != self.last_start_rect.top || src_rc.right != self.last_start_rect.right || src_rc.bottom != self.last_start_rect.bottom;
                if !self.pane_visible || changed {
                    let latest_theme = WinRustTheme::load();
                    if latest_theme != self.ui.winrust_theme {
                        self.ui.winrust_theme = latest_theme;
                        let dark: i32 = if latest_theme.light { 0 } else { 1 };
                        let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, &dark as *const i32 as *const _, size_of::<i32>() as u32);
                        let corner: u32 = if latest_theme.square { DWMWCP_DONOTROUND as u32 } else { DWMWCP_ROUND as u32 };
                        let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &corner as *const u32 as *const _, size_of::<u32>() as u32);
                    }
                    self.last_start_rect = src_rc;
                    SetWindowPos(self.hwnd, HWND_TOPMOST, x, src_rc.top, pane_w, pane_h, SWP_NOACTIVATE | SWP_NOOWNERZORDER);
                    if !self.pane_visible {
                        ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                        self.pane_visible = true;
                        self.trigger_poll();
                    }
                    self.update_dpi_and_size();
                    self.invalidate();
                }
            } else if self.pane_visible {
                ShowWindow(self.hwnd, SW_HIDE);
                self.pane_visible = false;
            }
        }
    }

    fn handle_click(&mut self, id: ControlId) {
        self.ui.focus = FocusField::None;
        match id {
            ControlId::TabNotifications => { self.ui.active_tab = AppTab::Notifications; self.ui.list_scroll = 0.0; }
            ControlId::TabMessages => { self.ui.active_tab = AppTab::Messages; self.ui.list_scroll = 0.0; }
            ControlId::TabCalls => { self.ui.active_tab = AppTab::Calls; self.ui.list_scroll = 0.0; self.ui.show_dialpad = false; }
            ControlId::TabContacts => { self.ui.active_tab = AppTab::Contacts; self.ui.list_scroll = 0.0; }
            ControlId::TabPhotos => { self.ui.active_tab = AppTab::Photos; self.ui.list_scroll = 0.0; self.ui.selected_photo_idx = None; }
            ControlId::TabCamera => { self.ui.active_tab = AppTab::Camera; self.ui.list_scroll = 0.0; }
            ControlId::TabSettings => { self.ui.active_tab = AppTab::Settings; self.ui.list_scroll = 0.0; self.ui.settings = AppSettings::load(); }

            // 2x3 Quick Control Tiles
            ControlId::TileDnd => { self.ui.toast = action_toggle_dnd(&self.phone); }
            ControlId::TileRinger => { self.ui.toast = action_cycle_ringer(&self.phone); }
            ControlId::TileClipboard => {
                let txt = read_clipboard_text(self.hwnd).unwrap_or_default();
                self.ui.toast = action_send_clipboard(&self.phone, &txt);
            }
            ControlId::TileFindPhone => { self.ui.toast = action_ring_phone(&self.phone); }
            ControlId::TileSendFiles | ControlId::SmsAttachBtn => { self.pick_and_send_file(); return; }
            ControlId::TileScreenshot => {
                self.ui.toast = "Capturing screenshot...".into();
                self.invalidate();
                let (phone, hwnd_raw) = (Arc::clone(&self.phone), self.hwnd as isize);
                std::thread::spawn(move || {
                    let boxed = Box::new(action_screenshot(&phone));
                    unsafe { PostMessageW(hwnd_raw as HWND, WM_TOAST, 0, Box::into_raw(boxed) as LPARAM); }
                });
                return;
            }

            // Now Playing Media Controls
            ControlId::MediaPrev => { self.ui.toast = action_media_cmd(&self.phone, "prev"); }
            ControlId::MediaPlayPause => { self.ui.toast = action_media_cmd(&self.phone, "play_pause"); }
            ControlId::MediaNext => { self.ui.toast = action_media_cmd(&self.phone, "next"); }

            // Notifications
            ControlId::ClearAllNotifs => { self.ui.toast = action_clear_all_notifs(&self.phone); self.ui.selected_notif_key.clear(); }
            ControlId::NotifRow(vi) => {
                if let Ok(p) = self.phone.lock() {
                    let ordered = self.ui.ordered_notifs(&p);
                    if let Some(&ni) = ordered.get(vi) {
                        if let Some(n) = p.notifications.get(ni) {
                            self.ui.selected_notif_key = n.key.clone();
                        }
                    }
                }
            }
            ControlId::NotifPinBtn => {
                let key = self.ui.selected_notif_key.clone();
                if let Ok(mut p) = self.phone.lock() {
                    p.toggle_pin(&key);
                    self.ui.toast = if p.is_pinned(&key) { "Pinned notification".into() } else { "Unpinned notification".into() };
                }
            }
            ControlId::NotifDismissBtn => {
                let key = self.ui.selected_notif_key.clone();
                self.ui.toast = action_dismiss_notif(&self.phone, &key);
                self.ui.selected_notif_key.clear();
            }
            ControlId::NotifCopyCodeBtn => {
                if let Some(code) = self.phone.lock().ok().and_then(|p| self.ui.active_notif_otp(&p)) {
                    self.last_synced_clip = code.clone();
                    write_sensitive_clipboard_text(self.hwnd, &code);
                    self.ui.toast = format!("Copied code {code} (excluded from Win+V)");
                }
            }
            ControlId::NotifReplyInput => self.ui.focus = FocusField::NotifReply,
            ControlId::NotifReplySendBtn => { self.send_notif_reply(); return; }

            // Messages
            ControlId::MsgCat(cat) => {
                self.ui.msg_category = cat;
                self.ui.list_scroll = 0.0;
            }
            ControlId::SmsCopyCodeBtn => {
                if let Some(code) = self.phone.lock().ok().and_then(|p| self.ui.active_thread_otp(&p)) {
                    self.last_synced_clip = code.clone();
                    write_sensitive_clipboard_text(self.hwnd, &code);
                    self.ui.toast = format!("Copied code {code} (excluded from Win+V)");
                }
            }
            ControlId::SearchInput => self.ui.focus = FocusField::Search,
            ControlId::SmsNewBtn => {
                self.ui.selected_thread.clear();
                self.ui.sms_to.clear();
                self.ui.chat_scroll = 0.0;
                self.ui.focus = FocusField::SmsTo;
            }
            ControlId::SmsRow(i) => {
                if let Ok(p) = self.phone.lock() {
                    if let Some((addr, _, _, _)) = self.ui.filtered_threads(&p).get(i) {
                        self.ui.selected_thread = addr.clone();
                        self.ui.sms_to = addr.clone();
                        self.ui.chat_scroll = 0.0;
                        self.ui.focus = FocusField::SmsBody;
                    }
                }
            }
            ControlId::SmsToInput => self.ui.focus = FocusField::SmsTo,
            ControlId::SmsBodyInput => self.ui.focus = FocusField::SmsBody,
            ControlId::SmsSendBtn => { self.send_current_sms(); return; }
            ControlId::HeaderCallBtn => {
                let num = self.ui.selected_thread.clone();
                if !num.is_empty() { self.ui.toast = action_place_call(&self.phone, &num); }
            }

            // Calls
            ControlId::CallRow(i) => {
                if let Ok(p) = self.phone.lock() {
                    if let Some(c) = p.calls.get(i) {
                        self.ui.selected_call_number = c.number.clone();
                        self.ui.call_number = c.number.clone();
                        self.ui.show_dialpad = false;
                    }
                }
            }
            ControlId::CallDialpadToggle => {
                self.ui.show_dialpad = !self.ui.show_dialpad;
                if self.ui.show_dialpad { self.ui.focus = FocusField::CallNumber; }
            }
            ControlId::CallNumberInput => self.ui.focus = FocusField::CallNumber,
            ControlId::DialKey(ch) => {
                self.ui.call_number.push(ch);
                self.ui.focus = FocusField::CallNumber;
            }
            ControlId::CallDialBtn => { self.dial_current_number(); return; }
            ControlId::CallDetailCallBtn => {
                let num = self.ui.selected_call_number.clone();
                self.ui.toast = action_place_call(&self.phone, &num);
            }
            ControlId::CallDetailMsgBtn => {
                let num = self.ui.selected_call_number.clone();
                if !num.is_empty() {
                    self.ui.active_tab = AppTab::Messages;
                    self.ui.selected_thread = num.clone();
                    self.ui.sms_to = num;
                    self.ui.focus = FocusField::SmsBody;
                }
            }
            ControlId::CallDetailCopyBtn => {
                let num = self.ui.selected_call_number.clone();
                if !num.is_empty() {
                    write_clipboard_text(self.hwnd, &num);
                    self.ui.toast = format!("Copied {num}");
                }
            }

            // Contacts
            ControlId::ContactRow(i) => { self.ui.selected_contact_idx = i; }
            ControlId::ContactCallBtn => {
                let num = self.phone.lock().ok().and_then(|p| self.ui.filtered_contacts(&p).get(self.ui.selected_contact_idx).map(|c| c.number.clone())).unwrap_or_default();
                if !num.is_empty() { self.ui.toast = action_place_call(&self.phone, &num); }
            }
            ControlId::ContactMsgBtn => {
                let num = self.phone.lock().ok().and_then(|p| self.ui.filtered_contacts(&p).get(self.ui.selected_contact_idx).map(|c| c.number.clone())).unwrap_or_default();
                if !num.is_empty() {
                    self.ui.active_tab = AppTab::Messages;
                    self.ui.selected_thread = num.clone();
                    self.ui.sms_to = num;
                    self.ui.focus = FocusField::SmsBody;
                }
            }

            // Photos
            ControlId::PhotoTile(i) => {
                self.ui.selected_photo_idx = Some(i);
                if let Some(name) = self.phone.lock().ok().and_then(|p| p.photos.get(i).map(|x| x.name.clone())) {
                    if full_photo_path(&name).is_none() {
                        self.ui.toast = action_fetch_full_photo(&self.phone, &name);
                    }
                }
            }
            ControlId::PhotoCloseBtn => {
                self.ui.selected_photo_idx = None;
            }
            ControlId::PhotoCopyBtn => {
                if let Some((name, thumb)) = self.ui.selected_photo_idx.and_then(|i| self.phone.lock().ok().and_then(|p| p.photos.get(i).map(|x| (x.name.clone(), x.path.clone())))) {
                    let src = full_photo_path(&name).map(|fp| fp.to_string_lossy().into_owned()).unwrap_or(thumb);
                    if copy_image_to_clipboard(self.hwnd, &src) {
                        self.ui.toast = "Copied photo to clipboard!".into();
                    } else {
                        self.ui.toast = "Failed to copy photo".into();
                    }
                }
            }
            ControlId::PhotoSaveBtn => {
                if let Some((name, thumb)) = self.ui.selected_photo_idx.and_then(|i| self.phone.lock().ok().and_then(|p| p.photos.get(i).map(|x| (x.name.clone(), x.path.clone())))) {
                    self.ui.toast = action_save_photo_to_pc(&name, &thumb);
                }
            }
            ControlId::PhotoOpenExtBtn => {
                if let Some((name, thumb)) = self.ui.selected_photo_idx.and_then(|i| self.phone.lock().ok().and_then(|p| p.photos.get(i).map(|x| (x.name.clone(), x.path.clone())))) {
                    let src = full_photo_path(&name).map(|fp| fp.to_string_lossy().into_owned()).unwrap_or(thumb);
                    let op = wide_null("open");
                    let target = wide_null(&src);
                    unsafe { ShellExecuteW(ptr::null_mut(), op.as_ptr(), target.as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL); }
                }
            }

            // Camera Link
            ControlId::CamToggle => { self.ui.toast = action_camera_toggle(&self.phone); }
            ControlId::CamSwitchLens => { self.ui.toast = action_camera_switch(&self.phone); }
            ControlId::CamRotate => { self.ui.toast = action_camera_rotate(&self.phone); }
            ControlId::CamToggleTorch => { self.ui.toast = action_camera_torch(&self.phone); }
            ControlId::CamSnapshot => { self.ui.toast = action_camera_snapshot(&self.phone); }
            ControlId::CamCopyUrl => {
                write_clipboard_text(self.hwnd, &camera_mjpeg_url());
                self.ui.toast = "Copied authenticated MJPEG stream URL!".into();
            }
            ControlId::PairPhone => { self.ui.toast = action_start_pairing(&self.phone); }
            ControlId::UnpairPhone => { self.ui.toast = action_unpair_phone(&self.phone); }
            ControlId::ApproveSas => {
                let sas = self.phone.lock().ok().and_then(|p| p.active_pending_sas().map(|s| s.to_string())).unwrap_or_default();
                self.ui.toast = action_approve_sas(&self.phone, &sas);
            }
            ControlId::DenySas => { self.ui.toast = action_deny_sas(&self.phone); }
            ControlId::ToggleMinimizeToTray => {
                self.ui.settings.minimize_to_tray = !self.ui.settings.minimize_to_tray;
                self.ui.settings.save();
                self.ui.toast = if self.ui.settings.minimize_to_tray { "Minimize to tray on close: On".into() } else { "Minimize to tray on close: Off".into() };
            }
            ControlId::ToggleWindowsNotifs => {
                self.ui.settings.windows_notifs = !self.ui.settings.windows_notifs;
                self.ui.settings.save();
                self.ui.toast = if self.ui.settings.windows_notifs { "Windows notification popups: On".into() } else { "Windows notification popups: Off".into() };
            }
            ControlId::ToggleAutoClipboard => {
                self.ui.settings.auto_clipboard = !self.ui.settings.auto_clipboard;
                self.ui.settings.save();
                self.ui.toast = if self.ui.settings.auto_clipboard { "Auto two-way clipboard sync: On".into() } else { "Auto two-way clipboard sync: Off".into() };
            }
            ControlId::ToggleHideOldUnnamed => {
                self.ui.settings.hide_old_unnamed = !self.ui.settings.hide_old_unnamed;
                self.ui.settings.save();
                self.ui.toast = if self.ui.settings.hide_old_unnamed { "Hiding unnamed messages > 30 days".into() } else { "Showing all unnamed messages".into() };
            }
            ControlId::ToggleStartPane => {
                self.ui.settings.start_menu_pane = !self.ui.settings.start_menu_pane;
                self.ui.settings.save();
                self.ui.toast = if self.ui.settings.start_menu_pane { "Start Menu side pane: On".into() } else { "Start Menu side pane: Off".into() };
            }
            ControlId::ToggleQuickPane => {
                self.ui.settings.quick_settings_pane = !self.ui.settings.quick_settings_pane;
                self.ui.settings.save();
                self.ui.toast = if self.ui.settings.quick_settings_pane { "Quick Settings side pane: On".into() } else { "Quick Settings side pane: Off".into() };
            }
            ControlId::ToggleWinRustTheme => {
                self.ui.settings.follow_winrust_theme = !self.ui.settings.follow_winrust_theme;
                self.ui.settings.save();
                self.ui.toast = if self.ui.settings.follow_winrust_theme { "Side pane follows WinRust theme".into() } else { "Side pane uses PhoneLink dark theme".into() };
            }
            ControlId::ToggleRunAtStartup => {
                let on = !self.ui.settings.run_at_startup;
                self.ui.settings.run_at_startup = on;
                self.ui.settings.save();
                let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                let dir = std::path::Path::new(&exe).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                let ps = if on {
                    format!(
                        "$act = New-ScheduledTaskAction -Execute '{}' -Argument '--winrust-pane' -WorkingDirectory '{}'; $trg = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME; $cfg = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero); Register-ScheduledTask -TaskName 'PhoneLinkRustPane' -Action $act -Trigger $trg -Settings $cfg -Force | Out-Null; Set-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run' -Name 'PhoneLinkRustPane' -Value '\"{}\" --winrust-pane' -ErrorAction SilentlyContinue",
                        exe.replace('\'', "''"), dir.replace('\'', "''"), exe.replace('\'', "''")
                    )
                } else {
                    "Unregister-ScheduledTask -TaskName 'PhoneLinkRustPane' -Confirm:$false -ErrorAction SilentlyContinue; Remove-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run' -Name 'PhoneLinkRustPane' -ErrorAction SilentlyContinue".to_string()
                };
                std::thread::spawn(move || {
                    let _ = std::process::Command::new("powershell.exe")
                        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps])
                        .creation_flags(0x0800_0000)
                        .status();
                });
                self.ui.toast = if on { "Run at Windows Startup: On".into() } else { "Run at Windows Startup: Off".into() };
            }

            // Side-pane specific
            ControlId::Refresh => { self.ui.toast = "Refreshing...".into(); self.trigger_poll(); }
            ControlId::OpenFullApp => {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).spawn();
                }
            }
        }
        if !self.ui.toast.is_empty() {
            unsafe { SetTimer(self.hwnd, TIMER_TOAST, 3500, None); }
        }
        self.invalidate();
    }

    fn active_input_mut(&mut self) -> Option<&mut String> {
        match self.ui.focus {
            FocusField::Search => Some(&mut self.ui.search_query),
            FocusField::NotifReply => Some(&mut self.ui.notif_reply_text),
            FocusField::SmsTo => Some(&mut self.ui.sms_to),
            FocusField::SmsBody => Some(&mut self.ui.sms_body),
            FocusField::CallNumber => Some(&mut self.ui.call_number),
            FocusField::None => None,
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
    if ptr.is_null() { return DefWindowProcW(hwnd, msg, wparam, lparam); }
    let app = &mut *ptr;

    match msg {
        WM_SIZE | WM_DPICHANGED => {
            if msg == WM_DPICHANGED {
                let suggested = *(lparam as *const RECT);
                SetWindowPos(hwnd, ptr::null_mut(), suggested.left, suggested.top, suggested.right - suggested.left, suggested.bottom - suggested.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            app.update_dpi_and_size();
            app.invalidate();
            0
        }
        WM_TIMER => {
            if wparam == TIMER_POLL {
                if app.ui.pane_mode {
                    let latest = WinRustTheme::load();
                    if latest != app.ui.winrust_theme {
                        app.ui.winrust_theme = latest;
                        app.invalidate();
                    }
                }
                app.trigger_poll();
            }
            else if wparam == TIMER_SNAP && app.ui.pane_mode { app.snap_to_winrust_start(); }
            else if wparam == TIMER_CAM && !app.ui.pane_mode && app.ui.active_tab == AppTab::Camera {
                let need_pull = app.phone.lock().ok().is_some_and(|p| !p.is_server_owner && p.camera_active);
                if need_pull && pull_local_camera_frame(&app.phone) {
                    app.invalidate();
                }
            }
            else if wparam == TIMER_TOAST {
                KillTimer(hwnd, TIMER_TOAST);
                if !app.ui.toast.is_empty() {
                    app.ui.toast.clear();
                    app.invalidate();
                }
            }
            0
        }
        WM_REFRESH_UI => {
            app.process_sync_updates();
            app.invalidate();
            0
        }
        WM_CLIPBOARDUPDATE => {
            if !app.ui.pane_mode && app.ui.settings.auto_clipboard && !is_clipboard_excluded() {
                if let Some(txt) = read_clipboard_text(hwnd) {
                    let trimmed = txt.trim();
                    if !trimmed.is_empty() && txt.len() <= 16384 && txt != app.last_synced_clip {
                        let connected = app.phone.lock().ok().is_some_and(|p| p.wifi_is_fresh());
                        if connected {
                            app.last_synced_clip = txt.clone();
                            let _ = action_send_clipboard(&app.phone, &txt);
                        }
                    }
                }
            }
            0
        }
        WM_TRAYICON => {
            let ev = (lparam as u32) & 0xFFFF;
            match ev {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    restore_window(hwnd);
                    app.invalidate();
                }
                NIN_BALLOONUSERCLICK => {
                    app.ui.active_tab = AppTab::Notifications;
                    restore_window(hwnd);
                    app.invalidate();
                }
                WM_RBUTTONUP => {
                    show_tray_menu(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_COMMAND => {
            match wparam & 0xFFFF {
                ID_TRAY_OPEN => {
                    restore_window(hwnd);
                    app.invalidate();
                }
                ID_TRAY_CLIP => {
                    let txt = read_clipboard_text(hwnd).unwrap_or_default();
                    let msg = action_send_clipboard(&app.phone, &txt);
                    app.ui.toast = msg.clone();
                    if app.ui.settings.windows_notifs {
                        show_tray_popup(hwnd, "PhoneLink Rust", &msg);
                    }
                    app.invalidate();
                }
                ID_TRAY_RING => {
                    let msg = action_ring_phone(&app.phone);
                    app.ui.toast = msg.clone();
                    if app.ui.settings.windows_notifs {
                        show_tray_popup(hwnd, "PhoneLink Rust", &msg);
                    }
                    app.invalidate();
                }
                ID_TRAY_CAM => {
                    app.ui.active_tab = AppTab::Camera;
                    restore_window(hwnd);
                    app.invalidate();
                }
                ID_TRAY_QUIT => {
                    app.quitting = true;
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            if !app.ui.pane_mode && app.ui.settings.minimize_to_tray && !app.quitting {
                ShowWindow(hwnd, SW_HIDE);
                0
            } else {
                DestroyWindow(hwnd);
                0
            }
        }
        WM_TOAST => {
            if lparam != 0 {
                let msg = *Box::from_raw(lparam as *mut String);
                app.set_toast(msg);
                app.invalidate();
            }
            0
        }
        WM_MOUSEMOVE => {
            let lx = (lparam & 0xFFFF) as i16 as f32 / app.ui.dpi_scale;
            let ly = ((lparam >> 16) & 0xFFFF) as i16 as f32 / app.ui.dpi_scale;
            let new_hov = app.phone.lock().ok().and_then(|p| app.ui.hit_test(&p, lx, ly)).map(|h| h.id);
            if new_hov != app.ui.hover_id { app.ui.hover_id = new_hov; app.invalidate(); }
            0
        }
        WM_LBUTTONDOWN => {
            let lx = (lparam & 0xFFFF) as i16 as f32 / app.ui.dpi_scale;
            let ly = ((lparam >> 16) & 0xFFFF) as i16 as f32 / app.ui.dpi_scale;
            let hit = app.phone.lock().ok().and_then(|p| app.ui.hit_test(&p, lx, ly));
            if let Some(h) = hit { app.handle_click(h.id); } else { app.ui.focus = FocusField::None; app.invalidate(); }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) as i16) as f32;
            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            ScreenToClient(hwnd, &mut pt);
            let lx = pt.x as f32 / app.ui.dpi_scale;
            if !app.ui.pane_mode && app.ui.active_tab == AppTab::Messages && lx > 520.0 {
                app.ui.chat_scroll = (app.ui.chat_scroll + delta * 0.28).max(0.0);
            } else {
                app.ui.list_scroll = (app.ui.list_scroll - delta * 0.30).max(0.0);
            }
            app.invalidate();
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            if vk == VK_ESCAPE {
                if app.ui.active_tab == AppTab::Photos && app.ui.selected_photo_idx.is_some() {
                    app.ui.selected_photo_idx = None;
                    app.invalidate();
                }
            } else if vk == VK_BACK {
                if let Some(buf) = app.active_input_mut() { buf.pop(); app.invalidate(); }
            } else if vk == VK_TAB {
                if app.ui.focus == FocusField::SmsTo { app.ui.focus = FocusField::SmsBody; app.invalidate(); }
            } else if vk == VK_RETURN {
                match app.ui.focus {
                    FocusField::SmsTo => { app.ui.focus = FocusField::SmsBody; app.invalidate(); }
                    FocusField::SmsBody => app.send_current_sms(),
                    FocusField::NotifReply => app.send_notif_reply(),
                    FocusField::CallNumber => app.dial_current_number(),
                    _ => {}
                }
            }
            0
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam as u32) {
                if !ch.is_control() {
                    if let Some(buf) = app.active_input_mut() {
                        if buf.len() < 400 { buf.push(ch); app.invalidate(); }
                    }
                }
            }
            0
        }
        WM_DROPFILES => {
            let hdrop = wparam as HDROP;
            let mut buf = [0u16; 1024];
            let len = DragQueryFileW(hdrop, 0, buf.as_mut_ptr(), buf.len() as u32) as usize;
            DragFinish(hdrop);
            if len > 0 {
                let path = String::from_utf16_lossy(&buf[..len]);
                app.ui.toast = "Sending dropped file...".into();
                app.invalidate();
                let (phone, hwnd_raw) = (Arc::clone(&app.phone), hwnd as isize);
                std::thread::spawn(move || {
                    let boxed = Box::new(action_push_file(&phone, &path));
                    PostMessageW(hwnd_raw as HWND, WM_TOAST, 0, Box::into_raw(boxed) as LPARAM);
                });
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if let Ok(phone) = app.phone.lock() { paint_window(hdc, &mut app.ui, &phone); }
            EndPaint(hwnd, &ps);
            0
        }
        WM_DESTROY => {
            if !app.ui.pane_mode {
                remove_tray_icon(hwnd);
                RemoveClipboardFormatListener(hwnd);
            }
            KillTimer(hwnd, TIMER_SNAP);
            KillTimer(hwnd, TIMER_POLL);
            KillTimer(hwnd, TIMER_CAM);
            KillTimer(hwnd, TIMER_TOAST);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn populate_demo_state(phone: &Arc<Mutex<PhoneState>>, ui: &mut UiState, tab: &str) {
    if let std::result::Result::Ok(mut p) = phone.lock() {
        p.transport = Transport::WifiApp;
        p.device_name = "Pixel 10 Pro".into();
        p.wifi_ip = "192.168.1.42".into();
        p.wifi_last_seen = Some(std::time::Instant::now());
        p.battery_pct = 86;
        p.charging = true;
        p.dnd_enabled = false;
        p.ringer_mode = "Sound".into();
        p.media = MediaState {
            playing: true,
            app: "Spotify".into(),
            title: "Midnight City".into(),
            artist: "M83".into(),
        };
        p.pair_cfg.pc_id = "demo7f4a9c2e1b08".into();
        p.pair_cfg.paired = true;
        p.pair_pin = "482913".into();
        p.pair_fp_remote = "9a3f8c21d4e07b65c1a2e8f04b9d3e17".into();
        p.pair_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(600));
        let now_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        p.notifications = vec![
            NotificationItem {
                key: "demo_1".into(),
                app: "Messages".into(),
                title: "22395 • Google".into(),
                body: "G-482913 is your Google verification code. Don't share it with anyone.".into(),
                can_reply: false,
                time_str: "Just now".into(),
            },
            NotificationItem {
                key: "demo_2".into(),
                app: "Messages".into(),
                title: "Alex Rivera".into(),
                body: "Just finished the trail loop — coffee at 11?".into(),
                can_reply: true,
                time_str: "4m ago".into(),
            },
            NotificationItem {
                key: "demo_3".into(),
                app: "Calendar".into(),
                title: "Design Review".into(),
                body: "Starts in 15 minutes • Conference Room B".into(),
                can_reply: false,
                time_str: "12m ago".into(),
            },
            NotificationItem {
                key: "demo_4".into(),
                app: "GitHub".into(),
                title: "PhoneLink-Rust v1.3.0".into(),
                body: "All security audit checks passed (0 Critical, 0 High).".into(),
                can_reply: false,
                time_str: "28m ago".into(),
            },
        ];
        p.pinned_notifs = vec!["demo_1".into()];
        p.messages = vec![
            MessageItem { address: "22395".into(), sender: "22395".into(), body: "G-482913 is your Google verification code. Don't share it with anyone.".into(), is_me: false, time_str: "10:24 AM".into(), date_sec: now_s },
            MessageItem { address: "+15550192834".into(), sender: "Alex Rivera".into(), body: "Awesome, see you at the roastery at 11!".into(), is_me: false, time_str: "10:18 AM".into(), date_sec: now_s - 360 },
            MessageItem { address: "+15550192834".into(), sender: "Alex Rivera".into(), body: "Sounds good! Bringing my laptop too.".into(), is_me: true, time_str: "10:15 AM".into(), date_sec: now_s - 540 },
            MessageItem { address: "+15550192834".into(), sender: "Alex Rivera".into(), body: "Just finished the trail loop — coffee at 11?".into(), is_me: false, time_str: "10:12 AM".into(), date_sec: now_s - 720 },
            MessageItem { address: "+15550147721".into(), sender: "Jordan Lee".into(), body: "Sent over the weekend cabin photos!".into(), is_me: false, time_str: "9:42 AM".into(), date_sec: now_s - 2400 },
            MessageItem { address: "89800".into(), sender: "89800".into(), body: "Flash Sale! 25% off outdoor gear today only. Reply STOP to opt out.".into(), is_me: false, time_str: "Yesterday".into(), date_sec: now_s - 86400 },
            MessageItem { address: "+15550188310".into(), sender: "Morgan Chase".into(), body: "Dinner still on for Friday night?".into(), is_me: false, time_str: "Yesterday".into(), date_sec: now_s - 90000 },
        ];
        p.calls = vec![
            CallItem { number: "+15550192834".into(), name: "Alex Rivera".into(), call_type: "Incoming".into(), duration_s: 245, time_str: "9:30 AM".into() },
            CallItem { number: "+15550147721".into(), name: "Jordan Lee".into(), call_type: "Outgoing".into(), duration_s: 112, time_str: "Yesterday".into() },
            CallItem { number: "+15550188310".into(), name: "Morgan Chase".into(), call_type: "Missed".into(), duration_s: 0, time_str: "Dec 17".into() },
        ];
        p.contacts = vec![
            ContactItem { name: "Alex Rivera".into(), number: "+15550192834".into() },
            ContactItem { name: "Jordan Lee".into(), number: "+15550147721".into() },
            ContactItem { name: "Morgan Chase".into(), number: "+15550188310".into() },
        ];
        p.photos.clear();
        p.status_line = "Connected over Wi-Fi (192.168.1.42)".into();
    }
    match tab {
        "notifications" => {
            ui.active_tab = AppTab::Notifications;
            ui.selected_notif_key = "demo_1".into();
        }
        "camera" => {
            ui.active_tab = AppTab::Camera;
        }
        "settings" => {
            ui.active_tab = AppTab::Settings;
            ui.list_scroll = 250.0;
        }
        _ => {
            ui.active_tab = AppTab::Messages;
            ui.selected_thread = "22395".into();
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let pane_mode = args.iter().any(|a| a == "--winrust-pane");
    let demo_mode = args.iter().any(|a| a == "--demo");
    let demo_tab = args
        .iter()
        .find_map(|a| a.strip_prefix("--demo-tab="))
        .unwrap_or("messages")
        .to_string();
    unsafe { let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
    if pane_mode {
        let mname = wide_null("Local\\phonelink-rust-winrust-pane");
        let mtx = unsafe { CreateMutexW(ptr::null(), 0, mname.as_ptr()) };
        if mtx.is_null() || unsafe { GetLastError() } == ERROR_ALREADY_EXISTS { return; }
    } else if !demo_mode {
        let mname = wide_null("Local\\phonelink-rust-app");
        let mtx = unsafe { CreateMutexW(ptr::null(), 0, mname.as_ptr()) };
        if mtx.is_null() || unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let cls = wide_null("PhoneLinkRustApp");
            let existing = unsafe { FindWindowW(cls.as_ptr(), ptr::null()) };
            if !existing.is_null() {
                unsafe { restore_window(existing); }
            }
            return;
        }
    }
    let _gdip = GdiPlusGuard::init();
    let phone = Arc::new(Mutex::new(PhoneState::new()));
    if !demo_mode {
        spawn_kde_connect_discovery(Arc::clone(&phone));
    }

    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(ptr::null());
        let cls = wide_null(if pane_mode { "PhoneLinkRustPane" } else { "PhoneLinkRustApp" });
        let app_icon = LoadIconW(hinst, 1 as *const u16);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: app_icon,
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: CreateSolidBrush(0x0018_1616),
            lpszMenuName: ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: app_icon,
        };
        RegisterClassExW(&wc);

        let (ex_style, style, w, h) = if pane_mode { (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP, 316, 640) } else { (0, WS_OVERLAPPEDWINDOW, 1080, 700) };
        let title = wide_null("PhoneLink Rust");
        let hwnd = CreateWindowExW(ex_style, cls.as_ptr(), title.as_ptr(), style, CW_USEDEFAULT, CW_USEDEFAULT, w, h, ptr::null_mut(), ptr::null_mut(), hinst, ptr::null());
        if hwnd.is_null() { return; }

        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, &dark as *const i32 as *const _, size_of::<i32>() as u32);
        let corner: u32 = DWMWCP_ROUND as u32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &corner as *const u32 as *const _, size_of::<u32>() as u32);
        if !pane_mode {
            let cap: u32 = 0x001E_1C1C;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR as u32, &cap as *const u32 as *const _, size_of::<u32>() as u32);
            let dpi = GetDpiForWindow(hwnd);
            let scale: f32 = if dpi >= 96 { dpi as f32 / 96.0 } else { 1.0 };
            SetWindowPos(hwnd, ptr::null_mut(), 0, 0, (1080.0 * scale).round() as i32, (700.0 * scale).round() as i32, SWP_NOZORDER | SWP_NOOWNERZORDER | 0x0002);
        }

        let mut app = Box::new(App::new(hwnd, pane_mode, Arc::clone(&phone)));
        app.update_dpi_and_size();
        if demo_mode {
            populate_demo_state(&phone, &mut app.ui, &demo_tab);
            app.quitting = true;
        } else {
            app.trigger_poll();
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(app) as isize);

        let hwnd_cb = hwnd as isize;
        if !demo_mode {
            spawn_wifi_companion_server(phone, Box::new(move || { PostMessageW(hwnd_cb as HWND, WM_REFRESH_UI, 0, 0); }));
            DragAcceptFiles(hwnd, 1);
            SetTimer(hwnd, TIMER_POLL, 4500, None);
        }
        if pane_mode {
            SetTimer(hwnd, TIMER_SNAP, 40, None);
        } else {
            if !demo_mode {
                add_tray_icon(hwnd, app_icon);
                AddClipboardFormatListener(hwnd);
                SetTimer(hwnd, TIMER_CAM, 66, None);
            }
            ShowWindow(hwnd, SW_SHOW);
        }

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
