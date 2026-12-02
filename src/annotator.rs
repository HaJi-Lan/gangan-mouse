use std::{
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpStream},
    num::NonZeroIsize,
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use raw_window_handle::{HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};
use wry::{WebContext, WebView, WebViewBuilder};

const ORIGIN: &str = "http://127.0.0.1:22288";
const PAGE: &str = "/tool/annotator";
const WINDOW_CLASS: *const u16 = w!("GanganMouseAnnotator");

#[derive(Default)]
pub struct Annotator {
    window: Option<AnnotatorWindow>,
    startup: Option<Receiver<Result<(), String>>>,
    config: String,
}

impl Annotator {
    pub fn open(&mut self, config: &str, ctx: &eframe::egui::Context) {
        if let Some(window) = &self.window {
            window.focus();
            return;
        }
        if self.startup.is_some() {
            return;
        }

        self.config = config.to_owned();
        let (ready, startup) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(20);
            while Instant::now() < deadline {
                if server_ready() {
                    let _ = ready.send(Ok(()));
                    ctx.request_repaint();
                    return;
                }
                thread::sleep(Duration::from_millis(250));
            }
            let _ = ready.send(Err("素材标注服务启动超时，请查看运行日志后重试".into()));
            ctx.request_repaint();
        });
        self.startup = Some(startup);
    }

    pub fn is_starting(&self) -> bool {
        self.startup.is_some()
    }

    pub fn update(&mut self, frame: &eframe::Frame, root: &Path) -> Result<(), String> {
        if let Some(window) = &mut self.window {
            window.pause_when_hidden();
            return Ok(());
        }
        let Some(startup) = &self.startup else {
            return Ok(());
        };
        let result = match startup.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => Err("素材标注服务检测中断".into()),
        };
        self.startup = None;
        result?;

        let RawWindowHandle::Win32(owner) = frame.window_handle().map_err(|e| e.to_string())?.as_raw()
        else {
            return Err("无法获取主窗口句柄".into());
        };
        self.window = Some(AnnotatorWindow::new(
            owner.hwnd.get() as HWND,
            root.join("runtime/webview2"),
            &self.config,
        )?);
        Ok(())
    }
}

fn server_ready() -> bool {
    let address = SocketAddr::from(([127, 0, 0, 1], 22288));
    let timeout = Duration::from_millis(350);
    let result = (|| -> std::io::Result<bool> {
        let mut stream = TcpStream::connect_timeout(&address, timeout)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        write!(stream, "GET {PAGE}/ready HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n")?;
        let mut status = String::new();
        let mut headers = BufReader::new(stream);
        headers.read_line(&mut status)?;
        if !status.starts_with("HTTP/1.1 204 ") {
            return Ok(false);
        }
        let expected = format!("x-gangan-desktop-pid: {}", std::process::id());
        for line in headers.lines().take(32) {
            let line = line?;
            if line.is_empty() {
                break;
            }
            if line.eq_ignore_ascii_case(&expected) {
                return Ok(true);
            }
        }
        Ok(false)
    })();
    result.unwrap_or(false)
}

struct NativeWindow(HWND);

impl HasWindowHandle for NativeWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, raw_window_handle::HandleError> {
        let hwnd = NonZeroIsize::new(self.0 as isize).ok_or(raw_window_handle::HandleError::Unavailable)?;
        // The native window remains alive for the lifetime of the borrowed handle.
        Ok(unsafe { WindowHandle::borrow_raw(Win32WindowHandle::new(hwnd).into()) })
    }
}

impl Drop for NativeWindow {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_CLOSE {
        // Keep the loaded editor and its unsaved edits for the next toolbar click.
        unsafe { ShowWindow(hwnd, SW_HIDE) };
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

struct AnnotatorWindow {
    // Drop the WebView before its context and native parent window.
    webview: WebView,
    _context: WebContext,
    native: NativeWindow,
    was_visible: bool,
}

impl AnnotatorWindow {
    fn new(owner: HWND, profile: PathBuf, config: &str) -> Result<Self, String> {
        let hwnd = unsafe {
            let instance = GetModuleHandleW(null_mut());
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: WINDOW_CLASS,
                ..std::mem::zeroed()
            };
            // RegisterClassW may report an existing class when retrying after a WebView error.
            RegisterClassW(&class);
            CreateWindowExW(
                0, WINDOW_CLASS, w!("肝肝鼠 · 素材标注"), WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT, CW_USEDEFAULT, 1360, 900, owner, null_mut(), instance, null_mut(),
            )
        };
        if hwnd.is_null() {
            return Err(format!("无法创建素材标注窗口：{}", std::io::Error::last_os_error()));
        }
        let native = NativeWindow(hwnd);
        let mut context = WebContext::new(Some(profile));
        let page = format!("{ORIGIN}{PAGE}");
        let config = config.bytes().filter(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            .map(char::from).collect::<String>();
        let url = format!("{page}?config={config}");
        let webview = WebViewBuilder::with_web_context(&mut context)
            .with_url(url)
            .with_navigation_handler(move |url| url == page || url.starts_with(&format!("{page}?")))
            .with_new_window_req_handler(|_| false)
            .build(&native)
            .map_err(|e| format!("无法加载素材标注窗口，请检查 Microsoft Edge WebView2 Runtime：{e}"))?;
        let window = Self { webview, _context: context, native, was_visible: true };
        window.focus();
        Ok(window)
    }

    fn focus(&self) {
        unsafe {
            let hwnd = self.native.0;
            ShowWindow(hwnd, if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(hwnd);
        }
        let _ = self.webview.focus();
    }

    fn pause_when_hidden(&mut self) {
        let visible = unsafe { IsWindowVisible(self.native.0) != 0 };
        if self.was_visible && !visible {
            let _ = self.webview.evaluate_script("window.dispatchEvent(new Event('annotator-hidden'))");
        }
        self.was_visible = visible;
    }
}
