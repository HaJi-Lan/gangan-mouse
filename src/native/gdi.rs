use std::{cell::RefCell, ffi::c_void, ptr::null_mut, time::{Duration, Instant}};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Gdi::*,
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

thread_local! {
    static SURFACES: RefCell<Vec<Surface>> = const { RefCell::new(Vec::new()) };
}

struct Surface {
    hwnd: usize,
    pid: u32,
    size: (usize, usize),
    used: Instant,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut c_void,
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

impl Surface {
    fn new(hwnd: usize, pid: u32, source: HDC, size: (usize, usize)) -> Result<Self, String> {
        unsafe {
            let dc = CreateCompatibleDC(source);
            if dc.is_null() { return Err("CreateCompatibleDC failed".into()); }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = size.0 as i32;
            info.bmiHeader.biHeight = -(size.1 as i32);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(source, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                if !bitmap.is_null() { DeleteObject(bitmap); }
                DeleteDC(dc);
                return Err("CreateDIBSection failed".into());
            }
            let previous = SelectObject(dc, bitmap);
            if previous.is_null() || previous as isize == -1 {
                DeleteObject(bitmap);
                DeleteDC(dc);
                return Err("SelectObject failed".into());
            }
            SetStretchBltMode(dc, HALFTONE);
            SetBrushOrgEx(dc, 0, 0, null_mut());
            Ok(Self { hwnd, pid, size, used: Instant::now(), dc, bitmap, previous, bits })
        }
    }
}

struct SourceDc { hwnd: HWND, dc: HDC, dpi: DPI_AWARENESS_CONTEXT }
impl Drop for SourceDc {
    fn drop(&mut self) {
        unsafe {
            if !self.dc.is_null() { ReleaseDC(self.hwnd, self.dc); }
            if !self.dpi.is_null() { SetThreadDpiAwarenessContext(self.dpi); }
        }
    }
}

pub(super) fn clear() { SURFACES.with(|surfaces| surfaces.borrow_mut().clear()); }

pub(super) fn capture(hwnd: usize, source_size: (usize, usize), size: (usize, usize),
    client: bool, output: &mut [u8]) -> Result<(), String> {
    let len = super::image_len(size.0, size.1)?;
    if output.len() != len || source_size.0 == 0 || source_size.1 == 0
        || source_size.0 > i32::MAX as usize || source_size.1 > i32::MAX as usize {
        return Err("invalid capture dimensions".into());
    }
    let mut pid = 0;
    if unsafe { GetWindowThreadProcessId(hwnd as _, &mut pid) } == 0 {
        return Err("invalid window handle".into());
    }
    let source = unsafe {
        let dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let dc = if client { GetDC(hwnd as _) } else { GetWindowDC(hwnd as _) };
        SourceDc { hwnd: hwnd as _, dc, dpi }
    };
    if source.dc.is_null() { return Err("GetDC failed".into()); }
    SURFACES.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.retain(|surface| {
            let mut owner = 0;
            surface.used.elapsed() < Duration::from_secs(30)
                && unsafe { GetWindowThreadProcessId(surface.hwnd as _, &mut owner) } != 0
                && owner == surface.pid
                && (surface.hwnd != hwnd || surface.size == size)
        });
        let index = match cache.iter().position(|s| s.hwnd == hwnd && s.pid == pid) {
            Some(index) => index,
            None => {
                if cache.len() >= 4 {
                    let oldest = cache.iter().enumerate().min_by_key(|(_, s)| s.used).unwrap().0;
                    cache.swap_remove(oldest);
                }
                cache.push(Surface::new(hwnd, pid, source.dc, size)?);
                cache.len() - 1
            }
        };
        let surface = &mut cache[index];
        surface.used = Instant::now();
        unsafe {
            let (w, h) = (size.0 as i32, size.1 as i32);
            let copied = if source_size == size {
                BitBlt(surface.dc, 0, 0, w, h, source.dc, 0, 0, SRCCOPY)
            } else {
                StretchBlt(surface.dc, 0, 0, w, h, source.dc, 0, 0,
                    source_size.0 as i32, source_size.1 as i32, SRCCOPY)
            };
            let flushed = GdiFlush();
            if copied == 0 || flushed == 0 {
                cache.swap_remove(index);
                return Err("GDI capture failed".into());
            }
            let bits = std::slice::from_raw_parts(surface.bits.cast::<u8>(), len / 3 * 4);
            for (rgb, bgra) in output.chunks_exact_mut(3).zip(bits.chunks_exact(4)) {
                rgb.copy_from_slice(&[bgra[2], bgra[1], bgra[0]]);
            }
        }
        Ok(())
    })
}
