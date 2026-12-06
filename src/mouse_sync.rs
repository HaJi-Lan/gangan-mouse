use std::{cell::RefCell, io, mem::zeroed, ptr::null_mut, sync::mpsc, thread, time::{Duration, Instant}};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WAIT_TIMEOUT, WPARAM},
    Graphics::Gdi::{ClientToScreen, ScreenToClient},
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemServices::{MK_CONTROL, MK_LBUTTON, MK_SHIFT},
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
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_SHIFT},
        WindowsAndMessaging::*,
    },
};

const MIN_CLICK_DURATION: Duration = Duration::from_millis(24);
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

    fn matching_client_size(&self, source: (i32, i32)) -> Option<(i32, i32)> {
        // A tiled window can differ by a pixel due to rounding.
        self.client_size().filter(|&(width, height)| {
            width.abs_diff(source.0) <= 1 && height.abs_diff(source.1) <= 1
        })
    }

    fn mouse_position(&self, offset: POINT, size: (i32, i32), screen_coordinates: bool) -> Option<LPARAM> {
        let mut origin = POINT { x: 0, y: 0 };
        unsafe {
            if ClientToScreen(self.hwnd, &mut origin) == 0 {
                return None;
            }
            let mut point = POINT { x: origin.x + offset.x, y: origin.y + offset.y };
            let converted = PhysicalToLogicalPointForPerMonitorDPI(self.hwnd, &mut point) != 0;
            if !converted {
                if screen_coordinates || ((0..size.0).contains(&offset.x) && (0..size.1).contains(&offset.y)) {
                    return None;
                }
                // This API only converts points inside the window. Extrapolate
                // a drag outside the client area using its two inside corners.
                let span = POINT { x: size.0 - 1, y: size.1 - 1 };
                let mut corner = POINT { x: origin.x + span.x, y: origin.y + span.y };
                if PhysicalToLogicalPointForPerMonitorDPI(self.hwnd, &mut origin) == 0
                    || PhysicalToLogicalPointForPerMonitorDPI(self.hwnd, &mut corner) == 0
                {
                    return None;
                }
                let scale = |distance: i32, logical: i32, physical: i32| {
                    if physical == 0 { distance } else {
                        (f64::from(distance) * f64::from(logical) / f64::from(physical)).round() as i32
                    }
                };
                point.x = scale(offset.x, corner.x - origin.x, span.x);
                point.y = scale(offset.y, corner.y - origin.y, span.y);
            }
            if converted && !screen_coordinates {
                if PhysicalToLogicalPointForPerMonitorDPI(self.hwnd, &mut origin) == 0 {
                    return None;
                }
                point.x -= origin.x;
                point.y -= origin.y;
            }
            let x = i16::try_from(point.x).ok()?;
            let y = i16::try_from(point.y).ok()?;
            Some(((u32::from(y as u16) << 16) | u32::from(x as u16)) as LPARAM)
        }
    }
}

fn map_client_point(point: POINT, source: (i32, i32), target: (i32, i32)) -> POINT {
    // Map pixel centers, including positions outside the client area during a drag.
    let scale = |pixel: i32, from: i32, to: i32| {
        ((f64::from(pixel) + 0.5) * f64::from(to) / f64::from(from)).floor() as i32
    };
    POINT {
        x: scale(point.x, source.0, target.0),
        y: scale(point.y, source.1, target.1),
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

struct FollowerPress {
    index: usize,
    size: (i32, i32),
    position: LPARAM,
}

struct LeftPress {
    source: usize,
    size: (i32, i32),
    started: Instant,
    followers: Vec<FollowerPress>,
}

struct Listener {
    windows: Vec<Window>,
    primary: Option<HWND>,
    pressed: Option<LeftPress>,
    timer: usize,
}

impl Listener {
    fn new(windows: Vec<Window>, primary: Option<HWND>) -> Self {
        Self { windows, primary, pressed: None, timer: 0 }
    }

    fn handle(&mut self, message: u32, point: POINT, mouse_data: u32) {
        match message {
            WM_LBUTTONDOWN => {
                self.release();
                if let Some((source, size, offset)) = self.client_at(point) {
                    self.press(source, size, offset);
                }
            }
            WM_MOUSEMOVE if self.timer == 0 => self.drag(point),
            WM_LBUTTONUP => self.finish_press(point),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                if let Some((source, size, offset)) = self.client_at(point) {
                    self.scroll(source, size, offset, message, mouse_data);
                }
            }
            _ => {}
        }
    }

    fn client_at(&self, mut point: POINT) -> Option<(usize, (i32, i32), POINT)> {
        let hit = unsafe { WindowFromPhysicalPoint(point) };
        if hit.is_null() { return None; }
        let root = unsafe { GetAncestor(hit, GA_ROOT) };
        let (index, window) = self.windows.iter().enumerate().find(|(_, window)| window.hwnd == root)?;
        let (width, height) = window.client_size()?;
        if unsafe { ScreenToClient(root, &mut point) } == 0
            || !(0..width).contains(&point.x) || !(0..height).contains(&point.y)
        {
            return None;
        }
        Some((index, (width, height), point))
    }

    fn can_trigger(&self, source: usize) -> bool {
        self.primary.is_none_or(|primary| primary == self.windows[source].hwnd)
    }

    fn press(&mut self, source: usize, size: (i32, i32), point: POINT) {
        if !self.can_trigger(source) {
            return;
        }
        let mut followers = Vec::new();
        for (index, window) in self.windows.iter().enumerate() {
            if index == source {
                continue;
            }
            let Some(target_size) = window.matching_client_size(size) else { continue; };
            let offset = map_client_point(point, size, target_size);
            let Some(position) = window.mouse_position(offset, target_size, false) else { continue; };
            unsafe {
                PostMessageW(window.hwnd, WM_MOUSEMOVE, 0, position);
                if PostMessageW(window.hwnd, WM_LBUTTONDOWN, MK_LBUTTON as WPARAM, position) != 0 {
                    followers.push(FollowerPress { index, size: target_size, position });
                }
            }
        }
        if !followers.is_empty() {
            self.pressed = Some(LeftPress { source, size, started: Instant::now(), followers });
        }
    }

    fn drag(&mut self, mut point: POINT) {
        let Some(press) = &mut self.pressed else { return; };
        let source = &self.windows[press.source];
        // A drag belongs to the window where it began, even outside its client area.
        if source.client_size() != Some(press.size) || unsafe { ScreenToClient(source.hwnd, &mut point) } == 0 {
            self.release();
            return;
        }
        press.followers.retain_mut(|follower| {
            let window = &self.windows[follower.index];
            if window.client_size() != Some(follower.size) {
                Self::release_window(window, follower.position);
                return false;
            }
            let offset = map_client_point(point, press.size, follower.size);
            if let Some(position) = window.mouse_position(offset, follower.size, false) {
                if position != follower.position
                    && unsafe { PostMessageW(window.hwnd, WM_MOUSEMOVE, MK_LBUTTON as WPARAM, position) } != 0
                {
                    follower.position = position;
                }
            }
            true
        });
        if press.followers.is_empty() {
            self.release();
        }
    }

    fn finish_press(&mut self, point: POINT) {
        if self.timer != 0 {
            return;
        }
        self.drag(point);
        let Some(press) = &self.pressed else { return; };
        let remaining = MIN_CLICK_DURATION.saturating_sub(press.started.elapsed());
        if !remaining.is_zero() {
            self.timer = unsafe { SetTimer(null_mut(), 0, remaining.as_millis() as u32, None) };
        }
        if self.timer == 0 {
            self.release();
        }
    }

    fn scroll(&self, source: usize, size: (i32, i32), point: POINT, message: u32, mouse_data: u32) {
        if !self.can_trigger(source) {
            return;
        }
        let mut wheel = mouse_data & 0xffff_0000;
        unsafe {
            if GetAsyncKeyState(VK_SHIFT.into()) < 0 { wheel |= MK_SHIFT; }
            if GetAsyncKeyState(VK_CONTROL.into()) < 0 { wheel |= MK_CONTROL; }
        }
        for (index, window) in self.windows.iter().enumerate() {
            if index == source {
                continue;
            }
            let Some(target_size) = window.matching_client_size(size) else { continue; };
            let offset = map_client_point(point, size, target_size);
            let Some(position) = window.mouse_position(offset, target_size, true) else { continue; };
            let held = self.timer == 0 && self.pressed.as_ref().is_some_and(|press| {
                press.followers.iter().any(|follower| follower.index == index)
            });
            let state = if held { wheel | MK_LBUTTON } else { wheel };
            unsafe { PostMessageW(window.hwnd, message, state as WPARAM, position) };
        }
    }

    fn release(&mut self) {
        if self.timer != 0 {
            unsafe { KillTimer(null_mut(), self.timer) };
            self.timer = 0;
        }
        if let Some(press) = self.pressed.take() {
            for follower in press.followers {
                Self::release_window(&self.windows[follower.index], follower.position);
            }
        }
    }

    fn release_window(window: &Window, position: LPARAM) {
        if window.is_current() {
            unsafe {
                PostMessageW(window.hwnd, WM_LBUTTONUP, 0, position);
                PostMessageW(window.hwnd, WM_CAPTURECHANGED, 0, 0);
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
                        listener.handle(message as u32, mouse.pt, mouse.mouseData);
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
            let _ = ready.send(Err(format!("无法监听鼠标：{}", io::Error::last_os_error())));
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
        fn new((width, height): (i32, i32)) -> Self {
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE, windows_sys::w!("STATIC"), windows_sys::w!("Mouse sync test"),
                    WS_POPUP | WS_VISIBLE, -25000, -25000, width, height,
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

        fn take_message_with_state(&self, id: u32) -> Option<(WPARAM, LPARAM)> {
            let mut message: MSG = unsafe { zeroed() };
            (unsafe { PeekMessageW(&mut message, self.0, id, id, PM_REMOVE) } != 0)
                .then_some((message.wParam, message.lParam))
        }

        fn take_message(&self, id: u32) -> Option<LPARAM> {
            self.take_message_with_state(id).map(|(_, position)| position)
        }

        fn screen_position(&self, mut offset: POINT) -> POINT {
            assert_ne!(unsafe { ClientToScreen(self.0, &mut offset) }, 0);
            offset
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
        let [source, second, third, different] =
            [(240, 120), (240, 120), (240, 120), (260, 120)].map(TestWindow::new);
        let targets = [&source, &second, &third, &different].map(TestWindow::target);
        let windows = targets.iter().map(|target| Window::open(target).unwrap()).collect();
        let mut listener = Listener::new(windows, None);
        let click = POINT { x: 46, y: 23 };
        listener.press(0, (240, 120), click);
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
    fn mirrors_each_quarter_screen_window_to_all_three_others() {
        let dpi = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        assert!(!dpi.is_null());
        let sizes = [(943, 531), (944, 531), (943, 531), (944, 531)];
        let windows = sizes.map(TestWindow::new);
        let targets = windows.each_ref().map(TestWindow::target);
        let mut listener = Listener::new(
            targets.iter().map(|target| Window::open(target).unwrap()).collect(),
            None,
        );
        for (source, size) in sizes.into_iter().enumerate() {
            listener.press(source, size, POINT { x: size.0 - 1, y: size.1 - 1 });
            listener.release();
            for (index, window) in windows.iter().enumerate() {
                let (width, height) = sizes[index];
                let position = (index != source).then_some((((height - 1) << 16) | (width - 1)) as LPARAM);
                assert_eq!(window.take_message(WM_LBUTTONDOWN), position);
                assert_eq!(window.take_message(WM_LBUTTONUP), position);
            }
        }
        unsafe { SetThreadDpiAwarenessContext(dpi) };
    }

    #[test]
    fn only_the_primary_window_sends_clicks_in_primary_mode() {
        let dpi = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        assert!(!dpi.is_null());
        let [primary, second, third] = [(240, 120); 3].map(TestWindow::new);
        let targets = [&primary, &second, &third].map(TestWindow::target);
        let windows = targets.iter().map(|target| Window::open(target).unwrap()).collect();
        let mut listener = Listener::new(windows, Some(primary.0));
        let click = POINT { x: 46, y: 23 };
        for follower in [1, 2] {
            listener.press(follower, (240, 120), click);
            listener.scroll(follower, (240, 120), click, WM_MOUSEWHEEL, 120 << 16);
        }
        for window in [&primary, &second, &third] {
            assert_eq!(window.take_message(WM_LBUTTONDOWN), None);
            assert_eq!(window.take_message(WM_MOUSEWHEEL), None);
        }
        listener.press(0, (240, 120), click);
        listener.scroll(0, (240, 120), click, WM_MOUSEWHEEL, 120 << 16);
        listener.release();
        let position = (23 << 16) | 46;
        assert_eq!(primary.take_message(WM_LBUTTONDOWN), None);
        for follower in [&second, &third] {
            assert_eq!(follower.take_message(WM_LBUTTONDOWN), Some(position));
            assert_eq!(follower.take_message(WM_LBUTTONUP), Some(position));
            assert_eq!(follower.take_message_with_state(WM_MOUSEWHEEL).unwrap().0 >> 16, 120);
        }
        unsafe { SetThreadDpiAwarenessContext(dpi) };
    }

    #[test]
    fn holds_left_button_through_drag_and_releases_at_the_final_point() {
        let dpi = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        assert!(!dpi.is_null());
        let [source, follower] = [(240, 120), (241, 121)].map(TestWindow::new);
        let windows = [&source, &follower].map(TestWindow::target).iter()
            .map(|target| Window::open(target).unwrap()).collect();
        let mut listener = Listener::new(windows, None);
        let start = POINT { x: 46, y: 23 };
        listener.press(0, (240, 120), start);
        assert_eq!(follower.take_message(WM_MOUSEMOVE), Some((23 << 16) | 46));
        assert_eq!(follower.take_message_with_state(WM_LBUTTONDOWN), Some((MK_LBUTTON as WPARAM, (23 << 16) | 46)));
        listener.pressed.as_mut().unwrap().started -= Duration::from_millis(300);
        assert_eq!(follower.take_message(WM_LBUTTONUP), None);

        listener.handle(WM_MOUSEMOVE, source.screen_position(POINT { x: 150, y: 75 }), 0);
        assert_eq!(follower.take_message_with_state(WM_MOUSEMOVE), Some((MK_LBUTTON as WPARAM, (76 << 16) | 151)));
        assert_eq!(follower.take_message(WM_LBUTTONUP), None);
        let end = source.screen_position(POINT { x: 265, y: 140 });
        listener.handle(WM_LBUTTONUP, end, 0);
        let end_position = (141 << 16) | 266;
        assert_eq!(follower.take_message_with_state(WM_MOUSEMOVE), Some((MK_LBUTTON as WPARAM, end_position)));
        assert_eq!(follower.take_message(WM_LBUTTONUP), Some(end_position));
        assert_eq!(follower.take_message(WM_LBUTTONUP), None);
        unsafe { SetThreadDpiAwarenessContext(dpi) };
    }

    #[test]
    fn preserves_wheel_direction_and_follower_screen_coordinates() {
        let dpi = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        assert!(!dpi.is_null());
        let [source, follower, different] = [(240, 120), (241, 121), (260, 120)].map(TestWindow::new);
        let windows = [&source, &follower, &different].map(TestWindow::target).iter()
            .map(|target| Window::open(target).unwrap()).collect();
        let listener = Listener::new(windows, None);
        assert_ne!(unsafe { SetWindowPos(follower.0, null_mut(), -25800, -25600, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) }, 0);
        let point = POINT { x: 146, y: 83 };
        let expected = follower.screen_position(POINT { x: 147, y: 84 });
        for (message, delta) in [(WM_MOUSEWHEEL, -120i16), (WM_MOUSEWHEEL, 120), (WM_MOUSEHWHEEL, -120)] {
            listener.scroll(0, (240, 120), point, message, u32::from(delta as u16) << 16);
            let (state, position) = follower.take_message_with_state(message).unwrap();
            assert_eq!((state >> 16) as i16, delta);
            assert_eq!(position as i16 as i32, expected.x);
            assert_eq!((position >> 16) as i16 as i32, expected.y);
            assert_eq!(source.take_message(message), None);
            assert_eq!(different.take_message(message), None);
        }
        unsafe { SetThreadDpiAwarenessContext(dpi) };
    }
}
