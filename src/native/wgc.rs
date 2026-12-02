//! Window-only capture via Windows Graphics Capture and a reusable D3D11 readback texture.
use std::{cell::RefCell, time::{Duration, Instant}};
use windows::{
    core::{factory, Interface},
    Graphics::{
        Capture::{Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
            Dxgi::{Common::*, IDXGIDevice},
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
            RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED,
        },
    },
};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::ClientToScreen,
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

#[derive(Default)]
struct State {
    session: Option<Session>,
    graphics: Option<Graphics>,
    failed: Option<(usize, u32, Instant)>,
}

struct Graphics {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt: IDirect3DDevice,
    _apartment: Apartment,
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

impl Graphics {
    fn new() -> Result<Self, String> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(error)?;
        let apartment = Apartment;
        if !GraphicsCaptureSession::IsSupported().map_err(error)? {
            return Err("WGC is unavailable".into());
        }
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION,
                Some(&mut device), None, Some(&mut context))
        }.map_err(error)?;
        let device = device.ok_or("D3D11 device missing")?;
        let context = context.ok_or("D3D11 context missing")?;
        let dxgi: IDXGIDevice = device.cast().map_err(error)?;
        let winrt = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .and_then(|inspectable| inspectable.cast()).map_err(error)?;
        Ok(Self { device, context, winrt, _apartment: apartment })
    }
}

struct Session {
    hwnd: usize,
    pid: u32,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    staging: Option<(usize, usize, ID3D11Texture2D)>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

impl Session {
    fn new(graphics: &Graphics, hwnd: usize, pid: u32) -> Result<Self, String> {
        let interop: IGraphicsCaptureItemInterop = factory::<GraphicsCaptureItem, _>().map_err(error)?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(HWND(hwnd as _)) }.map_err(error)?;
        let size = item.Size().map_err(error)?;
        if size.Width <= 0 || size.Height <= 0 {
            return Err("WGC window has no frame".into());
        }
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&graphics.winrt, FORMAT, 2, size).map_err(error)?;
        let session = pool.CreateCaptureSession(&item).map_err(error)?;
        let state = Self { hwnd, pid, pool, session, size, staging: None };
        // Cursor position must not contaminate template matching.
        state.session.SetIsCursorCaptureEnabled(false).map_err(error)?;
        state.session.StartCapture().map_err(error)?;
        Ok(state)
    }

    fn latest_frame(&mut self, graphics: &Graphics, wait: Duration) -> Result<Option<Direct3D11CaptureFrame>, String> {
        let deadline = Instant::now() + wait;
        loop {
            let mut latest = None;
            for _ in 0..2 {
                match self.pool.TryGetNextFrame() {
                    Ok(frame) => {
                        if let Some(old) = latest.replace(frame) {
                            let _: windows::core::Result<()> = old.Close();
                        }
                    }
                    Err(_) => break,
                }
            }
            if let Some(frame) = latest {
                let size = frame.ContentSize().map_err(error)?;
                if size != self.size {
                    let _ = frame.Close();
                    self.pool.Recreate(&graphics.winrt, FORMAT, 2, size).map_err(error)?;
                    self.size = size;
                    continue;
                }
                return Ok(Some(frame));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn capture(&mut self, graphics: &Graphics, crop: Crop, wait: Duration) -> Result<Option<Vec<u8>>, String> {
        let Some(frame) = self.latest_frame(graphics, wait)? else { return Ok(None) };
        let result = self.read_frame(graphics, &frame, crop);
        let _ = frame.Close();
        result.map(Some)
    }

    fn read_frame(&mut self, graphics: &Graphics, frame: &Direct3D11CaptureFrame, crop: Crop) -> Result<Vec<u8>, String> {
        let surface = frame.Surface().map_err(error)?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().map_err(error)?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }.map_err(error)?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        if crop.right > desc.Width || crop.bottom > desc.Height ||
            crop.right > self.size.Width as u32 || crop.bottom > self.size.Height as u32 {
            return Err("WGC frame geometry changed".into());
        }
        let (width, height) = ((crop.right - crop.left) as usize, (crop.bottom - crop.top) as usize);
        if !matches!(&self.staging, Some((w, h, _)) if (*w, *h) == (width, height)) {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width as u32, Height: height as u32, MipLevels: 1, ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            let mut staging = None;
            unsafe { graphics.device.CreateTexture2D(&desc, None, Some(&mut staging)) }.map_err(error)?;
            self.staging = Some((width, height, staging.ok_or("WGC readback texture missing")?));
        }
        let (_, _, staging) = self.staging.as_ref().ok_or("WGC readback texture missing")?;
        let region = D3D11_BOX {
            left: crop.left, top: crop.top, front: 0,
            right: crop.right, bottom: crop.bottom, back: 1,
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            graphics.context.CopySubresourceRegion(staging, 0, 0, 0, 0, &texture, 0, Some(&region));
            graphics.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).map_err(error)?;
        }
        let result = unsafe {
            let mut rgb = vec![0; width * height * 3];
            for (y, row) in rgb.chunks_exact_mut(width * 3).enumerate() {
                let pixels = std::slice::from_raw_parts(
                    (mapped.pData as *const u8).add(y * mapped.RowPitch as usize), width * 4);
                for (dst, src) in row.chunks_exact_mut(3).zip(pixels.chunks_exact(4)) {
                    dst.copy_from_slice(&[src[2], src[1], src[0]]);
                }
            }
            graphics.context.Unmap(staging, 0);
            rgb
        };
        if result.iter().all(|&value| value == 0) {
            return Err("WGC returned a black frame".into());
        }
        Ok(result)
    }
}

#[derive(Clone, Copy)]
struct Crop {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

fn geometry(hwnd: usize, dimensions: (usize, usize)) -> Result<(u32, Crop), String> {
    let raw = hwnd as _;
    let mut pid = 0;
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let mut origin = POINT { x: 0, y: 0 };
    let mut bounds = rect;
    unsafe {
        if GetWindowThreadProcessId(raw, &mut pid) == 0 || IsWindowVisible(raw) == 0 ||
            IsIconic(raw) != 0 || GetAncestor(raw, GA_ROOT) != raw {
            return Err("window is unavailable for WGC".into());
        }
        let dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let available = GetClientRect(raw, &mut rect) != 0 &&
            ClientToScreen(raw, &mut origin) != 0;
        let extended = DwmGetWindowAttribute(HWND(hwnd as _), DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut bounds as *mut RECT as _, std::mem::size_of::<RECT>() as u32);
        if !dpi.is_null() {
            SetThreadDpiAwarenessContext(dpi);
        }
        extended.map_err(error)?;
        if !available || rect.right as usize != dimensions.0 || rect.bottom as usize != dimensions.1 {
            return Err("WGC client geometry changed".into());
        }
    }
    let left = origin.x - bounds.left;
    let top = origin.y - bounds.top;
    let right = left + rect.right;
    let bottom = top + rect.bottom;
    if left < 0 || top < 0 || right > bounds.right - bounds.left || bottom > bounds.bottom - bounds.top {
        return Err("WGC could not locate the client area".into());
    }
    Ok((pid, Crop { left: left as u32, top: top as u32, right: right as u32, bottom: bottom as u32 }))
}

pub(super) fn capture(hwnd: usize, size: (usize, usize)) -> Result<Option<Vec<u8>>, String> {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let (pid, crop) = match geometry(hwnd, size) {
            Ok(geometry) => geometry,
            Err(error) => {
                state.session = None;
                return Err(error);
            }
        };
        let State { graphics, session, failed } = &mut *state;
        if matches!(failed, Some((h, p, time)) if *h == hwnd && *p == pid && time.elapsed() < Duration::from_secs(5)) {
            return Ok(None);
        }
        let result = (|| {
            if graphics.is_none() {
                *graphics = Some(Graphics::new()?);
            }
            let graphics = graphics.as_ref().unwrap();
            let new = !matches!(session, Some(s) if s.hwnd == hwnd && s.pid == pid);
            if new {
                *session = None;
                *session = Some(Session::new(graphics, hwnd, pid)?);
            }
            // A low script polling rate can leave the bounded pool full of old
            // frames. Release those before requesting the next live frame.
            if !new {
                let pool = &session.as_ref().unwrap().pool;
                for _ in 0..2 {
                    let Ok(frame) = pool.TryGetNextFrame() else { break };
                    let _ = frame.Close();
                }
            }
            let wait = if new { Duration::from_millis(120) } else { Duration::from_millis(40) };
            session.as_mut().unwrap().capture(graphics, crop, wait)
        })();
        if result.is_err() {
            *session = None;
            *graphics = None;
            *failed = Some((hwnd, pid, Instant::now()));
        }
        result
    })
}

fn error(error: windows::core::Error) -> String {
    error.to_string()
}
