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
mod effect;
mod hud;
mod packstate;
mod profile;
mod session;
mod stats;
mod trail;
mod win;

pub use profile::{EffectProfile, PackInfo, PackState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Debug)]
pub struct Options {
    /// Show the collapsible in-game panel (performance readout, frame-time graph, the
    /// motion-blur toggle and the pack list).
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
    /// The screen-effect profile to grade each frame with. Identity (the default) means no
    /// effect passes at all. Overridden live by `pack_state.json` when a path is given.
    pub effect: EffectProfile,
    /// The live-state file the watcher writes (`pack_state.json`). When set, the overlay
    /// polls it a few times a second and switches its effect and motion blur without a
    /// relaunch. None: use the `effect`, `motion_blur` and `blur_strength` passed here.
    pub pack_state_path: Option<PathBuf>,
    /// The packs the in-game panel offers; clicking one applies its effect and writes the
    /// choice back to `pack_state.json`. Empty: the panel shows no pack list.
    pub packs: Vec<PackInfo>,
    /// Draw the frame-time sparkline in the panel.
    pub show_graph: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            stats: false,
            corner: Corner::TopLeft,
            motion_blur: false,
            blur_strength: 0.0,
            log_path: None,
            effect: EffectProfile::identity(),
            pack_state_path: None,
            packs: Vec::new(),
            show_graph: true,
        }
    }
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
