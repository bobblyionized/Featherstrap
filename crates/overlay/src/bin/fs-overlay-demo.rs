//! Manual test driver for the overlay.
//!
//! fs-overlay-demo --pid <pid> | --title <substring> [--blur <strength>] [--stats]
//!                 [--corner tl|tr|bl|br] [--log <csv>] [--seconds <n>] [--dump <png>]
//!
//! --dump saves the blurred output of one frame about two seconds in (and the stats
//! panel next to it as <png>.panel.png), so results can be checked without the screen.
//! --check <s>[,<s>...] prints, at those times, the overlay windows' styles and whether
//! the target is the foreground window.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fs_overlay::{Corner, EffectProfile, Options, PackInfo};
use windows::core::BOOL;
use windows::Win32::Foundation::{FILETIME, HANDLE, HWND, LPARAM};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetProcessId, GetProcessTimes};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, GWL_EXSTYLE,
};

fn usage() -> ! {
    eprintln!(
        "usage: fs-overlay-demo --pid <pid> | --title <substring> [--blur <strength>] [--stats] \
         [--corner tl|tr|bl|br] [--log <csv>] [--seconds <n>] [--dump <png>] [--check <s>[,<s>...]] \
         [--effect <json>] [--pack-state <path>] [--packs <json-file>] [--no-graph]"
    );
    std::process::exit(2);
}

struct Visit<'a>(&'a mut dyn FnMut(HWND, u32));

unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let visit = &mut *(lparam.0 as *mut Visit);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    (visit.0)(hwnd, pid);
    BOOL(1)
}

fn each_window(mut f: impl FnMut(HWND, u32)) {
    let mut visitor = Visit(&mut f);
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut visitor as *mut Visit as isize));
    }
}

fn pid_by_title(needle: &str) -> Option<u32> {
    let needle = needle.to_lowercase();
    let mut found = None;
    each_window(|hwnd, pid| unsafe {
        let mut text = [0u16; 256];
        let len = GetWindowTextW(hwnd, &mut text) as usize;
        let title = String::from_utf16_lossy(&text[..len]).to_lowercase();
        if found.is_none() && IsWindowVisible(hwnd).as_bool() && title.contains(&needle) && pid != GetCurrentProcessId() {
            found = Some(pid);
        }
    });
    found
}

fn check(target_pid: u32) {
    let me = unsafe { GetCurrentProcessId() };
    let foreground = unsafe { GetForegroundWindow() };
    let mut foreground_pid = 0u32;
    unsafe { GetWindowThreadProcessId(foreground, Some(&mut foreground_pid)) };
    println!("check: foreground window belongs to the target: {}", foreground_pid == target_pid);
    println!("check: foreground window belongs to the demo: {}", foreground_pid == me);
    // Every handle value this process could hold: is it a process handle on the target?
    let held = (4..0x4_0000usize).step_by(4).filter(|value| unsafe { GetProcessId(HANDLE(*value as *mut _)) } == target_pid).count();
    println!("check: handles this process holds on the target process: {held}");
    each_window(|hwnd, pid| unsafe {
        if pid != me {
            return;
        }
        let mut class = [0u16; 128];
        let len = GetClassNameW(hwnd, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..len]);
        if !class.starts_with("Featherstrap") {
            return;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let mut rect = Default::default();
        let _ = GetWindowRect(hwnd, &mut rect);
        println!(
            "check: {class} visible={} rect=({},{})-({},{}) exstyle=0x{ex:08x} transparent={} layered={} topmost={} noactivate={} toolwindow={} noredirection={}",
            IsWindowVisible(hwnd).as_bool(),
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            ex & 0x20 != 0,
            ex & 0x80000 != 0,
            ex & 0x8 != 0,
            ex & 0x0800_0000 != 0,
            ex & 0x80 != 0,
            ex & 0x0020_0000 != 0,
        );
    });
}

/// CPU time (user + kernel) this process has used so far, in milliseconds.
fn cpu_ms() -> f64 {
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    unsafe {
        let _ = GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user);
    }
    let ticks = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    (ticks(kernel) + ticks(user)) as f64 / 10_000.0
}

#[link(name = "kernel32")]
extern "system" {
    fn QueryProcessCycleTime(process: HANDLE, cycles: *mut u64) -> i32;
}

/// CPU cycles this process has used so far.
fn cycles() -> u64 {
    let mut cycles = 0u64;
    unsafe {
        QueryProcessCycleTime(GetCurrentProcess(), &mut cycles);
    }
    cycles
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut pid, mut title) = (None::<u32>, None::<String>);
    let mut options = Options::default();
    let (mut seconds, mut dump, mut checks) = (None::<f64>, None::<PathBuf>, Vec::<f64>::new());
    while let Some(arg) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| usage());
        match arg.as_str() {
            "--pid" => pid = Some(value().parse().unwrap_or_else(|_| usage())),
            "--title" => title = Some(value()),
            "--blur" => {
                options.motion_blur = true;
                options.blur_strength = value().parse().unwrap_or_else(|_| usage());
            }
            "--stats" => options.stats = true,
            "--corner" => {
                options.corner = match value().as_str() {
                    "tl" => Corner::TopLeft,
                    "tr" => Corner::TopRight,
                    "bl" => Corner::BottomLeft,
                    "br" => Corner::BottomRight,
                    _ => usage(),
                }
            }
            "--log" => options.log_path = Some(PathBuf::from(value())),
            "--seconds" => seconds = Some(value().parse().unwrap_or_else(|_| usage())),
            "--dump" => dump = Some(PathBuf::from(value())),
            "--check" => checks = value().split(',').map(|s| s.parse().unwrap_or_else(|_| usage())).collect(),
            "--effect" => {
                options.effect = serde_json::from_str::<EffectProfile>(&value()).unwrap_or_else(|e| {
                    eprintln!("bad --effect json: {e}");
                    std::process::exit(2);
                })
            }
            "--pack-state" => options.pack_state_path = Some(PathBuf::from(value())),
            "--packs" => {
                let path = value();
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
                    eprintln!("cannot read --packs file {path}: {e}");
                    std::process::exit(2);
                });
                options.packs = serde_json::from_str::<Vec<PackInfo>>(&text).unwrap_or_else(|e| {
                    eprintln!("bad --packs json: {e}");
                    std::process::exit(2);
                });
            }
            "--no-graph" => options.show_graph = false,
            _ => usage(),
        }
    }
    let pid = match (pid, title) {
        (Some(pid), _) => pid,
        (None, Some(title)) => pid_by_title(&title).unwrap_or_else(|| {
            eprintln!("no visible window with \"{title}\" in its title");
            std::process::exit(1);
        }),
        _ => usage(),
    };

    if let Some(path) = dump {
        fs_overlay::debug::request_dump(path, Duration::from_secs(2));
    }
    let stop = Arc::new(AtomicBool::new(false));
    if let Some(seconds) = seconds {
        let stop = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(seconds.max(0.0)));
            stop.store(true, Ordering::Relaxed);
        });
    }
    for at in checks {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(at.max(0.0)));
            println!("check at {at} s:");
            check(pid);
        });
    }

    // Steady-state cost, without start-up: CPU time used between second 3 and second 8.
    // (The OS books CPU time by sampling at timer ticks, which misses most of many short
    // wake-ups; the cycle counter does not, so both are printed.)
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(3));
        let (before, cycles_before) = (cpu_ms(), cycles());
        let (clock, tsc) = (std::time::Instant::now(), unsafe { core::arch::x86_64::_rdtsc() });
        std::thread::sleep(Duration::from_secs(5));
        let tsc_per_ms = (unsafe { core::arch::x86_64::_rdtsc() } - tsc) as f64 / clock.elapsed().as_secs_f64() / 1000.0;
        println!(
            "demo CPU between 3 s and 8 s: {:.1} ms per second by OS accounting, {:.1} ms per second by cycle count",
            (cpu_ms() - before) / 5.0,
            (cycles() - cycles_before) as f64 / tsc_per_ms / 5.0
        );
    });

    println!("overlay on process {pid}: {options:?}");
    let started = std::time::Instant::now();
    let result = fs_overlay::run(pid, options, stop);
    println!("demo process used {:.0} ms of CPU time in {:.1} s", cpu_ms(), started.elapsed().as_secs_f32());
    match result {
        Ok(()) => println!("run returned Ok after {:.1} s", started.elapsed().as_secs_f32()),
        Err(e) => {
            eprintln!("run failed after {:.1} s: {e:#}", started.elapsed().as_secs_f32());
            std::process::exit(1);
        }
    }
}
