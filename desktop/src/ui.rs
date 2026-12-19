use std::collections::HashMap;
use std::ptr;

use crate::phone::{PhoneState, Transport};

use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, SelectObject, HDC,
    SRCCOPY,
};
use windows_sys::Win32::Graphics::GdiPlus::{
    CombineModeReplace, GdipAddPathArc, GdipClosePathFigure, GdipCreateFont,
    GdipCreateFontFamilyFromName, GdipCreateFromHDC, GdipCreatePath, GdipCreatePen1,
    GdipCreateSolidFill, GdipCreateStringFormat, GdipDeleteBrush, GdipDeleteFont,
    GdipDeleteFontFamily, GdipDeleteGraphics, GdipDeletePath, GdipDeletePen,
    GdipDeleteStringFormat, GdipDisposeImage, GdipDrawImageRectRect, GdipDrawLine, GdipDrawPath,
    GdipDrawString, GdipFillEllipse, GdipFillPath, GdipFillPolygon, GdipFillRectangle,
    GdipGetImageHeight, GdipGetImageWidth, GdipLoadImageFromFile, GdipMeasureString, GdipResetClip,
    GdipScaleWorldTransform, GdipSetClipPath, GdipSetClipRect, GdipSetInterpolationMode,
    GdipSetSmoothingMode, GdipSetStringFormatAlign, GdipSetStringFormatLineAlign,
    GdipSetStringFormatTrimming, GdipSetTextRenderingHint, GdiplusShutdown, GdiplusStartup,
    GdiplusStartupInput, GpBrush, GpGraphics, GpImage, GpPath, InterpolationModeHighQualityBicubic,
    MatrixOrderPrepend, PointF, RectF, SmoothingModeAntiAlias, StringAlignmentCenter,
    StringAlignmentNear, StringTrimmingEllipsisCharacter, TextRenderingHintAntiAliasGridFit,
    UnitPixel,
};

pub const TOP_H: f32 = 48.0;
pub const RAIL_W: f32 = 52.0;
pub const LIST_W: f32 = 312.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AppTab {
    Messages,
    Calls,
    Photos,
    Notifications,
    Tools,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FocusField {
    None,
    SearchMessages,
    SmsTo,
    SmsBody,
    CallNumber,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ControlId {
    TabMessages,
    TabCalls,
    TabPhotos,
    TabNotifications,
    TabTools,
    SendFile,
    SendClipboard,
    Screenshot,
    RingPhone,
    Refresh,
    OpenFullApp,
    SearchInput,
    SmsToInput,
    SmsBodyInput,
    SmsSendBtn,
    SmsNewBtn,
    SmsRow(usize),
    HeaderCallBtn,
    CallNumberInput,
    CallDialBtn,
    CallRow(usize),
    PhotoTile(usize),
    DismissNotif(usize),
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

pub struct UiState {
    pub pane_mode: bool,
    pub width: i32,
    pub height: i32,
    pub phys_width: i32,
    pub phys_height: i32,
    pub dpi_scale: f32,
    pub active_tab: AppTab,
    pub focus: FocusField,
    pub search_query: String,
    pub sms_to: String,
    pub sms_body: String,
    pub selected_thread: String,
    pub call_number: String,
    pub threads_scroll: f32,
    pub chat_scroll: f32,
    pub hover_id: Option<ControlId>,
    pub toast: String,
    pub photo_cache: HashMap<String, *mut GpImage>,
}

impl Drop for UiState {
    fn drop(&mut self) {
        for (_, img) in self.photo_cache.drain() {
            if !img.is_null() {
                unsafe { GdipDisposeImage(img); }
            }
        }
    }
}

impl UiState {
    pub fn new(pane_mode: bool) -> Self {
        Self {
            pane_mode,
            width: if pane_mode { 310 } else { 1040 },
            height: if pane_mode { 640 } else { 680 },
            phys_width: if pane_mode { 310 } else { 1040 },
            phys_height: if pane_mode { 640 } else { 680 },
            dpi_scale: 1.0,
            active_tab: AppTab::Messages,
            focus: FocusField::None,
            search_query: String::new(),
            sms_to: String::new(),
            sms_body: String::new(),
            selected_thread: String::new(),
            call_number: String::new(),
            threads_scroll: 0.0,
            chat_scroll: 0.0,
            hover_id: None,
            toast: String::new(),
            photo_cache: HashMap::new(),
        }
    }

    pub fn filtered_threads(&self, phone: &PhoneState) -> Vec<(String, String, String)> {
        let all = phone.sms_threads();
        let q = self.search_query.trim().to_lowercase();
        if q.is_empty() { return all; }
        all.into_iter()
            .filter(|(a, s, b)| a.to_lowercase().contains(&q) || s.to_lowercase().contains(&q) || b.to_lowercase().contains(&q))
            .collect()
    }

    pub fn get_or_load_photo(&mut self, path: &str) -> *mut GpImage {
        if let Some(&img) = self.photo_cache.get(path) { return img; }
        let w = wide_str(path);
        let mut img: *mut GpImage = ptr::null_mut();
        unsafe { let _ = GdipLoadImageFromFile(w.as_ptr(), &mut img); }
        self.photo_cache.insert(path.to_string(), img);
        img
    }

    pub fn layout_hits(&self, phone: &PhoneState) -> Vec<HitRect> {
        let mut hits = Vec::with_capacity(64);
        let w = self.width as f32;
        let h = self.height as f32;

        if self.pane_mode {
            let pad = 16.0;
            let gap = 8.0;
            let bw = (w - pad * 2.0 - gap) * 0.5;
            let bh = 38.0;
            let y0 = 112.0;
            hits.push(HitRect { id: ControlId::SendFile, x: pad, y: y0, w: bw, h: bh });
            hits.push(HitRect { id: ControlId::SendClipboard, x: pad + bw + gap, y: y0, w: bw, h: bh });
            hits.push(HitRect { id: ControlId::Screenshot, x: pad, y: y0 + bh + gap, w: bw, h: bh });
            hits.push(HitRect { id: ControlId::RingPhone, x: pad + bw + gap, y: y0 + bh + gap, w: bw, h: bh });

            let notif_top = 206.0;
            let list_bot = h - 76.0;
            let mut ny = notif_top + 30.0;
            for (i, n) in phone.notifications.iter().enumerate() {
                if ny + 56.0 > list_bot { break; }
                if !n.key.is_empty() {
                    hits.push(HitRect { id: ControlId::DismissNotif(i), x: w - 42.0, y: ny + 4.0, w: 22.0, h: 22.0 });
                }
                ny += 58.0;
            }

            let fy = h - 48.0;
            hits.push(HitRect { id: ControlId::OpenFullApp, x: pad, y: fy, w: w - pad * 2.0 - 82.0, h: 34.0 });
            hits.push(HitRect { id: ControlId::Refresh, x: w - pad - 74.0, y: fy, w: 74.0, h: 34.0 });
            return hits;
        }

        hits.push(HitRect { id: ControlId::TabMessages, x: RAIL_W + 12.0, y: 6.0, w: 108.0, h: 38.0 });
        hits.push(HitRect { id: ControlId::TabCalls, x: RAIL_W + 128.0, y: 6.0, w: 76.0, h: 38.0 });
        hits.push(HitRect { id: ControlId::TabPhotos, x: RAIL_W + 212.0, y: 6.0, w: 86.0, h: 38.0 });
        hits.push(HitRect { id: ControlId::TabTools, x: RAIL_W + 306.0, y: 6.0, w: 76.0, h: 38.0 });
        hits.push(HitRect { id: ControlId::Refresh, x: w - 44.0, y: 8.0, w: 34.0, h: 32.0 });
        hits.push(HitRect { id: ControlId::TabNotifications, x: 4.0, y: TOP_H + 8.0, w: RAIL_W - 8.0, h: h - TOP_H - 16.0 });

        let body_x = RAIL_W;
        let body_w = (w - body_x).max(300.0);

        match self.active_tab {
            AppTab::Messages => {
                hits.push(HitRect { id: ControlId::SearchInput, x: body_x + 14.0, y: TOP_H + 14.0, w: LIST_W - 64.0, h: 34.0 });
                hits.push(HitRect { id: ControlId::SmsNewBtn, x: body_x + LIST_W - 42.0, y: TOP_H + 14.0, w: 32.0, h: 34.0 });

                let threads = self.filtered_threads(phone);
                let list_top = TOP_H + 84.0;
                let mut ty = list_top - self.threads_scroll;
                for (i, _) in threads.iter().enumerate() {
                    if ty + 68.0 >= list_top && ty <= h {
                        hits.push(HitRect { id: ControlId::SmsRow(i), x: body_x + 8.0, y: ty, w: LIST_W - 16.0, h: 64.0 });
                    }
                    ty += 68.0;
                }

                let cx = body_x + LIST_W;
                let cw = (w - cx).max(240.0);
                if self.selected_thread.is_empty() {
                    hits.push(HitRect { id: ControlId::SmsToInput, x: cx + 20.0, y: TOP_H + 14.0, w: cw - 40.0, h: 36.0 });
                } else {
                    hits.push(HitRect { id: ControlId::HeaderCallBtn, x: w - 62.0, y: TOP_H + 14.0, w: 42.0, h: 34.0 });
                }
                let comp_y = h - 58.0;
                hits.push(HitRect { id: ControlId::SmsBodyInput, x: cx + 20.0, y: comp_y, w: cw - 92.0, h: 40.0 });
                hits.push(HitRect { id: ControlId::SmsSendBtn, x: w - 64.0, y: comp_y, w: 44.0, h: 40.0 });
            }
            AppTab::Calls => {
                let mx = body_x + 24.0;
                let mw = (body_w - 48.0).max(240.0);
                hits.push(HitRect { id: ControlId::CallNumberInput, x: mx, y: TOP_H + 20.0, w: mw - 104.0, h: 38.0 });
                hits.push(HitRect { id: ControlId::CallDialBtn, x: mx + mw - 94.0, y: TOP_H + 20.0, w: 94.0, h: 38.0 });
                let mut cy = TOP_H + 76.0;
                for (i, _) in phone.calls.iter().enumerate() {
                    if cy + 52.0 > h - 24.0 { break; }
                    hits.push(HitRect { id: ControlId::CallRow(i), x: mx, y: cy, w: mw, h: 48.0 });
                    cy += 54.0;
                }
            }
            AppTab::Photos => {
                let mx = body_x + 24.0;
                let mw = (body_w - 48.0).max(240.0);
                let cols = 4usize;
                let gap = 12.0;
                let tw = (mw - gap * (cols as f32 - 1.0)) / cols as f32;
                let th = tw * 0.78;
                for (i, _) in phone.photos.iter().enumerate() {
                    let c = i % cols;
                    let r = i / cols;
                    let x = mx + c as f32 * (tw + gap);
                    let y = TOP_H + 24.0 + r as f32 * (th + gap);
                    if y + th > h - 24.0 { break; }
                    hits.push(HitRect { id: ControlId::PhotoTile(i), x, y, w: tw, h: th });
                }
            }
            AppTab::Notifications => {
                let mx = body_x + 24.0;
                let mw = (body_w - 48.0).max(240.0);
                let mut ny = TOP_H + 24.0;
                for (i, n) in phone.notifications.iter().enumerate() {
                    if ny + 62.0 > h - 24.0 { break; }
                    if !n.key.is_empty() {
                        hits.push(HitRect { id: ControlId::DismissNotif(i), x: mx + mw - 34.0, y: ny + 6.0, w: 26.0, h: 26.0 });
                    }
                    ny += 66.0;
                }
            }
            AppTab::Tools => {
                let mx = body_x + 24.0;
                let mw = (body_w - 48.0).max(240.0);
                let gap = 12.0;
                let bw = (mw - gap * 3.0) / 4.0;
                let by = TOP_H + 28.0;
                hits.push(HitRect { id: ControlId::SendFile, x: mx, y: by, w: bw, h: 48.0 });
                hits.push(HitRect { id: ControlId::SendClipboard, x: mx + bw + gap, y: by, w: bw, h: 48.0 });
                hits.push(HitRect { id: ControlId::Screenshot, x: mx + (bw + gap) * 2.0, y: by, w: bw, h: 48.0 });
                hits.push(HitRect { id: ControlId::RingPhone, x: mx + (bw + gap) * 3.0, y: by, w: bw, h: 48.0 });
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

fn avatar_color(seed: &str) -> u32 {
    let palette = [
        argb(255, 14, 134, 212), argb(255, 234, 88, 12), argb(255, 100, 116, 139),
        argb(255, 217, 119, 6), argb(255, 219, 39, 119), argb(255, 16, 185, 129), argb(255, 139, 92, 246),
    ];
    let mut h: usize = 5381;
    for b in seed.bytes() { h = h.wrapping_mul(33).wrapping_add(b as usize); }
    palette[h % palette.len()]
}

unsafe fn make_round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut GpPath {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.5);
    let d = r * 2.0;
    let mut path = ptr::null_mut();
    GdipCreatePath(0, &mut path);
    if !path.is_null() {
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
    }
    path
}

unsafe fn fill_rect(g: *mut GpGraphics, color: u32, x: f32, y: f32, w: f32, h: f32) {
    let mut b = ptr::null_mut();
    GdipCreateSolidFill(color, &mut b);
    if !b.is_null() { GdipFillRectangle(g, b as *mut GpBrush, x, y, w, h); GdipDeleteBrush(b as *mut GpBrush); }
}

unsafe fn fill_round_rect(g: *mut GpGraphics, color: u32, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let path = make_round_rect(x, y, w, h, r);
    if path.is_null() { return; }
    let mut b = ptr::null_mut();
    GdipCreateSolidFill(color, &mut b);
    if !b.is_null() { GdipFillPath(g, b as *mut GpBrush, path); GdipDeleteBrush(b as *mut GpBrush); }
    GdipDeletePath(path);
}

unsafe fn stroke_round_rect(g: *mut GpGraphics, color: u32, width: f32, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let path = make_round_rect(x, y, w, h, r);
    if path.is_null() { return; }
    let mut pen = ptr::null_mut();
    GdipCreatePen1(color, width, UnitPixel, &mut pen);
    if !pen.is_null() { GdipDrawPath(g, pen, path); GdipDeletePen(pen); }
    GdipDeletePath(path);
}

unsafe fn fill_circle(g: *mut GpGraphics, color: u32, cx: f32, cy: f32, radius: f32) {
    let mut b = ptr::null_mut();
    GdipCreateSolidFill(color, &mut b);
    if !b.is_null() { GdipFillEllipse(g, b as *mut GpBrush, cx - radius, cy - radius, radius * 2.0, radius * 2.0); GdipDeleteBrush(b as *mut GpBrush); }
}

unsafe fn draw_avatar(g: *mut GpGraphics, cx: f32, cy: f32, radius: f32, label: &str) {
    fill_circle(g, avatar_color(label), cx, cy, radius);
    let initials: String = label.split_whitespace().filter_map(|w| w.chars().find(|c| c.is_alphabetic())).take(2).map(|c| c.to_ascii_uppercase()).collect();
    if !initials.is_empty() {
        draw_text(g, &initials, radius * 0.78, true, argb(255, 255, 255, 255), cx - radius, cy - radius, radius * 2.0, radius * 2.0, true);
    } else {
        let white = argb(255, 245, 245, 250);
        fill_circle(g, white, cx, cy - radius * 0.24, radius * 0.26);
        let mut pen = ptr::null_mut();
        GdipCreatePen1(white, 1.5, UnitPixel, &mut pen);
        if !pen.is_null() {
            let mut path = ptr::null_mut();
            GdipCreatePath(0, &mut path);
            if !path.is_null() {
                GdipAddPathArc(path, cx - radius * 0.48, cy + radius * 0.04, radius * 0.96, radius * 0.86, 195.0, 150.0);
                GdipDrawPath(g, pen, path);
                GdipDeletePath(path);
            }
            GdipDeletePen(pen);
        }
    }
}

unsafe fn draw_send_icon(g: *mut GpGraphics, cx: f32, cy: f32, color: u32) {
    let pts = [PointF { X: cx - 7.0, Y: cy - 6.0 }, PointF { X: cx + 8.0, Y: cy }, PointF { X: cx - 7.0, Y: cy + 6.0 }, PointF { X: cx - 4.0, Y: cy }];
    let mut b = ptr::null_mut();
    GdipCreateSolidFill(color, &mut b);
    if !b.is_null() { GdipFillPolygon(g, b as *mut GpBrush, pts.as_ptr(), 4, 0); GdipDeleteBrush(b as *mut GpBrush); }
}

unsafe fn draw_image_cover(g: *mut GpGraphics, img: *mut GpImage, dx: f32, dy: f32, dw: f32, dh: f32, rad: f32) {
    if img.is_null() { return; }
    let (mut iw, mut ih) = (0u32, 0u32);
    GdipGetImageWidth(img, &mut iw);
    GdipGetImageHeight(img, &mut ih);
    if iw == 0 || ih == 0 { return; }
    let (sw, sh) = (iw as f32, ih as f32);
    let (ta, sa) = (dw / dh.max(1.0), sw / sh.max(1.0));
    let (sx, sy, cw, ch) = if sa > ta { let cw = sh * ta; ((sw - cw) * 0.5, 0.0, cw, sh) } else { let ch = sw / ta; (0.0, (sh - ch) * 0.5, sw, ch) };
    let clip = make_round_rect(dx, dy, dw, dh, rad);
    if !clip.is_null() {
        GdipSetClipPath(g, clip, CombineModeReplace);
        GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
        GdipDrawImageRectRect(g, img, dx, dy, dw, dh, sx, sy, cw, ch, UnitPixel, ptr::null(), 0, ptr::null_mut());
        GdipResetClip(g);
        GdipDeletePath(clip);
    }
}

unsafe fn draw_phone_icon(g: *mut GpGraphics, cx: f32, cy: f32, color: u32) {
    stroke_round_rect(g, color, 1.6, cx - 7.5, cy - 12.0, 15.0, 24.0, 3.0);
    let mut pen = ptr::null_mut();
    GdipCreatePen1(color, 1.4, UnitPixel, &mut pen);
    if !pen.is_null() { GdipDrawLine(g, pen, cx - 2.5, cy + 8.0, cx + 2.5, cy + 8.0); GdipDeletePen(pen); }
}

unsafe fn draw_battery(g: *mut GpGraphics, x: f32, y: f32, pct: i32, charging: bool) {
    let color = if charging { argb(255, 74, 222, 128) } else if (0..=20).contains(&pct) { argb(255, 248, 113, 113) } else { argb(255, 226, 232, 240) };
    stroke_round_rect(g, color, 1.3, x, y, 22.0, 11.0, 2.5);
    fill_rect(g, color, x + 23.0, y + 3.0, 2.0, 5.0);
    if pct >= 0 { fill_round_rect(g, color, x + 2.0, y + 2.0, ((pct.clamp(0, 100) as f32 / 100.0) * 18.0).max(1.5), 7.0, 1.2); }
}

unsafe fn draw_text(g: *mut GpGraphics, text: &str, size: f32, bold: bool, color: u32, x: f32, y: f32, w: f32, h: f32, center: bool) {
    let fam_name = wide_str("Segoe UI");
    let mut family = ptr::null_mut();
    GdipCreateFontFamilyFromName(fam_name.as_ptr(), ptr::null_mut(), &mut family);
    if family.is_null() { return; }
    let mut font = ptr::null_mut();
    GdipCreateFont(family, size, if bold { 1 } else { 0 }, UnitPixel, &mut font);
    let mut fmt = ptr::null_mut();
    GdipCreateStringFormat(0, 0, &mut fmt);
    if !fmt.is_null() {
        GdipSetStringFormatAlign(fmt, if center { StringAlignmentCenter } else { StringAlignmentNear });
        GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
        GdipSetStringFormatTrimming(fmt, StringTrimmingEllipsisCharacter);
    }
    let mut brush = ptr::null_mut();
    GdipCreateSolidFill(color, &mut brush);
    let rect = RectF { X: x, Y: y, Width: w, Height: h };
    let wtext = wide_str(text);
    if !font.is_null() && !brush.is_null() { GdipDrawString(g, wtext.as_ptr(), (wtext.len() - 1) as i32, font, &rect, fmt, brush as *mut GpBrush); }
    if !brush.is_null() { GdipDeleteBrush(brush as *mut GpBrush); }
    if !fmt.is_null() { GdipDeleteStringFormat(fmt); }
    if !font.is_null() { GdipDeleteFont(font); }
    GdipDeleteFontFamily(family);
}

unsafe fn measure_wrapped(g: *mut GpGraphics, text: &str, size: f32, max_w: f32) -> (f32, f32) {
    let fam_name = wide_str("Segoe UI");
    let mut family = ptr::null_mut();
    GdipCreateFontFamilyFromName(fam_name.as_ptr(), ptr::null_mut(), &mut family);
    if family.is_null() { return (max_w, 22.0); }
    let mut font = ptr::null_mut();
    GdipCreateFont(family, size, 0, UnitPixel, &mut font);
    let mut fmt = ptr::null_mut();
    GdipCreateStringFormat(0, 0, &mut fmt);
    let layout = RectF { X: 0.0, Y: 0.0, Width: max_w, Height: 2000.0 };
    let mut bounds = RectF { X: 0.0, Y: 0.0, Width: 0.0, Height: 0.0 };
    let wtext = wide_str(text);
    if !font.is_null() {
        let (mut chars, mut lines) = (0i32, 0i32);
        GdipMeasureString(g, wtext.as_ptr(), (wtext.len() - 1) as i32, font, &layout, fmt, &mut bounds, &mut chars, &mut lines);
    }
    if !fmt.is_null() { GdipDeleteStringFormat(fmt); }
    if !font.is_null() { GdipDeleteFont(font); }
    GdipDeleteFontFamily(family);
    (bounds.Width.ceil().max(24.0), bounds.Height.ceil().max(18.0))
}

unsafe fn draw_wrapped_text(g: *mut GpGraphics, text: &str, size: f32, color: u32, x: f32, y: f32, w: f32, h: f32) {
    let fam_name = wide_str("Segoe UI");
    let mut family = ptr::null_mut();
    GdipCreateFontFamilyFromName(fam_name.as_ptr(), ptr::null_mut(), &mut family);
    if family.is_null() { return; }
    let mut font = ptr::null_mut();
    GdipCreateFont(family, size, 0, UnitPixel, &mut font);
    let mut fmt = ptr::null_mut();
    GdipCreateStringFormat(0, 0, &mut fmt);
    if !fmt.is_null() {
        GdipSetStringFormatAlign(fmt, StringAlignmentNear);
        GdipSetStringFormatLineAlign(fmt, StringAlignmentNear);
        GdipSetStringFormatTrimming(fmt, StringTrimmingEllipsisCharacter);
    }
    let mut brush = ptr::null_mut();
    GdipCreateSolidFill(color, &mut brush);
    let rect = RectF { X: x, Y: y, Width: w, Height: h };
    let wtext = wide_str(text);
    if !font.is_null() && !brush.is_null() { GdipDrawString(g, wtext.as_ptr(), (wtext.len() - 1) as i32, font, &rect, fmt, brush as *mut GpBrush); }
    if !brush.is_null() { GdipDeleteBrush(brush as *mut GpBrush); }
    if !fmt.is_null() { GdipDeleteStringFormat(fmt); }
    if !font.is_null() { GdipDeleteFont(font); }
    GdipDeleteFontFamily(family);
}

unsafe fn draw_input_box(g: *mut GpGraphics, r: HitRect, value: &str, placeholder: &str, focused: bool, hovered: bool) {
    let bg = if focused || hovered { argb(255, 48, 48, 54) } else { argb(255, 40, 40, 45) };
    let border = if focused { argb(255, 245, 180, 36) } else { argb(255, 62, 62, 70) };
    fill_round_rect(g, bg, r.x, r.y, r.w, r.h, 6.0);
    stroke_round_rect(g, border, if focused { 1.4 } else { 1.0 }, r.x, r.y, r.w, r.h, 6.0);
    let display = if value.is_empty() { if focused { "|".to_string() } else { placeholder.to_string() } } else if focused { format!("{value}|") } else { value.to_string() };
    let col = if value.is_empty() && !focused { argb(255, 148, 150, 160) } else { argb(255, 244, 244, 248) };
    draw_text(g, &display, 13.0, false, col, r.x + 12.0, r.y, r.w - 24.0, r.h, false);
}

pub fn paint_window(hdc: HDC, ui: &mut UiState, phone: &PhoneState) {
    let (w, h, pw, ph) = (ui.width.max(1) as f32, ui.height.max(1) as f32, ui.phys_width.max(1), ui.phys_height.max(1));
    unsafe {
        let mem_dc = CreateCompatibleDC(hdc);
        let mem_bmp = CreateCompatibleBitmap(hdc, pw, ph);
        let old_bmp = SelectObject(mem_dc, mem_bmp);
        let mut g = ptr::null_mut();
        GdipCreateFromHDC(mem_dc, &mut g);
        if !g.is_null() {
            GdipScaleWorldTransform(g, ui.dpi_scale, ui.dpi_scale, MatrixOrderPrepend);
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);

            let (bg_main, bg_list, bg_top, bg_rail) = (argb(255, 39, 39, 43), argb(255, 32, 32, 36), argb(255, 31, 31, 35), argb(255, 24, 24, 28));
            let (card_bg, card_hov, border) = (argb(255, 45, 45, 51), argb(255, 54, 54, 62), argb(255, 52, 52, 60));
            let (gold, blue, blue_hi, green, red) = (argb(255, 245, 180, 36), argb(255, 37, 99, 235), argb(255, 96, 165, 250), argb(255, 74, 222, 128), argb(255, 248, 113, 113));
            let (white, muted, dim) = (argb(255, 244, 244, 248), argb(255, 166, 168, 178), argb(255, 120, 122, 134));

            let hits = ui.layout_hits(phone);
            let connected = phone.transport != Transport::None;
            let dot_color = match phone.transport { Transport::WifiApp | Transport::Adb => green, Transport::KdeConnect => blue_hi, Transport::None => dim };

            if ui.pane_mode {
                fill_rect(g, argb(255, 22, 22, 26), 0.0, 0.0, w, h);
                stroke_round_rect(g, border, 1.0, 0.5, 0.5, w - 1.0, h - 1.0, 12.0);
                fill_round_rect(g, argb(255, 31, 31, 37), 16.0, 16.0, w - 32.0, 84.0, 12.0);
                stroke_round_rect(g, border, 1.0, 16.0, 16.0, w - 32.0, 84.0, 12.0);
                fill_round_rect(g, argb(40, 255, 114, 16), 28.0, 32.0, 44.0, 52.0, 10.0);
                draw_phone_icon(g, 50.0, 58.0, argb(255, 255, 138, 43));
                draw_text(g, &phone.device_name, 14.5, true, white, 82.0, 26.0, w - 110.0, 22.0, false);
                fill_circle(g, dot_color, 86.5, 57.5, 3.5);
                draw_text(g, phone.transport.label(), 11.5, false, muted, 95.0, 48.0, 140.0, 18.0, false);
                if phone.battery_pct >= 0 {
                    draw_battery(g, 83.0, 72.0, phone.battery_pct, phone.charging);
                    let bat_lbl = if phone.charging { format!("{}%  ⚡", phone.battery_pct) } else { format!("{}%", phone.battery_pct) };
                    draw_text(g, &bat_lbl, 11.5, true, white, 114.0, 68.0, 90.0, 18.0, false);
                }
                for r in hits.iter() {
                    let hov = ui.hover_id == Some(r.id);
                    let lbl = match r.id { ControlId::SendFile => "Send File", ControlId::SendClipboard => "Clipboard", ControlId::Screenshot => "Screenshot", ControlId::RingPhone => "Ring Phone", ControlId::OpenFullApp => "Open PhoneLink", ControlId::Refresh => "Refresh", _ => continue };
                    let is_primary = r.id == ControlId::OpenFullApp;
                    let fill_c = if is_primary { if hov { blue_hi } else { blue } } else if hov { card_hov } else { argb(255, 31, 31, 37) };
                    fill_round_rect(g, fill_c, r.x, r.y, r.w, r.h, 9.0);
                    if !is_primary { stroke_round_rect(g, border, 1.0, r.x, r.y, r.w, r.h, 9.0); }
                    draw_text(g, lbl, 12.0, is_primary, white, r.x, r.y, r.w, r.h, true);
                }
                let notif_top = 206.0;
                draw_text(g, &format!("Notifications ({})", phone.notifications.len()), 12.5, true, muted, 18.0, notif_top, w - 36.0, 22.0, false);
                fill_rect(g, border, 16.0, notif_top + 24.0, w - 32.0, 1.0);
                let list_bot = h - 76.0;
                if phone.notifications.is_empty() {
                    draw_text(g, if connected { "No active notifications" } else { "Open PhoneLink Companion on Wi-Fi" }, 12.0, false, dim, 20.0, notif_top + 48.0, w - 40.0, 40.0, true);
                } else {
                    let mut ny = notif_top + 30.0;
                    for (i, n) in phone.notifications.iter().enumerate() {
                        if ny + 56.0 > list_bot { break; }
                        fill_round_rect(g, argb(255, 31, 31, 37), 16.0, ny, w - 32.0, 52.0, 9.0);
                        draw_text(g, &n.app, 10.5, true, gold, 26.0, ny + 4.0, w - 76.0, 14.0, false);
                        let title = if n.title.is_empty() { &n.body } else { &n.title };
                        draw_text(g, title, 12.0, true, white, 26.0, ny + 18.0, w - 70.0, 16.0, false);
                        if !n.body.is_empty() && !n.title.is_empty() { draw_text(g, &n.body, 11.0, false, muted, 26.0, ny + 34.0, w - 52.0, 15.0, false); }
                        if !n.key.is_empty() { draw_text(g, "×", 14.0, true, if ui.hover_id == Some(ControlId::DismissNotif(i)) { white } else { dim }, w - 42.0, ny + 4.0, 22.0, 22.0, true); }
                        ny += 58.0;
                    }
                }
                if !ui.toast.is_empty() { draw_text(g, &ui.toast, 11.0, false, blue_hi, 16.0, h - 70.0, w - 32.0, 18.0, true); }
            } else {
                fill_rect(g, bg_main, 0.0, 0.0, w, h);
                fill_rect(g, bg_rail, 0.0, 0.0, RAIL_W, h);
                fill_rect(g, border, RAIL_W - 1.0, 0.0, 1.0, h);
                draw_phone_icon(g, RAIL_W * 0.5, TOP_H * 0.5, argb(255, 255, 138, 43));

                let rail_active = ui.active_tab == AppTab::Notifications;
                if rail_active || ui.hover_id == Some(ControlId::TabNotifications) {
                    fill_round_rect(g, if rail_active { argb(40, 245, 180, 36) } else { card_hov }, 6.0, TOP_H + 10.0, RAIL_W - 12.0, 44.0, 8.0);
                }
                if !phone.notifications.is_empty() {
                    fill_round_rect(g, gold, 8.0, TOP_H + 20.0, RAIL_W - 16.0, 22.0, 11.0);
                    draw_text(g, &format!("+{}", phone.notifications.len()), 11.0, true, argb(255, 18, 18, 20), 8.0, TOP_H + 20.0, RAIL_W - 16.0, 22.0, true);
                } else {
                    draw_text(g, "0", 11.5, true, dim, 8.0, TOP_H + 20.0, RAIL_W - 16.0, 22.0, true);
                }

                fill_rect(g, bg_top, RAIL_W, 0.0, w - RAIL_W, TOP_H);
                fill_rect(g, border, RAIL_W, TOP_H - 1.0, w - RAIL_W, 1.0);
                for (cid, tab, label) in [(ControlId::TabMessages, AppTab::Messages, "Messages"), (ControlId::TabCalls, AppTab::Calls, "Calls"), (ControlId::TabPhotos, AppTab::Photos, "Photos"), (ControlId::TabTools, AppTab::Tools, "Tools")] {
                    if let Some(r) = hits.iter().find(|x| x.id == cid) {
                        let active = ui.active_tab == tab;
                        if ui.hover_id == Some(cid) && !active { fill_round_rect(g, card_hov, r.x, r.y, r.w, r.h, 6.0); }
                        draw_text(g, label, 13.5, active, if active { white } else { muted }, r.x, r.y, r.w, r.h, true);
                        if active { fill_round_rect(g, gold, r.x + 16.0, TOP_H - 3.0, r.w - 32.0, 3.0, 1.5); }
                    }
                }

                let status_x = (w - 290.0).max(RAIL_W + 390.0);
                fill_circle(g, dot_color, status_x, TOP_H * 0.5, 4.0);
                draw_text(g, &phone.device_name, 12.5, true, white, status_x + 10.0, 0.0, 130.0, TOP_H, false);
                if phone.battery_pct >= 0 {
                    draw_battery(g, status_x + 142.0, TOP_H * 0.5 - 5.5, phone.battery_pct, phone.charging);
                    draw_text(g, &format!("{}%", phone.battery_pct), 12.0, false, muted, status_x + 170.0, 0.0, 42.0, TOP_H, false);
                }
                if let Some(rr) = hits.iter().find(|x| x.id == ControlId::Refresh) {
                    if ui.hover_id == Some(ControlId::Refresh) { fill_round_rect(g, card_hov, rr.x, rr.y, rr.w, rr.h, 6.0); }
                    draw_text(g, "↻", 16.0, false, muted, rr.x, rr.y - 1.0, rr.w, rr.h, true);
                }

                let (body_x, body_w) = (RAIL_W, (w - RAIL_W).max(300.0));
                match ui.active_tab {
                    AppTab::Messages => {
                        fill_rect(g, bg_list, body_x, TOP_H, LIST_W, h - TOP_H);
                        fill_rect(g, border, body_x + LIST_W - 1.0, TOP_H, 1.0, h - TOP_H);
                        if let Some(sr) = hits.iter().find(|x| x.id == ControlId::SearchInput) { draw_input_box(g, *sr, &ui.search_query, "Search messages", ui.focus == FocusField::SearchMessages, ui.hover_id == Some(ControlId::SearchInput)); }
                        if let Some(nb) = hits.iter().find(|x| x.id == ControlId::SmsNewBtn) {
                            fill_round_rect(g, if ui.hover_id == Some(ControlId::SmsNewBtn) { card_hov } else { card_bg }, nb.x, nb.y, nb.w, nb.h, 6.0);
                            draw_text(g, "✎", 15.0, false, white, nb.x, nb.y, nb.w, nb.h, true);
                        }
                        draw_text(g, "▾  Recent", 12.0, true, muted, body_x + 14.0, TOP_H + 56.0, 120.0, 22.0, false);

                        let list_top = TOP_H + 84.0;
                        GdipSetClipRect(g, body_x, list_top, LIST_W - 1.0, (h - list_top).max(1.0), CombineModeReplace);
                        let threads = ui.filtered_threads(phone);
                        if threads.is_empty() { draw_text(g, "No messages found", 12.5, false, dim, body_x + 16.0, list_top + 12.0, LIST_W - 32.0, 28.0, false); }
                        else {
                            for r in hits.iter() {
                                if let ControlId::SmsRow(i) = r.id {
                                    if let Some((addr, sender, latest)) = threads.get(i) {
                                        let active = !ui.selected_thread.is_empty() && crate::phone::norm_addr(addr) == crate::phone::norm_addr(&ui.selected_thread);
                                        if active { fill_round_rect(g, argb(255, 48, 48, 56), r.x, r.y, r.w, r.h, 8.0); }
                                        else if ui.hover_id == Some(r.id) { fill_round_rect(g, argb(255, 40, 40, 46), r.x, r.y, r.w, r.h, 8.0); }
                                        let disp = if sender == addr { format_phone(addr) } else { sender.clone() };
                                        draw_avatar(g, r.x + 26.0, r.y + r.h * 0.5, 17.0, &disp);
                                        draw_text(g, &disp, 13.0, true, white, r.x + 52.0, r.y + 8.0, r.w - 60.0, 20.0, false);
                                        draw_wrapped_text(g, latest, 11.5, muted, r.x + 52.0, r.y + 28.0, r.w - 60.0, 32.0);
                                    }
                                }
                            }
                        }
                        GdipResetClip(g);

                        let (cx, cw, hdr_h) = (body_x + LIST_W, (w - (body_x + LIST_W)).max(240.0), 62.0);
                        fill_rect(g, bg_main, cx, TOP_H, cw, hdr_h);
                        fill_rect(g, border, cx, TOP_H + hdr_h - 1.0, cw, 1.0);

                        if ui.selected_thread.is_empty() {
                            if let Some(r) = hits.iter().find(|x| x.id == ControlId::SmsToInput) { draw_input_box(g, *r, &ui.sms_to, "To: enter phone number...", ui.focus == FocusField::SmsTo, ui.hover_id == Some(ControlId::SmsToInput)); }
                            draw_text(g, "Select a conversation on the left or enter a phone number above", 13.0, false, dim, cx + 24.0, TOP_H + hdr_h + 40.0, cw - 48.0, 30.0, true);
                        } else {
                            let conv = phone.conversation_for(&ui.selected_thread);
                            let raw_sender = conv.last().map(|m| m.sender.as_str()).unwrap_or(&ui.selected_thread);
                            let disp = if raw_sender == ui.selected_thread { format_phone(&ui.selected_thread) } else { raw_sender.to_string() };
                            draw_avatar(g, cx + 36.0, TOP_H + hdr_h * 0.5, 18.0, &disp);
                            draw_text(g, &disp, 15.5, true, white, cx + 64.0, TOP_H + 10.0, cw - 140.0, 22.0, false);
                            draw_text(g, &format_phone(&ui.selected_thread), 11.5, false, muted, cx + 64.0, TOP_H + 33.0, cw - 140.0, 18.0, false);
                            if let Some(cb) = hits.iter().find(|x| x.id == ControlId::HeaderCallBtn) {
                                fill_round_rect(g, if ui.hover_id == Some(ControlId::HeaderCallBtn) { card_hov } else { card_bg }, cb.x, cb.y, cb.w, cb.h, 6.0);
                                stroke_round_rect(g, border, 1.0, cb.x, cb.y, cb.w, cb.h, 6.0);
                                draw_text(g, "📞", 14.0, false, white, cb.x, cb.y, cb.w, cb.h, true);
                            }

                            let (chat_top, chat_bot) = (TOP_H + hdr_h, h - 68.0);
                            let chat_h = (chat_bot - chat_top).max(40.0);
                            GdipSetClipRect(g, cx, chat_top, cw, chat_h, CombineModeReplace);
                            let max_bw = (cw * 0.68).clamp(180.0, 520.0);
                            let mut measured = Vec::with_capacity(conv.len());
                            let mut total_h = 16.0f32;
                            for m in &conv {
                                let (tw, th) = measure_wrapped(g, &m.body, 13.0, max_bw - 28.0);
                                let (bw, bh) = ((tw + 28.0).clamp(64.0, max_bw), (th + 22.0).max(38.0));
                                measured.push((bw, bh, *m));
                                total_h += bh + 18.0;
                            }
                            let max_scroll = (total_h - chat_h).max(0.0);
                            if ui.chat_scroll > max_scroll { ui.chat_scroll = max_scroll; }
                            let mut y = if total_h <= chat_h { chat_top + 14.0 } else { chat_bot - total_h + ui.chat_scroll };
                            for (bw, bh, m) in measured {
                                if y + bh >= chat_top - 10.0 && y <= chat_bot + 10.0 {
                                    if m.is_me {
                                        let bx = cx + cw - 20.0 - bw;
                                        fill_round_rect(g, blue, bx, y, bw, bh, 10.0);
                                        draw_wrapped_text(g, &m.body, 13.0, white, bx + 14.0, y + 11.0, bw - 28.0, bh - 16.0);
                                    } else {
                                        draw_avatar(g, cx + 34.0, y + 16.0, 14.0, &disp);
                                        let bx = cx + 56.0;
                                        fill_round_rect(g, argb(255, 51, 51, 57), bx, y, bw, bh, 10.0);
                                        draw_wrapped_text(g, &m.body, 13.0, white, bx + 14.0, y + 11.0, bw - 28.0, bh - 16.0);
                                    }
                                }
                                y += bh + 18.0;
                            }
                            GdipResetClip(g);
                        }

                        if let Some(r) = hits.iter().find(|x| x.id == ControlId::SmsBodyInput) { draw_input_box(g, *r, &ui.sms_body, "Send a message", ui.focus == FocusField::SmsBody, ui.hover_id == Some(ControlId::SmsBodyInput)); }
                        if let Some(r) = hits.iter().find(|x| x.id == ControlId::SmsSendBtn) {
                            fill_round_rect(g, if ui.hover_id == Some(ControlId::SmsSendBtn) { card_hov } else { card_bg }, r.x, r.y, r.w, r.h, 6.0);
                            stroke_round_rect(g, border, 1.0, r.x, r.y, r.w, r.h, 6.0);
                            draw_send_icon(g, r.x + r.w * 0.5, r.y + r.h * 0.5, if ui.sms_body.trim().is_empty() { muted } else { gold });
                        }
                    }
                    AppTab::Calls => {
                        let (mx, mw) = (body_x + 24.0, (body_w - 48.0).max(240.0));
                        if let Some(r) = hits.iter().find(|x| x.id == ControlId::CallNumberInput) { draw_input_box(g, *r, &ui.call_number, "Enter phone number to dial...", ui.focus == FocusField::CallNumber, ui.hover_id == Some(ControlId::CallNumberInput)); }
                        if let Some(r) = hits.iter().find(|x| x.id == ControlId::CallDialBtn) {
                            fill_round_rect(g, if ui.hover_id == Some(ControlId::CallDialBtn) { green } else { argb(255, 34, 197, 94) }, r.x, r.y, r.w, r.h, 6.0);
                            draw_text(g, "Call", 13.0, true, argb(255, 16, 16, 20), r.x, r.y, r.w, r.h, true);
                        }
                        if phone.calls.is_empty() { draw_text(g, "No recent calls synced.", 13.0, false, dim, mx, TOP_H + 80.0, mw, 30.0, false); }
                        else {
                            for r in hits.iter() {
                                if let ControlId::CallRow(i) = r.id {
                                    if let Some(c) = phone.calls.get(i) {
                                        fill_round_rect(g, if ui.hover_id == Some(r.id) { card_hov } else { card_bg }, r.x, r.y, r.w, r.h, 8.0);
                                        let disp = if c.name == c.number { format_phone(&c.number) } else { c.name.clone() };
                                        draw_avatar(g, r.x + 26.0, r.y + r.h * 0.5, 15.0, &disp);
                                        draw_text(g, &disp, 13.0, true, white, r.x + 50.0, r.y + 6.0, r.w - 210.0, 18.0, false);
                                        draw_text(g, &format_phone(&c.number), 11.5, false, muted, r.x + 50.0, r.y + 25.0, r.w - 210.0, 16.0, false);
                                        draw_text(g, &format!("{}  •  {}s", c.call_type, c.duration_s), 12.0, true, if c.call_type == "Missed" { red } else { muted }, r.x + r.w - 155.0, r.y, 140.0, r.h, true);
                                    }
                                }
                            }
                        }
                    }
                    AppTab::Photos => {
                        let (mx, mw) = (body_x + 24.0, (body_w - 48.0).max(240.0));
                        if phone.photos.is_empty() { draw_text(g, "Syncing recent phone photos over Wi-Fi...", 13.0, false, dim, mx, TOP_H + 28.0, mw, 30.0, false); }
                        else {
                            for r in hits.iter() {
                                if let ControlId::PhotoTile(i) = r.id {
                                    if let Some(p) = phone.photos.get(i) {
                                        fill_round_rect(g, card_bg, r.x, r.y, r.w, r.h, 8.0);
                                        let img = ui.get_or_load_photo(&p.path);
                                        if !img.is_null() { draw_image_cover(g, img, r.x, r.y, r.w, r.h, 8.0); }
                                        stroke_round_rect(g, if ui.hover_id == Some(r.id) { gold } else { border }, if ui.hover_id == Some(r.id) { 1.6 } else { 1.0 }, r.x, r.y, r.w, r.h, 8.0);
                                    }
                                }
                            }
                        }
                    }
                    AppTab::Notifications => {
                        let (mx, mw) = (body_x + 24.0, (body_w - 48.0).max(240.0));
                        if phone.notifications.is_empty() { draw_text(g, "No active phone notifications.", 13.0, false, dim, mx, TOP_H + 28.0, mw, 30.0, false); }
                        else {
                            let mut ny = TOP_H + 24.0;
                            for (i, n) in phone.notifications.iter().enumerate() {
                                if ny + 62.0 > h - 24.0 { break; }
                                fill_round_rect(g, card_bg, mx, ny, mw, 58.0, 9.0);
                                draw_text(g, &n.app, 11.0, true, gold, mx + 14.0, ny + 5.0, 200.0, 16.0, false);
                                draw_text(g, &n.title, 13.0, true, white, mx + 14.0, ny + 21.0, mw - 60.0, 18.0, false);
                                draw_text(g, &n.body, 12.0, false, muted, mx + 14.0, ny + 38.0, mw - 60.0, 16.0, false);
                                if !n.key.is_empty() { draw_text(g, "×", 16.0, true, if ui.hover_id == Some(ControlId::DismissNotif(i)) { white } else { dim }, mx + mw - 34.0, ny + 6.0, 26.0, 26.0, true); }
                                ny += 66.0;
                            }
                        }
                    }
                    AppTab::Tools => {
                        let (mx, mw) = (body_x + 24.0, (body_w - 48.0).max(240.0));
                        for r in hits.iter() {
                            let hov = ui.hover_id == Some(r.id);
                            let lbl = match r.id { ControlId::SendFile => "Send File", ControlId::SendClipboard => "Send Clipboard", ControlId::Screenshot => "Screenshot", ControlId::RingPhone => "Ring Phone", _ => continue };
                            fill_round_rect(g, if hov { card_hov } else { card_bg }, r.x, r.y, r.w, r.h, 8.0);
                            stroke_round_rect(g, if hov { gold } else { border }, 1.0, r.x, r.y, r.w, r.h, 8.0);
                            draw_text(g, lbl, 13.0, true, white, r.x, r.y, r.w, r.h, true);
                        }
                        fill_round_rect(g, card_bg, mx, TOP_H + 96.0, mw, 150.0, 10.0);
                        stroke_round_rect(g, border, 1.0, mx, TOP_H + 96.0, mw, 150.0, 10.0);
                        draw_text(g, "Drop any file here to send to your phone", 15.0, true, white, mx, TOP_H + 138.0, mw, 26.0, true);
                        draw_text(g, "Transfers automatically over Wi-Fi (or USB ADB) → /sdcard/Download/", 12.5, false, muted, mx, TOP_H + 170.0, mw, 22.0, true);
                    }
                }
                if !ui.toast.is_empty() {
                    fill_round_rect(g, argb(235, 24, 24, 28), w - 320.0, TOP_H + 12.0, 300.0, 30.0, 8.0);
                    stroke_round_rect(g, gold, 1.0, w - 320.0, TOP_H + 12.0, 300.0, 30.0, 8.0);
                    draw_text(g, &ui.toast, 12.0, true, white, w - 310.0, TOP_H + 12.0, 280.0, 30.0, true);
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
