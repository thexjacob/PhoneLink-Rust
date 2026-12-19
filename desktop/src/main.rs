#![windows_subsystem = "windows"]

mod phone;
mod ui;

use std::ffi::OsString;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::ptr;
use std::sync::{Arc, Mutex};

use phone::{
    action_dismiss_notif, action_place_call, action_push_file, action_ring_phone,
    action_screenshot, action_send_clipboard, action_send_sms, poll_adb_once,
    spawn_kde_connect_discovery, spawn_wifi_companion_server, PhoneState,
};
use ui::{paint_window, AppTab, ControlId, FocusField, GdiPlusGuard, UiState};

use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, EndPaint, InvalidateRect, ScreenToClient, PAINTSTRUCT,
};
use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_ESCAPE, VK_RETURN, VK_TAB};
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowExW, GetClientRect, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, IsWindowVisible, KillTimer, LoadCursorW,
    LoadIconW, PostMessageW, PostQuitMessage, RegisterClassExW, SetCursor, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    CW_USEDEFAULT, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_IBEAM, MSG, SM_CXSCREEN,
    SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE, WM_APP,
    WM_CHAR, WM_CREATE, WM_DESTROY, WM_DROPFILES, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WM_SIZE, WM_TIMER, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_POPUP,
};

#[link(name = "user32")]
extern "system" {
    fn SetProcessDpiAwarenessContext(value: isize) -> i32;
    fn GetDpiForWindow(hwnd: HWND) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(attrs: *const std::ffi::c_void, initial_owner: i32, name: *const u16) -> *mut std::ffi::c_void;
}

const WM_DPICHANGED: u32 = 0x02E0;
const WM_REFRESH_UI: u32 = WM_APP + 1;
const WM_TOAST: u32 = WM_APP + 2;
const TIMER_SNAP: usize = 1;
const TIMER_POLL: usize = 2;

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_CAPTION_COLOR: u32 = 35;
const DWMWCP_ROUND: u32 = 2;
const CF_UNICODETEXT: u32 = 13;

struct App {
    hwnd: HWND,
    ui: UiState,
    phone: Arc<Mutex<PhoneState>>,
    pane_visible: bool,
    last_start_rect: RECT,
}

impl App {
    fn new(hwnd: HWND, pane_mode: bool, phone: Arc<Mutex<PhoneState>>) -> Self {
        Self { hwnd, ui: UiState::new(pane_mode), phone, pane_visible: !pane_mode, last_start_rect: unsafe { zeroed() } }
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

    fn dial_current_number(&mut self) {
        let num = self.ui.call_number.clone();
        self.ui.toast = action_place_call(&self.phone, &num);
        self.invalidate();
    }

    fn snap_to_winrust_start(&mut self) {
        unsafe {
            let cls = wide_null("topbar_fly");
            let mut show = false;
            let mut src_rc: RECT = zeroed();
            let mut after: HWND = ptr::null_mut();
            // Loop over ALL topbar_fly windows (WinRust may have hidden flyouts before Start!)
            loop {
                let hw = FindWindowExW(ptr::null_mut(), after, cls.as_ptr(), ptr::null());
                if hw.is_null() {
                    break;
                }
                after = hw;
                if IsWindowVisible(hw) != 0 && GetWindowRect(hw, &mut src_rc) != 0 {
                    let dpi = GetDpiForWindow(hw);
                    let scale = if dpi >= 96 { dpi as f32 / 96.0 } else { 1.0 };
                    let w = src_rc.right - src_rc.left;
                    let h = src_rc.bottom - src_rc.top;
                    if w >= (400.0 * scale) as i32 && h >= (340.0 * scale) as i32 {
                        show = true;
                        self.ui.dpi_scale = scale;
                        break;
                    }
                }
            }
            if show {
                let scale = self.ui.dpi_scale.max(1.0);
                let pane_w = (310.0 * scale).round() as i32;
                let pane_h = src_rc.bottom - src_rc.top;
                let gap = (10.0 * scale).round() as i32;
                let screen_w = GetSystemMetrics(SM_CXSCREEN);
                let mut x = src_rc.right + gap;
                if x + pane_w > screen_w - gap { x = (src_rc.left - pane_w - gap).max(gap); }
                let changed = src_rc.left != self.last_start_rect.left || src_rc.top != self.last_start_rect.top || src_rc.right != self.last_start_rect.right || src_rc.bottom != self.last_start_rect.bottom;
                if !self.pane_visible || changed {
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
            ControlId::TabMessages => self.ui.active_tab = AppTab::Messages,
            ControlId::TabCalls => self.ui.active_tab = AppTab::Calls,
            ControlId::TabPhotos => self.ui.active_tab = AppTab::Photos,
            ControlId::TabNotifications => self.ui.active_tab = AppTab::Notifications,
            ControlId::TabTools => self.ui.active_tab = AppTab::Tools,
            ControlId::SearchInput => self.ui.focus = FocusField::SearchMessages,
            ControlId::SmsToInput => self.ui.focus = FocusField::SmsTo,
            ControlId::SmsBodyInput => self.ui.focus = FocusField::SmsBody,
            ControlId::SmsSendBtn => { self.send_current_sms(); return; }
            ControlId::SmsNewBtn => { self.ui.selected_thread.clear(); self.ui.sms_to.clear(); self.ui.chat_scroll = 0.0; self.ui.focus = FocusField::SmsTo; }
            ControlId::SmsRow(i) => {
                if let Ok(p) = self.phone.lock() {
                    if let Some((addr, _, _)) = self.ui.filtered_threads(&p).get(i) {
                        self.ui.selected_thread = addr.clone();
                        self.ui.sms_to = addr.clone();
                        self.ui.chat_scroll = 0.0;
                        self.ui.focus = FocusField::SmsBody;
                    }
                }
            }
            ControlId::HeaderCallBtn => {
                let num = self.ui.selected_thread.clone();
                if !num.is_empty() { self.ui.toast = action_place_call(&self.phone, &num); }
            }
            ControlId::CallNumberInput => self.ui.focus = FocusField::CallNumber,
            ControlId::CallDialBtn => { self.dial_current_number(); return; }
            ControlId::CallRow(i) => {
                if let Ok(p) = self.phone.lock() {
                    if let Some(c) = p.calls.get(i) { self.ui.call_number = c.number.clone(); self.ui.focus = FocusField::CallNumber; }
                }
            }
            ControlId::PhotoTile(i) => {
                if let Some(path) = self.phone.lock().ok().and_then(|p| p.photos.get(i).map(|x| x.path.clone())) {
                    let _ = std::process::Command::new("cmd").args(["/C", "start", "", &path]).creation_flags(0x0800_0000).spawn();
                }
            }
            ControlId::DismissNotif(i) => {
                let key = self.phone.lock().ok().and_then(|p| p.notifications.get(i).map(|n| n.key.clone())).unwrap_or_default();
                self.ui.toast = action_dismiss_notif(&self.phone, &key);
            }
            ControlId::Refresh => { self.ui.toast = "Refreshing...".into(); self.trigger_poll(); }
            ControlId::OpenFullApp => { if let Ok(exe) = std::env::current_exe() { let _ = std::process::Command::new(exe).spawn(); } }
            ControlId::SendFile => {
                if let Some(path) = show_open_file(self.hwnd) {
                    self.ui.toast = "Sending file...".into();
                    self.invalidate();
                    let (phone, hwnd_raw) = (Arc::clone(&self.phone), self.hwnd as isize);
                    std::thread::spawn(move || {
                        let boxed = Box::new(action_push_file(&phone, &path));
                        unsafe { PostMessageW(hwnd_raw as HWND, WM_TOAST, 0, Box::into_raw(boxed) as LPARAM); }
                    });
                    return;
                }
            }
            ControlId::SendClipboard => {
                let (text, phone, hwnd_raw) = (read_clipboard_text(), Arc::clone(&self.phone), self.hwnd as isize);
                std::thread::spawn(move || {
                    let boxed = Box::new(action_send_clipboard(&phone, &text));
                    unsafe { PostMessageW(hwnd_raw as HWND, WM_TOAST, 0, Box::into_raw(boxed) as LPARAM); }
                });
                return;
            }
            ControlId::Screenshot => {
                self.ui.toast = "Capturing phone screen...".into();
                self.invalidate();
                let (phone, hwnd_raw) = (Arc::clone(&self.phone), self.hwnd as isize);
                std::thread::spawn(move || {
                    let boxed = Box::new(action_screenshot(&phone));
                    unsafe { PostMessageW(hwnd_raw as HWND, WM_TOAST, 0, Box::into_raw(boxed) as LPARAM); }
                });
                return;
            }
            ControlId::RingPhone => {
                let (phone, hwnd_raw) = (Arc::clone(&self.phone), self.hwnd as isize);
                std::thread::spawn(move || {
                    let boxed = Box::new(action_ring_phone(&phone));
                    unsafe { PostMessageW(hwnd_raw as HWND, WM_TOAST, 0, Box::into_raw(boxed) as LPARAM); }
                });
                return;
            }
        }
        self.invalidate();
    }
}

fn wide_null(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

fn read_clipboard_text() -> String {
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 { return String::new(); }
        let h = GetClipboardData(CF_UNICODETEXT);
        let mut out = String::new();
        if !h.is_null() {
            let p = GlobalLock(h) as *const u16;
            if !p.is_null() {
                let mut len = 0usize;
                while *p.add(len) != 0 && len < 4096 { len += 1; }
                out = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
        out
    }
}

fn show_open_file(owner: HWND) -> Option<String> {
    let mut buf = vec![0u16; 4096];
    let filter: Vec<u16> = "All Files\0*.*\0\0".encode_utf16().collect();
    let title = wide_null("Send File to Phone");
    let mut ofn: OPENFILENAMEW = unsafe { zeroed() };
    ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST;
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 { return None; }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
    if end == 0 { None } else { Some(OsString::from_wide(&buf[..end]).to_string_lossy().into_owned()) }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_CREATE { return 0; }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
    if ptr.is_null() { return DefWindowProcW(hwnd, msg, wparam, lparam); }
    let app = &mut *ptr;
    match msg {
        WM_REFRESH_UI => {
            if app.ui.toast == "Refreshing..." { app.ui.toast.clear(); }
            if !app.ui.pane_mode && app.ui.selected_thread.is_empty() && app.ui.focus != FocusField::SmsTo {
                if let Ok(p) = app.phone.lock() {
                    if let Some((addr, _, _)) = p.sms_threads().first() {
                        app.ui.selected_thread = addr.clone();
                        app.ui.sms_to = addr.clone();
                    }
                }
            }
            app.invalidate();
            0
        }
        WM_TOAST => { app.ui.toast = *Box::from_raw(lparam as *mut String); app.invalidate(); 0 }
        WM_SIZE | WM_DPICHANGED => { app.update_dpi_and_size(); app.invalidate(); 0 }
        WM_TIMER => {
            if wparam == TIMER_SNAP && app.ui.pane_mode { app.snap_to_winrust_start(); }
            else if wparam == TIMER_POLL && (!app.ui.pane_mode || app.pane_visible) { app.trigger_poll(); }
            0
        }
        WM_MOUSEMOVE => {
            let s = app.ui.dpi_scale.max(1.0);
            let (mx, my) = ((lparam & 0xFFFF) as i16 as f32 / s, ((lparam >> 16) & 0xFFFF) as i16 as f32 / s);
            let new_hov = app.phone.lock().ok().and_then(|p| app.ui.hit_test(&p, mx, my).map(|r| r.id));
            if new_hov != app.ui.hover_id { app.ui.hover_id = new_hov; app.invalidate(); }
            0
        }
        WM_SETCURSOR => {
            if matches!(app.ui.hover_id, Some(ControlId::SearchInput | ControlId::SmsToInput | ControlId::SmsBodyInput | ControlId::CallNumberInput)) {
                SetCursor(LoadCursorW(ptr::null_mut(), IDC_IBEAM)); 1
            } else if app.ui.hover_id.is_some() {
                SetCursor(LoadCursorW(ptr::null_mut(), IDC_HAND)); 1
            } else {
                SetCursor(LoadCursorW(ptr::null_mut(), IDC_ARROW));
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) as u16) as i16 as f32;
            let mut pt = POINT { x: (lparam & 0xFFFF) as i16 as i32, y: ((lparam >> 16) & 0xFFFF) as i16 as i32 };
            ScreenToClient(hwnd, &mut pt);
            let lx = pt.x as f32 / app.ui.dpi_scale.max(1.0);
            if !app.ui.pane_mode && app.ui.active_tab == AppTab::Messages {
                if lx < ui::RAIL_W + ui::LIST_W { app.ui.threads_scroll = (app.ui.threads_scroll - delta * 0.45).max(0.0); }
                else { app.ui.chat_scroll = (app.ui.chat_scroll + delta * 0.5).max(0.0); }
                app.invalidate();
            }
            0
        }
        WM_LBUTTONDOWN => {
            let s = app.ui.dpi_scale.max(1.0);
            let (mx, my) = ((lparam & 0xFFFF) as i16 as f32 / s, ((lparam >> 16) & 0xFFFF) as i16 as f32 / s);
            let hit = app.phone.lock().ok().and_then(|p| app.ui.hit_test(&p, mx, my));
            if let Some(hit) = hit { app.handle_click(hit.id); }
            else if app.ui.focus != FocusField::None { app.ui.focus = FocusField::None; app.invalidate(); }
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            match app.ui.focus {
                FocusField::SearchMessages => {
                    if vk == VK_BACK { app.ui.search_query.pop(); app.ui.threads_scroll = 0.0; app.invalidate(); }
                    else if vk == VK_ESCAPE { app.ui.search_query.clear(); app.ui.focus = FocusField::None; app.ui.threads_scroll = 0.0; app.invalidate(); }
                }
                FocusField::SmsTo => {
                    if vk == VK_BACK { app.ui.sms_to.pop(); app.invalidate(); }
                    else if vk == VK_TAB || vk == VK_RETURN { app.ui.focus = FocusField::SmsBody; app.invalidate(); }
                    else if vk == VK_ESCAPE { app.ui.focus = FocusField::None; app.invalidate(); }
                }
                FocusField::SmsBody => {
                    if vk == VK_BACK { app.ui.sms_body.pop(); app.invalidate(); }
                    else if vk == VK_RETURN { app.send_current_sms(); }
                    else if vk == VK_ESCAPE { app.ui.focus = FocusField::None; app.invalidate(); }
                }
                FocusField::CallNumber => {
                    if vk == VK_BACK { app.ui.call_number.pop(); app.invalidate(); }
                    else if vk == VK_RETURN { app.dial_current_number(); }
                    else if vk == VK_ESCAPE { app.ui.focus = FocusField::None; app.invalidate(); }
                }
                FocusField::None => {}
            }
            0
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam as u32) {
                if !ch.is_control() {
                    match app.ui.focus {
                        FocusField::SearchMessages if app.ui.search_query.len() < 64 => { app.ui.search_query.push(ch); app.ui.threads_scroll = 0.0; app.invalidate(); }
                        FocusField::SmsTo if app.ui.sms_to.len() < 32 => { app.ui.sms_to.push(ch); app.invalidate(); }
                        FocusField::SmsBody if app.ui.sms_body.len() < 300 => { app.ui.sms_body.push(ch); app.invalidate(); }
                        FocusField::CallNumber if app.ui.call_number.len() < 32 => { app.ui.call_number.push(ch); app.invalidate(); }
                        _ => {}
                    }
                }
            }
            0
        }
        WM_DROPFILES => {
            let hdrop = wparam as HDROP;
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, ptr::null_mut(), 0);
            let mut dropped = Vec::new();
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, ptr::null_mut(), 0);
                if len > 0 {
                    let mut buf = vec![0u16; len as usize + 1];
                    DragQueryFileW(hdrop, i, buf.as_mut_ptr(), len + 1);
                    dropped.push(OsString::from_wide(&buf[..len as usize]).to_string_lossy().into_owned());
                }
            }
            DragFinish(hdrop);
            if let Some(first) = dropped.into_iter().next() {
                app.ui.toast = "Sending dropped file...".into();
                app.invalidate();
                let (phone, hwnd_raw) = (Arc::clone(&app.phone), hwnd as isize);
                std::thread::spawn(move || {
                    let boxed = Box::new(action_push_file(&phone, &first));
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
            KillTimer(hwnd, TIMER_SNAP);
            KillTimer(hwnd, TIMER_POLL);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    let pane_mode = std::env::args().any(|a| a == "--winrust-pane");
    unsafe { let _ = SetProcessDpiAwarenessContext(-4); }
    if pane_mode {
        let mname = wide_null("Local\\phonelink-rust-winrust-pane");
        let mtx = unsafe { CreateMutexW(ptr::null(), 0, mname.as_ptr()) };
        if mtx.is_null() || unsafe { GetLastError() } == ERROR_ALREADY_EXISTS { return; }
    }
    let _gdip = GdiPlusGuard::init();
    let phone = Arc::new(Mutex::new(PhoneState::new()));
    spawn_kde_connect_discovery(Arc::clone(&phone));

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
            hbrBackground: CreateSolidBrush(0x001A_1616),
            lpszMenuName: ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: app_icon,
        };
        RegisterClassExW(&wc);

        let (ex_style, style, w, h) = if pane_mode { (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP, 310, 640) } else { (0, WS_OVERLAPPEDWINDOW, 1040, 680) };
        let title = wide_null("PhoneLink Rust");
        let hwnd = CreateWindowExW(ex_style, cls.as_ptr(), title.as_ptr(), style, CW_USEDEFAULT, CW_USEDEFAULT, w, h, ptr::null_mut(), ptr::null_mut(), hinst, ptr::null());
        if hwnd.is_null() { return; }

        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const i32 as *const _, size_of::<i32>() as u32);
        let corner: u32 = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const u32 as *const _, size_of::<u32>() as u32);
        if !pane_mode {
            let cap: u32 = 0x0023_1F1F;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &cap as *const u32 as *const _, size_of::<u32>() as u32);
            let dpi = GetDpiForWindow(hwnd);
            let scale = if dpi >= 96 { dpi as f32 / 96.0 } else { 1.0 };
            SetWindowPos(hwnd, ptr::null_mut(), 0, 0, (1040.0 * scale).round() as i32, (680.0 * scale).round() as i32, SWP_NOZORDER | SWP_NOOWNERZORDER | 0x0002);
        }

        let mut app = Box::new(App::new(hwnd, pane_mode, Arc::clone(&phone)));
        app.update_dpi_and_size();
        app.trigger_poll();
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(app) as isize);

        let hwnd_cb = hwnd as isize;
        spawn_wifi_companion_server(phone, Box::new(move || { PostMessageW(hwnd_cb as HWND, WM_REFRESH_UI, 0, 0); }));

        DragAcceptFiles(hwnd, 1);
        SetTimer(hwnd, TIMER_POLL, 4500, None);
        if pane_mode { SetTimer(hwnd, TIMER_SNAP, 40, None); } else { ShowWindow(hwnd, SW_SHOW); }

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
