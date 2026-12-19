use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Graphics::GdiPlus::*;
use windows_sys::Win32::System::Memory::{
    MapViewOfFile, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileMappingW(
        hfile: HANDLE,
        lpfilemappingattributes: *const c_void,
        flprotect: u32,
        dwmaximumsizehigh: u32,
        dwmaximumsizelow: u32,
        lpname: *const u16,
    ) -> HANDLE;
}

pub const CAM_W: i32 = 1280;
pub const CAM_H: i32 = 720;
const CAM_PIXELS_BYTES: usize = (CAM_W as usize) * (CAM_H as usize) * 3;
const SHM_HEADER_BYTES: usize = 16;
const SHM_TOTAL_BYTES: usize = SHM_HEADER_BYTES + CAM_PIXELS_BYTES;
const SHM_MAGIC: u32 = 0x504C_4341; // "PLCA"

static FRAME_SEQ: AtomicU32 = AtomicU32::new(1);

#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateMemStream(pinit: *const u8, cbinit: u32) -> *mut c_void;
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdipCreateBitmapFromStream(stream: *mut c_void, bitmap: *mut *mut GpBitmap) -> i32;
    fn GdipImageRotateFlip(image: *mut GpImage, rf_type: i32) -> i32;
}

pub unsafe fn apply_rotation(img: *mut GpImage, deg: i32) {
    if img.is_null() { return; }
    let norm = ((deg % 360) + 360) % 360;
    let rf = match norm {
        90 => 1,  // Rotate90FlipNone
        180 => 2, // Rotate180FlipNone
        270 => 3, // Rotate270FlipNone
        _ => return,
    };
    GdipImageRotateFlip(img, rf);
}

unsafe fn release_com(unk: *mut c_void) {
    if unk.is_null() {
        return;
    }
    let vtbl = *(unk as *const *const *const c_void);
    let release_fn: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtbl.add(2));
    release_fn(unk);
}

pub unsafe fn load_image_from_jpeg_bytes(bytes: &[u8]) -> *mut GpImage {
    if bytes.len() < 16 {
        return ptr::null_mut();
    }
    let stream = SHCreateMemStream(bytes.as_ptr(), bytes.len() as u32);
    if stream.is_null() {
        return ptr::null_mut();
    }
    let mut bmp: *mut GpBitmap = ptr::null_mut();
    let st = GdipCreateBitmapFromStream(stream, &mut bmp);
    release_com(stream);
    if st == 0 && !bmp.is_null() {
        bmp as *mut GpImage
    } else {
        ptr::null_mut()
    }
}

pub struct SharedCameraWriter {
    mapping: HANDLE,
    view: *mut u8,
    mem_dc: HDC,
    dib: HBITMAP,
    old_bmp: HGDIOBJ,
    dib_bits: *mut u8,
}

unsafe impl Send for SharedCameraWriter {}

impl SharedCameraWriter {
    pub fn new() -> Option<Self> {
        unsafe {
            let name: Vec<u16> = "Local\\PhoneLinkRustCameraFrame"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let mapping = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                ptr::null(),
                PAGE_READWRITE,
                0,
                SHM_TOTAL_BYTES as u32,
                name.as_ptr(),
            );
            if mapping.is_null() {
                return None;
            }
            let view_addr = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, SHM_TOTAL_BYTES);
            if view_addr.Value.is_null() {
                CloseHandle(mapping);
                return None;
            }
            let view = view_addr.Value as *mut u8;

            // Reusable 1280x720 bottom-up 24-bit BGR DIBSection (exact DirectShow RGB24 layout!)
            let mem_dc = CreateCompatibleDC(ptr::null_mut());
            let mut bi: BITMAPINFO = zeroed();
            bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = CAM_W;
            bi.bmiHeader.biHeight = CAM_H; // positive = bottom-up BGR24
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 24;
            bi.bmiHeader.biCompression = BI_RGB;
            let mut bits: *mut c_void = ptr::null_mut();
            let dib = CreateDIBSection(mem_dc, &bi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            if dib.is_null() || bits.is_null() {
                DeleteDC(mem_dc);
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view as *mut c_void });
                CloseHandle(mapping);
                return None;
            }
            let old_bmp = SelectObject(mem_dc, dib as HGDIOBJ);

            Some(Self {
                mapping,
                view,
                mem_dc,
                dib,
                old_bmp,
                dib_bits: bits as *mut u8,
            })
        }
    }

    pub fn write_jpeg(&mut self, jpeg: &[u8], rot_deg: i32) {
        unsafe {
            let img = load_image_from_jpeg_bytes(jpeg);
            if img.is_null() {
                return;
            }
            apply_rotation(img, rot_deg);
            let (mut iw, mut ih) = (0u32, 0u32);
            GdipGetImageWidth(img, &mut iw);
            GdipGetImageHeight(img, &mut ih);
            let mut g: *mut GpGraphics = ptr::null_mut();
            GdipCreateFromHDC(self.mem_dc, &mut g);
            if !g.is_null() {
                GdipGraphicsClear(g, 0xFF12_1418);
                GdipSetInterpolationMode(g, InterpolationModeBilinear);
                if iw > 0 && ih > 0 {
                    let scale = (CAM_W as f32 / iw as f32).min(CAM_H as f32 / ih as f32);
                    let dw = (iw as f32 * scale).round() as i32;
                    let dh = (ih as f32 * scale).round() as i32;
                    let dx = (CAM_W - dw) / 2;
                    let dy = (CAM_H - dh) / 2;
                    GdipDrawImageRectI(g, img, dx, dy, dw, dh);
                } else {
                    GdipDrawImageRectI(g, img, 0, 0, CAM_W, CAM_H);
                }
                GdipDeleteGraphics(g);
            }
            GdipDisposeImage(img);

            // Copy pixels into shared memory and bump sequence counter
            ptr::copy_nonoverlapping(self.dib_bits, self.view.add(SHM_HEADER_BYTES), CAM_PIXELS_BYTES);
            let hdr = self.view as *mut u32;
            ptr::write_volatile(hdr.add(0), SHM_MAGIC);
            ptr::write_volatile(hdr.add(1), CAM_W as u32);
            ptr::write_volatile(hdr.add(2), CAM_H as u32);
            let seq = FRAME_SEQ.fetch_add(1, Ordering::Relaxed);
            ptr::write_volatile(hdr.add(3), seq);
        }
    }
}

impl Drop for SharedCameraWriter {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem_dc, self.old_bmp);
            DeleteObject(self.dib as HGDIOBJ);
            DeleteDC(self.mem_dc);
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view as *mut c_void });
            CloseHandle(self.mapping);
        }
    }
}

pub fn is_vcam_registered() -> bool {
    let p = std::env::var("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_default()
        .join(r"Programs\PhoneLink Rust\phonelink-vcam.dll");
    p.is_file()
}
