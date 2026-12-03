use std::{cell::RefCell, io, mem::zeroed, ptr::null_mut, sync::mpsc, thread};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WAIT_TIMEOUT, WPARAM},
    Graphics::Gdi::{ClientToScreen, ScreenToClient},
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{
            GetCurrentThreadId, GetProcessTimes, OpenProcess, WaitForSingleObject,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        },
    },
    UI::{
        HiDpi::{
            PhysicalToLogicalPointForPerMonitorDPI, SetThreadDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        WindowsAndMessaging::*,
    },
};

const CLICK_DURATION_MS: u32 = 24;
const FILETIME_UNIX_EPOCH: u64 = 116_444_736_000_000_000;

pub(super) struct MouseSync {
    thread_id: u32,
    worker: Option<thread::JoinHandle<()>>,
}

impl MouseSync {
    pub(super) fn start(targets: Vec<String>, primary: Option<&str>) -> Result<Self, String> {
        let primary_index = primary.map(|primary| {
            targets.iter().position(|target| target == primary)
                .ok_or_else(|| "主窗口必须是已勾选的同步窗口".to_string())
        }).transpose()?;
        let (ready, result) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("mouse-sync".into())
            .spawn(move || run(&targets, primary_index, ready))
            .map_err(|err| format!("无法启动鼠标同步：{err}"))?;
        match result.recv() {
            Ok(Ok(thread_id)) => Ok(Self { thread_id, worker: Some(worker) }),
            response => {
                let _ = worker.join();
                Err(response.ok().and_then(Result::err)
                    .unwrap_or_else(|| "鼠标同步启动失败".into()))
            }
        }
    }

    pub(super) fn is_running(&self) -> bool {
        self.worker.as_ref().is_some_and(|worker| !worker.is_finished())
    }
}

impl Drop for MouseSync {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
            let _ = worker.join();
        }
    }
}

struct Window {
    hwnd: HWND,
    pid: u32,
    process: HANDLE,
}

impl Window {
    fn open(target: &str) -> Option<Self> {
        let mut identity = target.split(':');
        let hwnd = identity.next()?.parse::<usize>().ok()? as HWND;
        let pid = identity.next()?.parse().ok()?;
        let created = identity.next()?.parse::<f64>().ok()?;
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid) };
        if process.is_null() {
            return None;
        }
        let window = Self { hwnd, pid, process };
        // The bridge serializes psutil's floating-point Unix creation time.
        ((process_created_at(process)? - created).abs() < 0.000_01 && window.is_current())
            .then_some(window)
    }

    fn is_current(&self) -> bool {
        let mut pid = 0;
        unsafe {
            WaitForSingleObject(self.process, 0) == WAIT_TIMEOUT
                && GetWindowThreadProcessId(self.hwnd, &mut pid) != 0
                && pid == self.pid
        }
    }

    fn client_size(&self) -> Option<(i32, i32)> {
        let mut rect: RECT = unsafe { zeroed() };
        unsafe {
            (self.is_current() && IsWindowVisible(self.hwnd) != 0
                && GetWindowLongW(self.hwnd, GWL_STYLE) as u32 & WS_DISABLED == 0
                && IsIconic(self.hwnd) == 0 && GetClientRect(self.hwnd, &mut rect) != 0
                && rect.right > 0 && rect.bottom > 0)
                .then_some((rect.right, rect.bottom))
        }
    }

    fn mouse_position(&self, offset: POINT) -> Option<LPARAM> {
        let mut origin = POINT { x: 0, y: 0 };
        unsafe {
            if ClientToScreen(self.hwnd, &mut origin) == 0 {
                return None;
            }
            let mut point = POINT { x: origin.x + offset.x, y: origin.y + offset.y };
            if PhysicalToLogicalPointForPerMonitorDPI(self.hwnd, &mut origin) == 0
                || PhysicalToLogicalPointForPerMonitorDPI(self.hwnd, &mut point) == 0
            {
                return None;
            }
            let x = i16::try_from(point.x - origin.x).ok()?;
            let y = i16::try_from(point.y - origin.y).ok()?;
            Some(((u32::from(y as u16) << 16) | u32::from(x as u16)) as LPARAM)
        }
    }
}

fn process_created_at(process: HANDLE) -> Option<f64> {
    let (mut creation, mut exit, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) =
        unsafe { zeroed() };
    if unsafe { GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let ticks = (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
    Some(ticks.checked_sub(FILETIME_UNIX_EPOCH)? as f64 / 10_000_000.0)
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.process) };
    }
}

struct Listener {
    windows: Vec<Window>,
    primary: Option<HWND>,
    pressed: Option<(HWND, POINT)>,
    drag_threshold: (u32, u32),
    timer: usize,
    pending_release: Vec<(usize, LPARAM)>,
}

impl Listener {
    fn new(windows: Vec<Window>, primary: Option<HWND>) -> Self {
        let drag_threshold = unsafe {
            (GetSystemMetrics(SM_CXDRAG).max(1) as u32, GetSystemMetrics(SM_CYDRAG).max(1) as u32)
        };
        Self { windows, primary, pressed: None, drag_threshold, timer: 0, pending_release: Vec::new() }
    }

    fn handle(&mut self, message: u32, point: POINT) {
        match message {
            WM_LBUTTONDOWN => {
                self.pressed = self.client_at(point).map(|(window, _, _)| (window, point));
            }
            WM_MOUSEMOVE => {
                if self.pressed.is_some_and(|(_, start)| !self.within_click_distance(start, point)) {
                    self.pressed = None;
                }
            }
            WM_LBUTTONUP => {
                let Some((original, start)) = self.pressed.take() else { return; };
                if self.within_click_distance(start, point) {
                    if let Some((source, size, point)) = self.client_at(point) {
                        if source == original {
                            self.send_click(source, size, point);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn within_click_distance(&self, start: POINT, point: POINT) -> bool {
        start.x.abs_diff(point.x) < self.drag_threshold.0
            && start.y.abs_diff(point.y) < self.drag_threshold.1
    }

    fn client_at(&self, mut point: POINT) -> Option<(HWND, (i32, i32), POINT)> {
        let hit = unsafe { WindowFromPhysicalPoint(point) };
        if hit.is_null() { return None; }
        let root = unsafe { GetAncestor(hit, GA_ROOT) };
        let window = self.windows.iter().find(|window| window.hwnd == root)?;
        let (width, height) = window.client_size()?;
        if unsafe { ScreenToClient(root, &mut point) } == 0
            || !(0..width).contains(&point.x) || !(0..height).contains(&point.y)
        {
            return None;
        }
        Some((root, (width, height), point))
    }

    fn send_click(&mut self, source: HWND, size: (i32, i32), point: POINT) {
        if self.primary.is_some_and(|primary| primary != source) {
            return;
        }
        self.release();
        for (index, window) in self.windows.iter().enumerate() {
            if window.hwnd == source || window.client_size() != Some(size) {
                continue;
            }
            let Some(position) = window.mouse_position(point) else { continue; };
            unsafe {
                PostMessageW(window.hwnd, WM_MOUSEMOVE, 0, position);
                if PostMessageW(window.hwnd, WM_LBUTTONDOWN, 1, position) != 0 {
                    self.pending_release.push((index, position));
                }
            }
        }
        if !self.pending_release.is_empty() {
            self.timer = unsafe { SetTimer(null_mut(), 0, CLICK_DURATION_MS, None) };
            if self.timer == 0 {
                self.release();
            }
        }
    }

    fn release(&mut self) {
        if self.timer != 0 {
            unsafe { KillTimer(null_mut(), self.timer) };
            self.timer = 0;
        }
        for (index, position) in self.pending_release.drain(..) {
            let window = &self.windows[index];
            if window.is_current() {
                unsafe {
                    PostMessageW(window.hwnd, WM_LBUTTONUP, 0, position);
                    PostMessageW(window.hwnd, WM_CAPTURECHANGED, 0, 0);
                }
            }
        }
    }
}

thread_local! {
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

unsafe extern "system" fn mouse_hook(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let mouse = &*(data as *const MSLLHOOKSTRUCT);
        if mouse.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) == 0 {
            LISTENER.with(|listener| {
                if let Ok(mut listener) = listener.try_borrow_mut() {
                    if let Some(listener) = listener.as_mut() {
                        listener.handle(message as u32, mouse.pt);
                    }
                }
            });
        }
    }
    CallNextHookEx(null_mut(), code, message, data)
}

fn run(targets: &[String], primary_index: Option<usize>, ready: mpsc::SyncSender<Result<u32, String>>) {
    unsafe {
        if SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null() {
            let _ = ready.send(Err("无法读取窗口的物理像素坐标".into()));
            return;
        }
        let Some(windows) = targets.iter().map(|target| Window::open(target)).collect::<Option<Vec<_>>>() else {
            let _ = ready.send(Err("同步窗口已失效，请刷新窗口列表并重新勾选".into()));
            return;
        };
        let primary = if let Some(index) = primary_index {
            let window = &windows[index];
            if window.client_size().is_none() {
                let _ = ready.send(Err("请恢复显示主窗口后再开启同步".into()));
                return;
            }
            Some(window.hwnd)
        } else {
            None
        };
        if windows.iter().filter_map(Window::client_size).count() < 2 {
            let _ = ready.send(Err("请选择至少两个已恢复显示的窗口".into()));
            return;
        }
        LISTENER.with(|listener| *listener.borrow_mut() = Some(Listener::new(windows, primary)));
        let mut message: MSG = zeroed();
        // Create the thread message queue before exposing its ID to the UI.
        PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE);
        let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), GetModuleHandleW(null_mut()), 0);
        if hook.is_null() {
            let _ = ready.send(Err(format!("无法监听鼠标点击：{}", io::Error::last_os_error())));
            return;
        }
        if ready.send(Ok(GetCurrentThreadId())).is_ok() {
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                if message.message == WM_TIMER {
                    LISTENER.with(|listener| {
                        if let Some(listener) = listener.borrow_mut().as_mut() {
                            if message.wParam == listener.timer {
                                listener.release();
                            }
                        }
                    });
                }
            }
        }
        UnhookWindowsHookEx(hook);
        LISTENER.with(|listener| {
            if let Some(mut listener) = listener.borrow_mut().take() {
                listener.release();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId};

    struct TestWindow(HWND);

    impl TestWindow {
        fn new(width: i32) -> Self {
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE, windows_sys::w!("STATIC"), windows_sys::w!("Mouse sync test"),
                    WS_POPUP | WS_VISIBLE, -25000, -25000, width, 120,
                    null_mut(), null_mut(), null_mut(), std::ptr::null(),
                )
            };
            assert!(!hwnd.is_null());
            Self(hwnd)
        }

        fn target(&self) -> String {
            let pid = unsafe { GetCurrentProcessId() };
            let created = process_created_at(unsafe { GetCurrentProcess() }).unwrap();
            format!("{}:{pid}:{created}", self.0 as usize)
        }

        fn take_message(&self, id: u32) -> Option<LPARAM> {
            let mut message: MSG = unsafe { zeroed() };
            (unsafe { PeekMessageW(&mut message, self.0, id, id, PM_REMOVE) } != 0)
                .then_some(message.lParam)
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn mirrors_click_to_every_same_size_window_without_repeating_the_source() {
        let dpi = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        assert!(!dpi.is_null());
        let [source, second, third, different] = [240, 240, 240, 260].map(TestWindow::new);
        let targets = [&source, &second, &third, &different].map(TestWindow::target);
        let windows = targets.iter().map(|target| Window::open(target).unwrap()).collect();
        let mut listener = Listener::new(windows, None);
        let click = POINT { x: 46, y: 23 };
        listener.send_click(source.0, (240, 120), click);
        listener.release();
        for target in [&second, &third] {
            let position = isize::try_from((23 << 16) | 46).unwrap();
            assert_eq!(target.take_message(WM_LBUTTONDOWN), Some(position));
            assert_eq!(target.take_message(WM_LBUTTONUP), Some(position));
            assert_eq!(target.take_message(WM_LBUTTONDOWN), None);
        }
        for excluded in [&source, &different] {
            assert_eq!(excluded.take_message(WM_LBUTTONDOWN), None);
            assert_eq!(excluded.take_message(WM_LBUTTONUP), None);
        }
        let sync = MouseSync::start(targets.to_vec(), None).unwrap();
        assert!(sync.is_running());
        drop(sync);
        let mixed = MouseSync::start(vec![source.target(), different.target()], Some(&different.target())).unwrap();
        assert!(mixed.is_running());
        drop(mixed);
        unsafe { SetThreadDpiAwarenessContext(dpi) };
    }

    #[test]
    fn only_the_primary_window_sends_clicks_in_primary_mode() {
        let dpi = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        assert!(!dpi.is_null());
        let [primary, second, third] = [240; 3].map(TestWindow::new);
        let targets = [&primary, &second, &third].map(TestWindow::target);
        let windows = targets.iter().map(|target| Window::open(target).unwrap()).collect();
        let mut listener = Listener::new(windows, Some(primary.0));
        let click = POINT { x: 46, y: 23 };
        for follower in [&second, &third] {
            listener.send_click(follower.0, (240, 120), click);
        }
        for window in [&primary, &second, &third] {
            assert_eq!(window.take_message(WM_LBUTTONDOWN), None);
        }
        listener.send_click(primary.0, (240, 120), click);
        listener.release();
        let position = (23 << 16) | 46;
        assert_eq!(primary.take_message(WM_LBUTTONDOWN), None);
        for follower in [&second, &third] {
            assert_eq!(follower.take_message(WM_LBUTTONDOWN), Some(position));
            assert_eq!(follower.take_message(WM_LBUTTONUP), Some(position));
        }
        unsafe { SetThreadDpiAwarenessContext(dpi) };
    }
}
