//! Listing and gently de-prioritising other processes. Only priority and Windows'
//! "efficiency mode" are touched; nothing is closed and nothing is read from them.

use serde::Serialize;
use std::collections::BTreeMap;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{
    GetPriorityClass, GetProcessTimes, OpenProcess, ProcessPowerThrottling, SetPriorityClass, SetProcessInformation,
    IDLE_PRIORITY_CLASS, PROCESS_CREATION_FLAGS, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_INFORMATION,
};

pub struct Proc {
    pub pid: u32,
    pub name: String,
}

pub fn list() -> Vec<Proc> {
    let mut out = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                out.push(Proc { pid: e.th32ProcessID, name: String::from_utf16_lossy(&e.szExeFile[..len]) });
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// True while a process with this id and exe name exists. Uses the process list, so no
/// handle is opened on the process.
pub fn is_alive(pid: u32, exe_name: &str) -> bool {
    list().iter().any(|p| p.pid == pid && p.name.eq_ignore_ascii_case(exe_name))
}

pub fn is_running(exe_name: &str) -> bool {
    list().iter().any(|p| p.name.eq_ignore_ascii_case(exe_name))
}

/// Full path of a process's exe, if we are allowed to ask.
pub fn image_path(pid: u32) -> Option<std::path::PathBuf> {
    use windows::Win32::System::Threading::{QueryFullProcessImageNameW, PROCESS_NAME_FORMAT};
    let h = Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    unsafe { QueryFullProcessImageNameW(h.0, PROCESS_NAME_FORMAT(0), windows::core::PWSTR(buf.as_mut_ptr()), &mut len) }
        .ok()?;
    Some(std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
}

/// Pids of processes called `exe_name` whose exe lives under `dir`. Roblox keeps a
/// background copy of the *stock* install in the tray; that one must not count as "our
/// game is still running".
pub fn running_under(exe_name: &str, dir: &std::path::Path) -> Vec<u32> {
    let dir = dir.to_string_lossy().to_lowercase();
    list()
        .iter()
        .filter(|p| p.name.eq_ignore_ascii_case(exe_name))
        .filter(|p| {
            image_path(p.pid).map(|path| path.to_string_lossy().to_lowercase().starts_with(&dir)).unwrap_or(false)
        })
        .map(|p| p.pid)
        .collect()
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn filetime_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

/// Creation time identifies a process across pid reuse.
fn created(h: HANDLE) -> u64 {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u).is_ok() {
            return filetime_u64(c);
        }
    }
    0
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUsage {
    pub name: String,
    pub memory_mb: u32,
    pub count: u32,
}

/// Processes Windows itself depends on, plus us and Roblox: never offered, never touched.
const PROTECTED: &[&str] = &[
    "system", "registry", "idle", "[system process]", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe",
    "services.exe", "lsass.exe", "svchost.exe", "dwm.exe", "explorer.exe", "fontdrvhost.exe", "sihost.exe",
    "ctfmon.exe", "audiodg.exe", "conhost.exe", "taskhostw.exe", "runtimebroker.exe", "searchhost.exe",
    "startmenuexperiencehost.exe", "shellexperiencehost.exe", "textinputhost.exe", "securityhealthservice.exe",
    "msmpeng.exe", "memory compression", "robloxplayerbeta.exe", "robloxcrashhandler.exe", "featherstrap.exe",
];

pub fn is_protected(name: &str) -> bool {
    let lower = name.to_lowercase();
    // Macro tools hook the keyboard and mouse system-wide: slowing or freezing one makes
    // every key press wait on it.
    PROTECTED.contains(&lower.as_str()) || lower.starts_with("autohotkey")
}

/// Running apps grouped by exe name, biggest memory first.
pub fn usage() -> Vec<AppUsage> {
    let mut by_name: BTreeMap<String, (u64, u32)> = BTreeMap::new();
    for p in list() {
        if p.pid == 0 || is_protected(&p.name) {
            continue;
        }
        let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, p.pid) }) else { continue };
        let h = Handle(h);
        let mut mc = PROCESS_MEMORY_COUNTERS::default();
        let ok = unsafe { K32GetProcessMemoryInfo(h.0, &mut mc, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32) };
        if !ok.as_bool() {
            continue;
        }
        let e = by_name.entry(p.name).or_insert((0, 0));
        e.0 += mc.WorkingSetSize as u64;
        e.1 += 1;
    }
    let mut v: Vec<AppUsage> = by_name
        .into_iter()
        .map(|(name, (bytes, count))| AppUsage { name, memory_mb: (bytes / (1024 * 1024)) as u32, count })
        .filter(|a| a.memory_mb >= 20)
        .collect();
    v.sort_by(|a, b| b.memory_mb.cmp(&a.memory_mb));
    v
}

pub struct Throttled {
    pub pid: u32,
    pub created: u64,
    pub previous_priority: u32,
}

fn set_throttle(h: HANDLE, on: bool) {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
        StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
    };
    unsafe {
        let _ = SetProcessInformation(
            h,
            ProcessPowerThrottling,
            &state as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

/// Puts every process with one of these exe names into efficiency mode at idle priority.
pub fn throttle(names: &[String]) -> Vec<Throttled> {
    let mut done = Vec::new();
    let me = std::process::id();
    for p in list() {
        if p.pid == me || is_protected(&p.name) || !names.iter().any(|n| n.eq_ignore_ascii_case(&p.name)) {
            continue;
        }
        let Ok(h) = (unsafe { OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, false, p.pid) })
        else {
            continue;
        };
        let h = Handle(h);
        let previous = unsafe { GetPriorityClass(h.0) };
        if previous == 0 {
            continue;
        }
        set_throttle(h.0, true);
        unsafe {
            let _ = SetPriorityClass(h.0, IDLE_PRIORITY_CLASS);
        }
        done.push(Throttled { pid: p.pid, created: created(h.0), previous_priority: previous });
    }
    done
}

/// Undoes `throttle` for one process, if it is still the same process.
pub fn unthrottle(pid: u32, created_at: u64, previous_priority: u32) {
    let Ok(h) = (unsafe { OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return;
    };
    let h = Handle(h);
    if created(h.0) != created_at {
        return;
    }
    set_throttle(h.0, false);
    unsafe {
        let _ = SetPriorityClass(h.0, PROCESS_CREATION_FLAGS(previous_priority));
    }
}

// ---------- pausing apps ----------
//
// A frozen app cannot touch its memory, so once its working set is trimmed it stays out
// of RAM until it is resumed. (Trimming alone was measured not to help: a running app
// pages straight back in.) Both calls are the ones Task Manager's "Suspend" uses.

#[link(name = "ntdll")]
extern "system" {
    fn NtSuspendProcess(process: HANDLE) -> i32;
    fn NtResumeProcess(process: HANDLE) -> i32;
}

const PROCESS_SUSPEND_RESUME: u32 = 0x0800;
const PROCESS_SET_QUOTA: u32 = 0x0100;
const PROCESS_QUERY_INFORMATION: u32 = 0x0400;

pub struct PauseTarget {
    pub pid: u32,
    pub created: u64,
    pub name: String,
}

/// Running processes with one of these exe names that are safe to freeze: never Windows'
/// own, never us, never anything running from `keep_dir` (our Roblox installs).
pub fn pause_targets(names: &[String], keep_dir: &std::path::Path) -> Vec<PauseTarget> {
    let keep = keep_dir.to_string_lossy().to_lowercase();
    let me = std::process::id();
    let mut out = Vec::new();
    for p in list() {
        if p.pid == 0 || p.pid == me || is_protected(&p.name) || !names.iter().any(|n| n.eq_ignore_ascii_case(&p.name)) {
            continue;
        }
        if image_path(p.pid).map(|path| path.to_string_lossy().to_lowercase().starts_with(&keep)).unwrap_or(false) {
            continue;
        }
        let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, p.pid) }) else { continue };
        let h = Handle(h);
        out.push(PauseTarget { pid: p.pid, created: created(h.0), name: p.name });
    }
    out
}

fn open_for_pause(pid: u32, created_at: u64) -> Option<Handle> {
    use windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS;
    let access = PROCESS_ACCESS_RIGHTS(PROCESS_SUSPEND_RESUME | PROCESS_SET_QUOTA | PROCESS_QUERY_INFORMATION);
    let h = Handle(unsafe { OpenProcess(access, false, pid) }.ok()?);
    // Creation time tells a reused pid apart from the process we meant.
    (created(h.0) == created_at).then_some(h)
}

/// Freezes one process and moves its memory out of RAM. Returns the MB it was holding,
/// or None if Windows refused.
pub fn pause(pid: u32, created_at: u64) -> Option<u64> {
    use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    let h = open_for_pause(pid, created_at)?;
    let mut mc = PROCESS_MEMORY_COUNTERS::default();
    let _ = unsafe { K32GetProcessMemoryInfo(h.0, &mut mc, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32) };
    if (unsafe { NtSuspendProcess(h.0) }) < 0 {
        return None;
    }
    unsafe {
        let _ = K32EmptyWorkingSet(h.0);
    }
    Some((mc.WorkingSetSize / (1024 * 1024)) as u64)
}

/// Undoes `pause` for one process, if it is still the same process.
pub fn resume(pid: u32, created_at: u64) -> bool {
    match open_for_pause(pid, created_at) {
        Some(h) => (unsafe { NtResumeProcess(h.0) }) >= 0,
        None => false,
    }
}

// ---------- closing the game on request ----------

/// Asks every visible top-level window of `pid` to close, the same as clicking its X.
pub fn close_windows(pid: u32) -> usize {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
    };
    struct Found {
        pid: u32,
        windows: Vec<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let found = &mut *(lparam.0 as *mut Found);
        let mut owner = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut owner));
        if owner == found.pid && IsWindowVisible(hwnd).as_bool() {
            found.windows.push(hwnd);
        }
        BOOL(1)
    }
    let mut found = Found { pid, windows: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut Found as isize));
        for hwnd in &found.windows {
            let _ = PostMessageW(Some(*hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    found.windows.len()
}

/// Ends a process we started, if it is still the one we mean. The handle is opened only
/// for this call.
pub fn terminate(pid: u32, exe_name: &str) -> bool {
    use windows::Win32::System::Threading::{TerminateProcess, PROCESS_TERMINATE};
    if !is_alive(pid, exe_name) {
        return false;
    }
    let Ok(h) = (unsafe { OpenProcess(PROCESS_TERMINATE, false, pid) }) else { return false };
    let h = Handle(h);
    unsafe { TerminateProcess(h.0, 0).is_ok() }
}

/// Physical memory Windows could hand out right now, in MB.
pub fn available_mb() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut mem = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe {
        if GlobalMemoryStatusEx(&mut mem).is_ok() {
            return mem.ullAvailPhys / (1024 * 1024);
        }
    }
    u64::MAX
}

/// Raises this process to High priority. The watcher draws the motion-blur picture the
/// player actually sees, so it must never be scheduled behind the game it is drawing.
pub fn raise_self() {
    use windows::Win32::System::Threading::{GetCurrentProcess, HIGH_PRIORITY_CLASS};
    unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);
    }
}

/// Priority class of a process (e.g. 0x80 = High), or 0 if it cannot be read.
pub fn priority_of(pid: u32) -> u32 {
    let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else { return 0 };
    let h = Handle(h);
    unsafe { GetPriorityClass(h.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_ourselves_and_protects_system() {
        let me = std::process::id();
        assert!(list().iter().any(|p| p.pid == me));
        assert!(is_protected("DWM.exe"));
        assert!(is_protected("RobloxPlayerBeta.exe"));
        assert!(!is_protected("chrome.exe"));
    }

    #[test]
    fn memory_and_paths_are_readable() {
        let mb = available_mb();
        assert!(mb > 0 && mb < 4_000_000);
        let me = image_path(std::process::id()).unwrap();
        assert!(me.is_file());
        // We are not running from the Roblox versions folder.
        assert!(running_under(&me.file_name().unwrap().to_string_lossy(), std::path::Path::new("C:\nowhere")).is_empty());
        assert!(!running_under(&me.file_name().unwrap().to_string_lossy(), me.parent().unwrap()).is_empty());
    }

    #[test]
    fn pause_never_targets_protected_processes_or_itself() {
        let me = image_path(std::process::id()).unwrap();
        let my_name = me.file_name().unwrap().to_string_lossy().to_string();
        let names = vec!["svchost.exe".to_string(), "explorer.exe".to_string(), "AutoHotkey64.exe".to_string(), my_name];
        assert!(pause_targets(&names, std::path::Path::new("C:\\nowhere")).is_empty());
        assert!(is_protected("AutoHotkey64.exe"));
    }

    #[test]
    fn pause_freezes_and_resume_thaws_a_child_process() {
        use std::os::windows::process::CommandExt;
        // A child that would exit by itself after ~2 s if it were allowed to run.
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/c", "ping -n 3 127.0.0.1 >nul"])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn()
            .unwrap();
        let pid = child.id();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let targets = pause_targets(&["cmd.exe".to_string()], std::path::Path::new("C:\\nowhere"));
        let t = targets.iter().find(|t| t.pid == pid).expect("child is a pause target");
        // A wrong creation time (a reused pid) is refused.
        assert!(pause(pid, t.created + 1).is_none());
        assert!(pause(pid, t.created).is_some());
        std::thread::sleep(std::time::Duration::from_millis(3500));
        assert!(child.try_wait().unwrap().is_none(), "a paused process must not finish");
        assert!(resume(pid, t.created));
        let status = child.wait().unwrap();
        assert!(status.success());
    }

    #[test]
    fn throttle_ignores_protected_names() {
        assert!(throttle(&["svchost.exe".to_string(), "explorer.exe".to_string()]).is_empty());
    }
}
