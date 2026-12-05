//! Looking at the target window from the outside: finding it, its geometry, whether it is
//! the foreground window. Read-only user32 / dwmapi calls only.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::core::BOOL;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromWindow, DEVMODEW, ENUM_CURRENT_SETTINGS,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::ProcessStatus::K32EnumProcesses;
use windows::Win32::System::Threading::{
    GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY, THREAD_PRIORITY_ABOVE_NORMAL,
};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EnumWindows, GetClientRect, GetCursorInfo, GetForegroundWindow, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    IsZoomed, MsgWaitForMultipleObjectsEx, PeekMessageW, TranslateMessage, CURSORINFO, GWL_EXSTYLE,
    GWL_STYLE, GW_OWNER, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WM_QUIT, WS_CAPTION,
    WS_EX_TOOLWINDOW, WS_THICKFRAME,
};

/// Makes the calling thread per-monitor DPI aware for as long as it lives, so every
/// rectangle we read and every window we create is in physical pixels.
pub(crate) struct DpiScope(DPI_AWARENESS_CONTEXT);

impl DpiScope {
    pub(crate) fn enter() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for DpiScope {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

/// Windows Runtime on this thread (needed for the capture API).
pub(crate) struct RuntimeScope(bool);

impl RuntimeScope {
    pub(crate) fn enter() -> Self {
        // Fails with RPC_E_CHANGED_MODE on a thread that is already single-threaded COM;
        // the capture objects still work there, so carry on without owning the init.
        Self(unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for RuntimeScope {
    fn drop(&mut self) {
        if self.0 {
            unsafe { RoUninitialize() };
        }
    }
}

/// Raises the calling thread a notch while frames are being handled (a late blur frame is
/// a visibly skipped game frame, a late count is a wrong FPS number) and puts the old
/// priority back afterwards.
pub(crate) struct PriorityScope(Option<i32>);

impl PriorityScope {
    pub(crate) fn enter(raise: bool) -> Self {
        if !raise {
            return Self(None);
        }
        unsafe {
            let thread = GetCurrentThread();
            let old = GetThreadPriority(thread);
            let _ = SetThreadPriority(thread, THREAD_PRIORITY_ABOVE_NORMAL);
            Self(Some(old))
        }
    }
}

impl Drop for PriorityScope {
    fn drop(&mut self) {
        if let Some(old) = self.0 {
            // 0x7fffffff is THREAD_PRIORITY_ERROR_RETURN
            if old != 0x7fff_ffff {
                unsafe {
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY(old));
                }
            }
        }
    }
}

/// Is a process with this id running? Reads the system's list of process ids; no handle
/// to the process is ever opened (Roblox's anti-tamper is said to object to long-lived
/// handles on the game, so the overlay holds none).
pub(crate) fn process_exists(pid: u32) -> bool {
    let mut ids = vec![0u32; 4096];
    loop {
        let bytes = (ids.len() * 4) as u32;
        let mut used = 0u32;
        if !unsafe { K32EnumProcesses(ids.as_mut_ptr(), bytes, &mut used) }.as_bool() {
            return true; // cannot tell: do not give up on a process that may well be there
        }
        if used < bytes || ids.len() >= 1 << 18 {
            return ids[..(used / 4) as usize].contains(&pid);
        }
        ids = vec![0u32; ids.len() * 4];
    }
}

struct Search {
    pid: u32,
    best: HWND,
    best_area: i64,
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = &mut *(lparam.0 as *mut Search);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid != search.pid || !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    if GetWindow(hwnd, GW_OWNER).map(|owner| !owner.0.is_null()).unwrap_or(false) {
        return BOOL(1);
    }
    if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
        return BOOL(1);
    }
    let mut rect = RECT::default();
    // A minimized window has an empty client area: fall back to its window rectangle so a
    // game that starts minimized is still found.
    let (w, h) = if IsIconic(hwnd).as_bool() {
        (1, 1)
    } else if GetClientRect(hwnd, &mut rect).is_ok() {
        (rect.right - rect.left, rect.bottom - rect.top)
    } else {
        (0, 0)
    };
    if !IsIconic(hwnd).as_bool() && (w < 64 || h < 64) {
        return BOOL(1);
    }
    let area = w as i64 * h as i64;
    if area > search.best_area {
        search.best_area = area;
        search.best = hwnd;
    }
    BOOL(1)
}

/// The largest visible, unowned, non-tool top-level window of the process.
pub(crate) fn find_main_window(pid: u32) -> Option<HWND> {
    let mut search = Search { pid, best: HWND::default(), best_area: 0 };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut search as *mut Search as isize));
    }
    (!search.best.0.is_null()).then_some(search.best)
}

pub(crate) enum Wait {
    Found(HWND),
    Stopped,
    ProcessGone,
    TimedOut,
}

pub(crate) fn wait_for_window(pid: u32, limit: Duration, stop: &AtomicBool) -> Wait {
    let start = Instant::now();
    loop {
        if stop.load(Ordering::Relaxed) {
            return Wait::Stopped;
        }
        if let Some(hwnd) = find_main_window(pid) {
            return Wait::Found(hwnd);
        }
        if !process_exists(pid) {
            return Wait::ProcessGone;
        }
        if start.elapsed() >= limit {
            return Wait::TimedOut;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// Still the same window of the same process?
pub(crate) fn is_target(hwnd: HWND, pid: u32) -> bool {
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return false;
        }
        let mut owner = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut owner));
        owner == pid
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Geometry {
    /// Client area in screen pixels.
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Where the client area starts inside a captured frame (the capture covers the
    /// window's DWM frame bounds), and the size of those bounds.
    pub off_x: i32,
    pub off_y: i32,
    pub frame_w: i32,
    pub frame_h: i32,
    /// Foreground, visible, not minimized, non-empty: the overlay may show.
    pub active: bool,
    /// A framed window that is not maximized: Windows 11 rounds its bottom corners.
    pub rounded: bool,
    /// How far the DWM frame bounds sit inside the window rectangle (left, top, right,
    /// bottom). Changes when the window is maximized, restored or loses its frame.
    pub inset: [i32; 4],
}

/// The DWM frame bounds last read, and the window rectangle they were read for. Asking
/// DWM is by far the slowest of the per-frame window queries, and the answer can only
/// change when the window rectangle does.
#[derive(Default)]
pub(crate) struct BoundsCache {
    outer: RECT,
    bounds: Option<RECT>,
}

/// Test switch: show the overlay even when the target is not the foreground window, so the
/// manual tests can run without taking the keyboard away from whoever is at the PC.
fn any_foreground() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FS_OVERLAY_TEST_ANY_FOREGROUND").is_some())
}

pub(crate) fn geometry(hwnd: HWND, cache: &mut BoundsCache) -> Geometry {
    let mut g = Geometry::default();
    unsafe {
        if IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return g;
        }
        let mut client = RECT::default();
        let mut origin = POINT::default();
        if GetClientRect(hwnd, &mut client).is_err() || !ClientToScreen(hwnd, &mut origin).as_bool() {
            return g;
        }
        let mut outer = RECT::default();
        if GetWindowRect(hwnd, &mut outer).is_err() {
            return g;
        }
        let bounds = match cache.bounds {
            Some(bounds) if cache.outer == outer => bounds,
            _ => {
                let mut bounds = RECT::default();
                let read = DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    &mut bounds as *mut RECT as *mut _,
                    std::mem::size_of::<RECT>() as u32,
                );
                if read.is_err() {
                    bounds = outer;
                }
                cache.outer = outer;
                cache.bounds = Some(bounds);
                bounds
            }
        };
        g.inset = [bounds.left - outer.left, bounds.top - outer.top, outer.right - bounds.right, outer.bottom - bounds.bottom];
        g.x = origin.x;
        g.y = origin.y;
        g.w = client.right - client.left;
        g.h = client.bottom - client.top;
        g.off_x = origin.x - bounds.left;
        g.off_y = origin.y - bounds.top;
        g.frame_w = bounds.right - bounds.left;
        g.frame_h = bounds.bottom - bounds.top;
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        g.rounded = style & (WS_CAPTION.0 | WS_THICKFRAME.0) != 0 && !IsZoomed(hwnd).as_bool();
        g.active = g.w > 0 && g.h > 0 && (GetForegroundWindow() == hwnd || any_foreground());
    }
    g
}

/// Effective DPI of the monitor the window is on (96 = 100 %).
pub(crate) fn monitor_dpi(hwnd: HWND) -> u32 {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let (mut x, mut y) = (96u32, 96u32);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_ok() && x >= 48 {
            x
        } else {
            96
        }
    }
}

/// Refresh rate of the monitor the window is on, in Hz (60 when it cannot be read).
pub(crate) fn monitor_refresh_hz(hwnd: HWND) -> f32 {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(monitor, &mut info as *mut MONITORINFOEXW as *mut _).as_bool() {
            return 60.0;
        }
        let mut mode = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
        let device = windows::core::PCWSTR(info.szDevice.as_ptr());
        // 0 and 1 mean "the hardware default", which tells us nothing.
        if EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut mode).as_bool() && mode.dmDisplayFrequency > 1 {
            mode.dmDisplayFrequency as f32
        } else {
            60.0
        }
    }
}

/// Best-effort: does the foreground program appear to be holding the mouse (first-person
/// mouse lock), so a click will not reach the panel? Roblox hides the system cursor while
/// the camera has the mouse; a hidden cursor is the signal. Not exact (a video player can
/// hide it too), so it only drives a hint, never a behaviour.
pub(crate) fn mouse_locked() -> bool {
    const CURSOR_SHOWING: u32 = 0x0000_0001;
    unsafe {
        let mut info = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        if GetCursorInfo(&mut info).is_ok() {
            info.flags.0 & CURSOR_SHOWING == 0
        } else {
            false
        }
    }
}

/// Now, in 100 ns units of the performance counter: the clock capture frames are stamped with.
pub(crate) fn now_ticks() -> i64 {
    static FREQ: OnceLock<i64> = OnceLock::new();
    let freq = *FREQ.get_or_init(|| {
        let mut f = 0i64;
        unsafe {
            let _ = QueryPerformanceFrequency(&mut f);
        }
        f.max(1)
    });
    let mut count = 0i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
    }
    if freq == 10_000_000 {
        count
    } else {
        (count as i128 * 10_000_000 / freq as i128) as i64
    }
}

/// Sleeps until `event` is set, a window message arrives or `timeout_ms` passes, then
/// dispatches every pending message of this thread. Returns false after WM_QUIT.
pub(crate) fn wait_and_pump(event: Option<HANDLE>, timeout_ms: u32) -> bool {
    unsafe {
        let handles = [event.unwrap_or_default()];
        let list = if event.is_some() { Some(&handles[..]) } else { None };
        MsgWaitForMultipleObjectsEx(list, timeout_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return false;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}
