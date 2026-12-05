//! Numbers for the readout and the CSV log: frame pacing from capture timestamps, CPU and
//! GPU load from PDH counters, memory of the target process.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W,
    PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetSystemTimes, OpenProcess, SetThreadPriority, PROCESS_QUERY_LIMITED_INFORMATION,
    THREAD_PRIORITY_BELOW_NORMAL,
};

use crate::dump::trace;
use crate::win::now_ticks;

const TICKS_PER_SEC: i64 = 10_000_000;
/// Frame times kept for the 1 % low.
const HISTORY_TICKS: i64 = 10 * TICKS_PER_SEC;
/// A gap this long is the window being hidden or idle, not a slow frame.
const GAP_TICKS: i64 = TICKS_PER_SEC;
const MAX_FRAMES: usize = 8192;

#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct FrameStats {
    pub fps: f32,
    pub frame_ms: f32,
    pub low1_fps: f32,
}

/// Number of recent frame-time samples the sparkline keeps.
pub(crate) const GRAPH_SAMPLES: usize = 120;

/// A small ring buffer of the most recent frame-time samples (milliseconds) for the
/// in-panel sparkline. Oldest samples fall off once it is full; `ordered` reads them back
/// oldest-first so the graph scrolls left to right. Pure arithmetic, unit-tested.
#[derive(Clone)]
pub(crate) struct FrameGraph {
    samples: [f32; GRAPH_SAMPLES],
    len: usize,
    next: usize,
}

impl Default for FrameGraph {
    fn default() -> Self {
        Self { samples: [0.0; GRAPH_SAMPLES], len: 0, next: 0 }
    }
}

impl FrameGraph {
    /// Record one frame's duration in milliseconds. Non-finite or non-positive values and
    /// long idle gaps (over a quarter second: the window hidden or a pause, not a frame)
    /// are dropped so they do not swamp the graph's scale.
    pub(crate) fn push(&mut self, ms: f32) {
        if !(ms > 0.0 && ms < 250.0) {
            return;
        }
        self.samples[self.next] = ms;
        self.next = (self.next + 1) % GRAPH_SAMPLES;
        self.len = (self.len + 1).min(GRAPH_SAMPLES);
    }

    /// The samples oldest-first.
    pub(crate) fn ordered(&self) -> Vec<f32> {
        if self.len < GRAPH_SAMPLES {
            self.samples[..self.len].to_vec()
        } else {
            // Full: the oldest is at `next`, wrapping around.
            self.samples[self.next..].iter().chain(&self.samples[..self.next]).copied().collect()
        }
    }

    /// The largest sample currently held (0 when empty).
    pub(crate) fn max(&self) -> f32 {
        self.samples[..self.len].iter().copied().fold(0.0f32, f32::max)
    }
}

/// Timestamps (100 ns performance-counter ticks) of the frames the target window showed.
pub(crate) struct FrameClock {
    frames: Mutex<VecDeque<i64>>,
}

impl FrameClock {
    pub(crate) fn new() -> Self {
        Self { frames: Mutex::new(VecDeque::with_capacity(1024)) }
    }

    /// `stamp` is the capture's own time for the frame. It is used unless it is clearly
    /// not on the performance-counter clock, in which case the arrival time is used.
    pub(crate) fn push(&self, stamp: i64) {
        let now = now_ticks();
        let mut t = if (now - stamp).abs() < TICKS_PER_SEC { stamp } else { now };
        let mut frames = self.frames.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&last) = frames.back() {
            if t <= last {
                t = last + 1;
            }
        }
        if frames.len() >= MAX_FRAMES {
            frames.pop_front();
        }
        frames.push_back(t);
        while frames.front().is_some_and(|&first| t - first > HISTORY_TICKS) {
            frames.pop_front();
        }
    }

    pub(crate) fn snapshot(&self) -> FrameStats {
        let now = now_ticks();
        let times: Vec<i64> = {
            let frames = self.frames.lock().unwrap_or_else(|e| e.into_inner());
            frames.iter().copied().filter(|&t| now - t <= HISTORY_TICKS).collect()
        };
        let mut stats = FrameStats::default();

        // Rate over the last second.
        let recent = &times[times.partition_point(|&t| now - t > TICKS_PER_SEC)..];
        if let (Some(&first), Some(&last)) = (recent.first(), recent.last()) {
            // While frames keep coming, measure between the first and last one of the
            // second (steady); once they stop, fall back to a plain count so it decays to 0.
            stats.fps = if recent.len() >= 3 && now - last < TICKS_PER_SEC / 8 {
                (recent.len() - 1) as f32 * TICKS_PER_SEC as f32 / (last - first) as f32
            } else {
                recent.len() as f32
            };
        }
        if stats.fps > 0.0 {
            stats.frame_ms = 1000.0 / stats.fps;
        }

        // 1 % low: average rate of the slowest 1 % of frames in the last ten seconds.
        let mut gaps: Vec<i64> = times.windows(2).map(|w| w[1] - w[0]).filter(|&g| g < GAP_TICKS).collect();
        stats.low1_fps = if gaps.len() >= 20 {
            let worst = gaps.len().div_ceil(100);
            let split = gaps.len() - worst;
            gaps.select_nth_unstable(split);
            let sum: i64 = gaps[split..].iter().sum();
            worst as f32 * TICKS_PER_SEC as f32 / sum.max(1) as f32
        } else {
            stats.fps
        };
        stats
    }
}

/// Latest CPU / GPU / RAM samples, written by the sampler thread. NaN means "not available".
pub(crate) struct Samples {
    cpu: AtomicU32,
    gpu: AtomicU32,
    ram_mb: AtomicU32,
}

impl Samples {
    fn new() -> Self {
        let nan = f32::NAN.to_bits();
        Self { cpu: AtomicU32::new(nan), gpu: AtomicU32::new(nan), ram_mb: AtomicU32::new(nan) }
    }
    pub(crate) fn cpu(&self) -> f32 {
        f32::from_bits(self.cpu.load(Ordering::Relaxed))
    }
    pub(crate) fn gpu(&self) -> f32 {
        f32::from_bits(self.gpu.load(Ordering::Relaxed))
    }
    pub(crate) fn ram_mb(&self) -> f32 {
        f32::from_bits(self.ram_mb.load(Ordering::Relaxed))
    }
}

/// Background thread: once a second reads the counters and, if asked, appends the CSV line.
/// The counter reads can take several milliseconds, so they stay off the render thread.
pub(crate) struct Sampler {
    pub samples: Arc<Samples>,
    quit: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Sampler {
    pub(crate) fn start(pid: u32, clock: Arc<FrameClock>, log_path: Option<PathBuf>) -> Self {
        let samples = Arc::new(Samples::new());
        let (quit, wake) = mpsc::channel::<()>();
        let shared = samples.clone();
        let thread = std::thread::Builder::new()
            .name("fs-overlay-stats".into())
            .spawn(move || {
                unsafe {
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                }
                let mut counters = Counters::open(pid);
                let mut log = log_path.and_then(open_log);
                let start = Instant::now();
                let mut tick = 0u32;
                loop {
                    tick += 1;
                    let due = start + Duration::from_secs(tick as u64);
                    let wait = due.saturating_duration_since(Instant::now());
                    match wake.recv_timeout(wait) {
                        Err(RecvTimeoutError::Timeout) => {}
                        _ => break,
                    }
                    let began = Instant::now();
                    let (cpu, gpu, ram_mb, ram_source) = counters.sample();
                    shared.cpu.store(cpu.to_bits(), Ordering::Relaxed);
                    shared.gpu.store(gpu.to_bits(), Ordering::Relaxed);
                    shared.ram_mb.store(ram_mb.to_bits(), Ordering::Relaxed);
                    let frames = clock.snapshot();
                    trace!(
                        "sample: fps {:.1} frame {:.2} ms low {:.1} cpu {:.1} gpu {:.1} ram {:.0} MB from {} (read took {:.1} ms)",
                        frames.fps,
                        frames.frame_ms,
                        frames.low1_fps,
                        cpu,
                        gpu,
                        ram_mb,
                        ram_source,
                        began.elapsed().as_secs_f32() * 1000.0
                    );
                    if let Some(file) = log.as_mut() {
                        let unix_ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                        let zero_if_nan = |v: f32| if v.is_finite() { v } else { 0.0 };
                        let line = format!(
                            "{},{:.1},{:.2},{:.1},{:.1},{:.1},{:.0}\n",
                            unix_ms,
                            frames.fps,
                            frames.frame_ms,
                            frames.low1_fps,
                            zero_if_nan(cpu),
                            zero_if_nan(gpu),
                            zero_if_nan(ram_mb)
                        );
                        if file.write_all(line.as_bytes()).is_err() {
                            log = None;
                        }
                    }
                }
            })
            .ok();
        Self { samples, quit: Some(quit), thread }
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        drop(self.quit.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn open_log(path: PathBuf) -> Option<File> {
    let mut file = OpenOptions::new().create(true).append(true).open(&path).ok()?;
    if file.metadata().map(|m| m.len() == 0).unwrap_or(false) {
        file.write_all(b"unix_ms,fps,frame_ms,low1_fps,cpu_pct,gpu_pct,ram_mb\n").ok()?;
    }
    Some(file)
}

struct Counters {
    query: PDH_HQUERY,
    cpu: Option<PDH_HCOUNTER>,
    gpu_process: Option<PDH_HCOUNTER>,
    gpu_all: Option<PDH_HCOUNTER>,
    ram_private: Option<PDH_HCOUNTER>,
    pid: u32,
    /// Idle and total system times of the previous sample, for the CPU fallback.
    cpu_times: Option<(u64, u64)>,
}

impl Counters {
    fn open(pid: u32) -> Self {
        let mut me = Self {
            query: PDH_HQUERY::default(),
            cpu: None,
            gpu_process: None,
            gpu_all: None,
            ram_private: None,
            pid,
            cpu_times: system_times(),
        };
        unsafe {
            let mut query = PDH_HQUERY::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                trace!("PDH not available, using fallbacks");
                return me;
            }
            me.query = query;
            let add = |path: &str| {
                let mut counter = PDH_HCOUNTER::default();
                let status = PdhAddEnglishCounterW(query, &HSTRING::from(path), 0, &mut counter);
                (status == 0).then_some(counter)
            };
            // "% Processor Utility" is what Task Manager shows; older systems only have "% Processor Time".
            me.cpu = add(r"\Processor Information(_Total)\% Processor Utility")
                .or_else(|| add(r"\Processor(_Total)\% Processor Time"));
            me.gpu_process = add(&format!(r"\GPU Engine(pid_{pid}_*engtype_3D)\Utilization Percentage"));
            me.gpu_all = add(r"\GPU Engine(*engtype_3D)\Utilization Percentage");
            // Instances are named <image name>:<pid>. Needs no handle to the process.
            me.ram_private = add(&format!(r"\Process V2(*:{pid})\Working Set - Private"));
            // Rate counters need two readings; this is the first.
            PdhCollectQueryData(query);
        }
        me
    }

    /// (cpu %, gpu %, ram MB, where the ram figure came from); NaN where a value could not be read.
    fn sample(&mut self) -> (f32, f32, f32, &'static str) {
        let collected = !self.query.0.is_null() && unsafe { PdhCollectQueryData(self.query) } == 0;

        let mut cpu = f32::NAN;
        if let (true, Some(counter)) = (collected, self.cpu) {
            let mut value = PDH_FMT_COUNTERVALUE::default();
            if unsafe { PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, None, &mut value) } == 0 && value.CStatus <= 1 {
                cpu = unsafe { value.Anonymous.doubleValue } as f32;
            }
        }
        let fallback = self.cpu_fallback();
        if !cpu.is_finite() {
            cpu = fallback;
        }

        let mut gpu = f32::NAN;
        if collected {
            let own = self.gpu_process.and_then(sum_instances);
            gpu = own.or_else(|| self.gpu_all.and_then(sum_instances)).map_or(f32::NAN, |v| v as f32);
        }

        let (ram_mb, ram_source) = self.ram_mb(collected);
        (cpu.clamp(0.0, 100.0), gpu.clamp(0.0, 100.0), ram_mb, ram_source)
    }

    /// Whole-system CPU load from idle/kernel/user times since the previous call.
    fn cpu_fallback(&mut self) -> f32 {
        let now = system_times();
        let previous = std::mem::replace(&mut self.cpu_times, now);
        match (previous, now) {
            (Some((idle0, total0)), Some((idle1, total1))) if total1 > total0 => {
                let total = (total1 - total0) as f32;
                let idle = idle1.saturating_sub(idle0) as f32;
                (1.0 - idle / total) * 100.0
            }
            _ => f32::NAN,
        }
    }

    /// Memory of the target process: its private working set (what Task Manager shows)
    /// from a performance counter, which takes no handle to the process. Only on a system
    /// without that counter set: the working set, read through a handle that is opened and
    /// closed again within this call (once a second). Failing that: memory in use system-wide.
    fn ram_mb(&self, collected: bool) -> (f32, &'static str) {
        const MB: f32 = 1024.0 * 1024.0;
        if let Some(counter) = self.ram_private {
            // The counter exists on this system: never fall back to a handle, even for a
            // sample it has no value for.
            let bytes = if collected { sum_instances(counter).filter(|bytes| *bytes > 0.0) } else { None };
            return (bytes.map_or(f32::NAN, |bytes| bytes as f32 / MB), "counter");
        }
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, self.pid) {
                let mut counters = PROCESS_MEMORY_COUNTERS::default();
                let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
                let read = K32GetProcessMemoryInfo(process, &mut counters, size).as_bool();
                let _ = CloseHandle(process);
                if read {
                    return (counters.WorkingSetSize as f32 / MB, "brief handle");
                }
            }
            let mut status = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if GlobalMemoryStatusEx(&mut status).is_ok() {
                return (status.ullTotalPhys.saturating_sub(status.ullAvailPhys) as f32 / MB, "whole system");
            }
        }
        (f32::NAN, "none")
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe {
            if !self.query.0.is_null() {
                PdhCloseQuery(self.query);
            }
        }
    }
}

/// Sum of a wildcard counter over its instances; None when there are no instances.
fn sum_instances(counter: PDH_HCOUNTER) -> Option<f64> {
    const PDH_MORE_DATA: u32 = 0x8000_07D2;
    unsafe {
        let (mut size, mut count) = (0u32, 0u32);
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None) != PDH_MORE_DATA || size == 0 {
            return None;
        }
        // u64 storage keeps the items aligned; the names live in the same buffer.
        let mut buffer = vec![0u64; size as usize / 8 + 1];
        let items = buffer.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items)) != 0 || count == 0 {
            return None;
        }
        let mut sum = 0.0;
        for item in std::slice::from_raw_parts(items, count as usize) {
            if item.FmtValue.CStatus <= 1 {
                sum += item.FmtValue.Anonymous.doubleValue;
            }
        }
        Some(sum)
    }
}

/// (idle, kernel + user) system times in 100 ns units. Kernel time includes idle time.
fn system_times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let wide = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    Some((wide(idle), wide(kernel) + wide(user)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_starts_empty() {
        let g = FrameGraph::default();
        assert_eq!(g.max(), 0.0);
        assert!(g.ordered().is_empty());
    }

    #[test]
    fn graph_keeps_order_before_it_is_full() {
        let mut g = FrameGraph::default();
        for ms in [16.7, 17.0, 33.3, 16.6] {
            g.push(ms);
        }
        assert_eq!(g.ordered(), vec![16.7, 17.0, 33.3, 16.6]);
        assert!((g.max() - 33.3).abs() < 1e-4);
    }

    #[test]
    fn graph_drops_the_oldest_when_full_and_stays_in_order() {
        let mut g = FrameGraph::default();
        // Fill past capacity with a rising ramp; the first ones must fall off.
        for i in 0..(GRAPH_SAMPLES + 5) {
            g.push(1.0 + i as f32);
        }
        let ordered = g.ordered();
        assert_eq!(ordered.len(), GRAPH_SAMPLES);
        // Oldest kept sample is the 6th pushed (1.0 + 5), newest is the last pushed.
        assert!((ordered[0] - (1.0 + 5.0)).abs() < 1e-4, "oldest {}", ordered[0]);
        assert!((*ordered.last().unwrap() - (1.0 + (GRAPH_SAMPLES + 4) as f32)).abs() < 1e-4);
        // Still strictly increasing (order preserved through the wrap).
        assert!(ordered.windows(2).all(|w| w[1] > w[0]));
    }

    #[test]
    fn graph_ignores_non_frames() {
        let mut g = FrameGraph::default();
        g.push(f32::NAN);
        g.push(-1.0);
        g.push(0.0);
        g.push(5000.0); // a pause, not a frame
        assert!(g.ordered().is_empty());
        g.push(16.7);
        assert_eq!(g.ordered().len(), 1);
    }
}
