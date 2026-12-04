//! Featherstrap overlay: stats readout and motion blur drawn over the Roblox window.
//! Nothing here touches the Roblox process. See docs/overlay.md for the contract.
//!
//! How it works, in one paragraph: the target window is captured from the outside with
//! Windows.Graphics.Capture. Each captured frame is blended with the previous output in a
//! single pixel-shader pass (how much is kept depends on the time between frames) and shown in a click-through, never-activated topmost window
//! that covers the target's client area. The stats readout is a second tiny click-through
//! window. No handle to the target process is kept: whether it is still there comes from
//! its window and the system's process list, its memory use from a performance counter.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

mod blur;
mod capture;
mod dump;
mod panel;
mod session;
mod stats;
mod trail;
mod win;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Debug)]
pub struct Options {
    /// Show the FPS / CPU / GPU / RAM readout.
    pub stats: bool,
    pub corner: Corner,
    /// Blend each frame with the previous ones (Minecraft-client style motion blur).
    pub motion_blur: bool,
    /// 0.0 (none) to 0.95 (very long trails). Share of the previous output kept per 1/60 s:
    /// the trail lasts the same time at any frame rate (at 60 fps this is the share kept
    /// each frame). The blur weakens below 45 fps and is off below 20 fps.
    pub blur_strength: f32,
    /// When set, append one CSV line per second: unix_ms,fps,frame_ms,low1_fps,cpu_pct,gpu_pct,ram_mb
    pub log_path: Option<PathBuf>,
}

/// Runs the overlay for the process `pid` on the calling thread. Blocks until the
/// process's window is gone or `stop` becomes true.
pub fn run(pid: u32, options: Options, stop: Arc<AtomicBool>) -> anyhow::Result<()> {
    session::run(pid, options, stop)
}

/// Test hooks. Not part of the stable API.
#[doc(hidden)]
pub mod debug {
    use std::path::PathBuf;
    use std::time::Duration;

    /// Ask the next `run` to save, `after` its first shown frame, the blurred output
    /// texture to `path` (PNG) and the stats panel to `path` with `.panel.png` appended.
    pub fn request_dump(path: PathBuf, after: Duration) {
        crate::dump::request(path, after);
    }
}
