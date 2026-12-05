//! The run loop: wait for the window, follow it, rebuild after a lost graphics device, and
//! drive the live look (motion blur + screen effect) and the in-game panel.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::System::Threading::CreateEventW;

use crate::blur::{BlurOverlay, Drawn, Gfx};
use crate::capture::{Capture, Frame};
use crate::dump::trace;
use crate::hud::{Hud, HudEvent, HudState, PackChip, Values};
use crate::packstate::{self, PackWatcher};
use crate::profile::{EffectProfile, PackState};
use crate::stats::{FrameClock, FrameGraph, Sampler};
use crate::trail::{Trail, FADE_OUT_FPS};
use crate::win::{self, Wait};
use crate::{Corner, Options};

/// How long to wait for the process to show its window.
const WINDOW_WAIT: Duration = Duration::from_secs(90);
/// After the window closed: how long to look for a replacement before calling it done.
const REPLACEMENT_WAIT: Duration = Duration::from_secs(2);
/// With no new frame for this long the game has stopped presenting: finish the trails.
const FADE_AFTER: Duration = Duration::from_millis(100);
/// Readout refresh.
const PANEL_PERIOD: Duration = Duration::from_millis(250);
/// How long the crossfade between two packs' effects takes.
const CROSSFADE: Duration = Duration::from_millis(200);
/// The blur is fully faded out below FADE_OUT_FPS. When the game stays this close to that
/// rate for PARK_AFTER, the overlay window is taken away altogether (it would only cost
/// the game frames it badly needs), and comes back once the rate is clearly above it again.
/// Only while a screen effect is NOT in use: an effect must keep drawing at any frame rate.
const PARK_BELOW_FPS: f32 = FADE_OUT_FPS + 1.0;
const UNPARK_ABOVE_FPS: f32 = FADE_OUT_FPS + 6.0;
/// Capture buffers while drawing: one is held as "the frame on screen", one can be in
/// flight, and one is spare so a late wake-up does not drop a frame.
const DRAW_BUFFERS: i32 = 3;
/// Capture buffers while only counting. They are a few pixels each, and an uncapped game
/// delivers a frame every few milliseconds, so there are plenty.
const COUNT_BUFFERS: i32 = 16;
/// Above this rate, counted frames are collected in batches instead of one wake-up each.
const BATCH_ABOVE_FPS: f32 = 90.0;
const PARK_AFTER: Duration = Duration::from_secs(2);
const UNPARK_AFTER: Duration = Duration::from_secs(1);
/// Below this the blend is invisible: treat blur as off and put no window over the game.
const MIN_STRENGTH: f32 = 0.005;

struct Settings {
    stats: bool,
    corner: Corner,
    show_graph: bool,
    log_path: Option<PathBuf>,
    effect: EffectProfile,
    pack_state_path: Option<PathBuf>,
    packs: Vec<crate::profile::PackInfo>,
    /// Initial motion-blur state and strength (live-adjustable afterwards).
    motion_blur: bool,
    blur_strength: f32,
}

/// The live look, changed by `pack_state.json` and the in-game panel without a relaunch.
struct Look {
    blur_on: bool,
    strength: f32,
    current_pack: String,
    /// Effect crossfade: the picture is graded with `from` blended toward `to`.
    from: EffectProfile,
    to: EffectProfile,
    fade_start: Instant,
}

impl Look {
    fn new(blur_on: bool, strength: f32, pack: String, effect: EffectProfile) -> Self {
        Self { blur_on, strength, current_pack: pack, from: effect, to: effect, fade_start: Instant::now() - CROSSFADE }
    }

    /// The effect to grade with right now (crossfaded).
    fn effect(&self, now: Instant) -> EffectProfile {
        let t = now.duration_since(self.fade_start).as_secs_f32() / CROSSFADE.as_secs_f32();
        if t >= 1.0 {
            self.to
        } else {
            self.from.lerp(&self.to, t)
        }
    }

    fn fading(&self, now: Instant) -> bool {
        now.duration_since(self.fade_start) < CROSSFADE
    }

    /// Start a crossfade to a new effect (no-op if it is already the target and settled).
    fn set_effect(&mut self, now: Instant, target: EffectProfile) {
        if target == self.to && !self.fading(now) {
            return;
        }
        self.from = self.effect(now);
        self.to = target;
        self.fade_start = now;
    }

    /// Blur contributes trails right now (on, strong enough).
    fn blur_active(&self) -> bool {
        self.blur_on && self.strength >= MIN_STRENGTH
    }
}

enum End {
    Stopped,
    TargetGone,
    DeviceLost,
}

pub(crate) fn run(pid: u32, options: Options, stop: Arc<AtomicBool>) -> Result<()> {
    let strength = if options.blur_strength.is_finite() { options.blur_strength.clamp(0.0, 0.95) } else { 0.0 };
    let settings = Settings {
        stats: options.stats,
        corner: options.corner,
        show_graph: options.show_graph,
        log_path: options.log_path,
        effect: options.effect,
        pack_state_path: options.pack_state_path,
        packs: options.packs,
        motion_blur: options.motion_blur,
        blur_strength: strength,
    };

    let _dpi = win::DpiScope::enter();
    let _runtime = win::RuntimeScope::enter();
    // Raise the thread whenever it does real per-frame work.
    let busy = settings.stats
        || settings.log_path.is_some()
        || (settings.motion_blur && strength >= MIN_STRENGTH)
        || !settings.effect.is_identity()
        || settings.pack_state_path.is_some();
    let _priority = win::PriorityScope::enter(busy);

    let mut first = true;
    let mut failures = 0u32;
    loop {
        let hwnd = match win::wait_for_window(pid, if first { WINDOW_WAIT } else { REPLACEMENT_WAIT }, &stop) {
            Wait::Found(hwnd) => hwnd,
            Wait::Stopped | Wait::ProcessGone => return Ok(()),
            Wait::TimedOut if first => bail!("process {pid} did not show a window within {} s", WINDOW_WAIT.as_secs()),
            Wait::TimedOut => return Ok(()),
        };
        first = false;
        trace!("following window {:?} of process {pid}", hwnd.0);

        let started = Instant::now();
        let problem = match follow(hwnd, pid, &settings, &stop) {
            Ok(End::Stopped) => return Ok(()),
            Ok(End::TargetGone) => continue,
            Ok(End::DeviceLost) => anyhow!("the graphics device was lost"),
            // Setup can fail simply because the window closed under us.
            Err(_) if !win::is_target(hwnd, pid) => continue,
            Err(e) => e,
        };
        trace!("session ended: {problem:#}");
        if started.elapsed() > Duration::from_secs(30) {
            failures = 0;
        }
        failures += 1;
        if failures >= 5 {
            return Err(problem.context("the overlay could not be kept running"));
        }
        for _ in 0..5 {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

struct Event(HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// The capture pool size used while frames are only counted: the window's top-left corner,
/// reaching CORNER_REACH pixels into the client area. None while the window is minimized.
fn corner(geo: &win::Geometry) -> Option<SizeInt32> {
    const CORNER_REACH: i32 = 16;
    (geo.w > 0 && geo.h > 0).then(|| SizeInt32 {
        Width: (geo.off_x.max(0) + CORNER_REACH).min(geo.frame_w.max(1)),
        Height: (geo.off_y.max(0) + CORNER_REACH).min(geo.frame_h.max(1)),
    })
}

/// Writes the current look back to `pack_state.json` (so the watcher and a later launch see
/// the choice the player made in game). The target effect is written, not the mid-crossfade one.
fn persist(settings: &Settings, look: &Look) {
    let Some(path) = settings.pack_state_path.as_ref() else { return };
    let state = PackState {
        pack: look.current_pack.clone(),
        motion_blur: look.blur_on,
        blur_strength: look.strength,
        effect: look.to,
    };
    packstate::write(path, &state);
}

/// One session on one window with one graphics device.
fn follow(hwnd: HWND, pid: u32, settings: &Settings, stop: &AtomicBool) -> Result<End> {
    let setup_started = Instant::now();
    let want_numbers = settings.stats || settings.log_path.is_some();
    // The compositor (blur + effect) is needed whenever blur or any screen effect is, or
    // could become, in use. When only counting frames for the readout, none is created.
    let want_compositor = (settings.motion_blur && settings.blur_strength >= MIN_STRENGTH)
        || !settings.effect.is_identity()
        || settings.pack_state_path.is_some();
    let clock = Arc::new(FrameClock::new());

    let mut look = Look::new(
        settings.motion_blur,
        settings.blur_strength,
        String::new(),
        settings.effect,
    );

    // Declaration order is drop order in reverse: the windows go first, then the capture,
    // then the device, the event last.
    let frame_event = Event(unsafe { CreateEventW(None, false, false, None) }?);
    let arrived = Arc::new(AtomicI64::new(0));
    let gfx = if want_compositor || want_numbers { Some(Gfx::new()?) } else { None };
    let mut bounds_cache = win::BoundsCache::default();
    let will_draw = |look: &Look, now: Instant| look.blur_active() || !look.effect(now).is_identity();
    // Counting alone starts with the small pool; drawing needs the whole window.
    let first_size = if (want_compositor && will_draw(&look, Instant::now())) || std::env::var_os("FS_OVERLAY_WHOLE_WINDOW_POOL").is_some() {
        None
    } else {
        corner(&win::geometry(hwnd, &mut bounds_cache))
    };
    let start_capture = |gfx: &Gfx, size: Option<SizeInt32>| {
        let buffers = if size.is_some() { COUNT_BUFFERS } else { DRAW_BUFFERS };
        Capture::start(&gfx.winrt, hwnd, frame_event.0, arrived.clone(), buffers, size)
    };
    let mut capture = match &gfx {
        Some(gfx) => Some(start_capture(gfx, first_size)?),
        None => None,
    };

    let mut compositor = match (&gfx, want_compositor) {
        (Some(gfx), true) => Some(BlurOverlay::new(gfx)?),
        _ => None,
    };
    let mut hud = if settings.stats {
        let chips: Vec<PackChip> =
            settings.packs.iter().map(|p| PackChip { id: p.id.clone(), name: p.name.clone(), cost: p.cost.clone() }).collect();
        Hud::new(settings.corner, chips, settings.show_graph).map_err(|e| trace!("no panel: {e:#}")).ok()
    } else {
        None
    };
    let sampler = want_numbers.then(|| Sampler::start(pid, clock.clone(), settings.log_path.clone()));
    let mut pack_watch = settings.pack_state_path.clone().map(PackWatcher::new);

    // The frame currently on screen. Kept so the trails can finish fading when the game
    // stops presenting (a loading screen, a paused menu).
    let mut held: Option<Frame> = None;
    trace!("set up in {:.0} ms", setup_started.elapsed().as_secs_f32() * 1000.0);

    // Test switch: keep the full strength at any frame rate (and never park).
    let fade_disabled = std::env::var_os("FS_OVERLAY_NO_FPS_FADE").is_some();
    let mut trail = Trail::new(look.strength, fade_disabled);
    let mut graph = FrameGraph::default();
    // Capture time of the newest frame seen, and of the picture drawn last (both on the
    // capture's clock, 100 ns units).
    let mut seen_at: Option<i64> = None;
    let mut drawn_at: Option<i64> = None;
    let mut fresh_at: Option<i64> = None;
    // When the game stops presenting, the last frame is re-blended until this moment.
    let mut fade_until = Instant::now();
    let mut last_draw = Instant::now();
    let mut last_fresh = Instant::now();
    // Blur window taken away because the game is too slow for it; and since when the
    // frame rate has been asking for the opposite state.
    let mut parked = false;
    let mut flip_since: Option<Instant> = None;

    let mut next_panel = Instant::now();
    let mut next_display_check = Instant::now();
    let (mut dpi, mut refresh_hz) = (96u32, 60.0f32);
    let mut mouse_locked = false;
    // The window frame layout the running capture was started with.
    let mut capture_inset: Option<[i32; 4]> = None;
    // Frames are only being counted: since when, how many frames came in that time, and
    // whether the small pool had to be given up.
    let mut counting_since: Option<Instant> = None;
    let mut counted = 0u32;
    let mut whole_window_pool = std::env::var_os("FS_OVERLAY_WHOLE_WINDOW_POOL").is_some();

    // Trace only.
    let (mut delay_sum, mut delay_max, mut delay_count) = (0i64, 0i64, 0u32);
    let (mut busy, mut busy_geo, mut turns, mut report) = (0i64, 0i64, 0u32, Instant::now());
    let (mut keep_sum, mut keep_count) = (0f32, 0u32);

    loop {
        let turn_start = win::now_ticks();
        if stop.load(Ordering::Relaxed) {
            return Ok(End::Stopped);
        }
        if !win::is_target(hwnd, pid) {
            return Ok(End::TargetGone);
        }
        let now = Instant::now();

        // --- Live state: file, then the user's panel actions (which also write the file). ---
        if let Some(state) = pack_watch.as_mut().and_then(|w| w.poll()) {
            apply_state(&mut look, &mut trail, state);
        }
        if let Some(hud) = hud.as_mut() {
            for ev in hud.take_events() {
                match ev {
                    HudEvent::ToggleBlur => {
                        look.blur_on = !look.blur_on;
                        trace!("panel: motion blur {}", if look.blur_on { "on" } else { "off" });
                    }
                    HudEvent::Pick(id) => {
                        if let Some(pack) = settings.packs.iter().find(|p| p.id == id) {
                            look.current_pack = id.clone();
                            look.set_effect(now, pack.effect);
                            trace!("panel: pack {id}");
                        }
                    }
                }
                persist(settings, &look);
            }
        }

        let geo = win::geometry(hwnd, &mut bounds_cache);
        busy_geo += win::now_ticks() - turn_start;
        let mut blur_appeared = false;

        let cur_effect = look.effect(now);
        let effect_active = !cur_effect.is_identity();
        let blur_active = look.blur_active();

        // A capture keeps the frame layout the window had when it started: after a
        // maximize, restore or fullscreen switch its picture is offset by the old border
        // widths. Start a new capture whenever that layout changes.
        if let (Some(gfx), true) = (gfx.as_ref(), capture.is_some() && geo.w > 0) {
            if capture_inset.is_some_and(|inset| inset != geo.inset) {
                trace!("window frame changed, restarting the capture");
                held = None;
                if let Some(c) = compositor.as_mut() {
                    c.forget_frames();
                }
                drop(capture.take());
                capture = Some(start_capture(gfx, None)?);
                counting_since = None;
            }
            capture_inset = Some(geo.inset);
        }

        // Grab frames when something will be drawn (blur trails or a screen effect); count
        // them otherwise.
        let take_full = compositor.is_some() && (effect_active || (blur_active && !parked));
        let mut fresh = false;
        let mut retired: Option<Frame> = None;
        let mut saw = |time: i64| {
            if want_numbers {
                clock.push(time);
            }
            if let Some(previous) = seen_at {
                let interval = (time - previous) as f32 / 10_000.0;
                trail.observe(interval);
                graph.push(interval);
            }
            seen_at = Some(time);
        };
        if let Some(capture) = capture.as_mut() {
            if take_full {
                while let Some(frame) = capture.next_frame() {
                    saw(frame.time);
                    retired = held.replace(frame).or(retired);
                    fresh = true;
                }
            } else {
                held = None;
                while let Some(time) = capture.next_time() {
                    saw(time);
                    fresh = true;
                    counted += 1;
                }
            }
        }

        // Too slow for blur, for a while: give the game the overlay's share of the GPU
        // back. Only when no effect is active (an effect must keep drawing at any rate).
        if let (true, Some(rate), true, false) = (compositor.is_some() && blur_active && !effect_active, trail.rate(), fresh, fade_disabled) {
            let wants_flip = if parked { rate > UNPARK_ABOVE_FPS } else { rate < PARK_BELOW_FPS };
            if !wants_flip {
                flip_since = None;
            } else if flip_since.get_or_insert_with(Instant::now).elapsed() >= if parked { UNPARK_AFTER } else { PARK_AFTER } {
                parked = !parked;
                flip_since = None;
                trace!("blur {} at {:.0} fps", if parked { "parked" } else { "back" }, rate);
            }
        } else if effect_active {
            parked = false;
        }

        let drawing = compositor.is_some() && (effect_active || (blur_active && !parked));
        if let (Some(capture), false) = (capture.as_mut(), drawing) {
            // Only counting: a small corner pool spares the system a whole-window copy.
            held = None;
            let since = *counting_since.get_or_insert_with(|| {
                counted = 0;
                Instant::now()
            });
            if !whole_window_pool && counted == 0 && geo.w > 0 && since.elapsed() >= Duration::from_secs(3) {
                trace!("no frames from the small pool, capturing the whole window");
                whole_window_pool = true;
            }
            let wanted = if whole_window_pool {
                (geo.w > 0).then_some((SizeInt32 { Width: geo.frame_w, Height: geo.frame_h }, DRAW_BUFFERS))
            } else {
                corner(&geo).map(|size| (size, COUNT_BUFFERS))
            };
            if wanted.is_some_and(|(size, buffers)| capture.fit(size, buffers)) {
                trace!("capture pool now {:?}", wanted);
                if let Some(c) = compositor.as_mut() {
                    c.forget_frames();
                }
            }
        } else {
            counting_since = None;
        }

        if let (Some(capture), Some(comp)) = (capture.as_mut(), compositor.as_mut()) {
            if !drawing || !geo.active {
                comp.hide();
                fade_until = Instant::now();
            } else if held.as_ref().is_some_and(|frame| frame.texture_size.Width < frame.content.Width || frame.texture_size.Height < frame.content.Height) {
                // A small frame from counting or a parked blur: ask for whole ones.
                if let Some(frame) = held.take() {
                    if capture.fit(frame.content, DRAW_BUFFERS) {
                        comp.forget_frames();
                    }
                }
            } else if let Some(frame) = held.as_ref() {
                // Finishing the trails once the game has clearly stopped presenting (only
                // when blur is on; without it the last frame simply stays on screen).
                let finish_fade = blur_active
                    && !fresh
                    && Instant::now() < fade_until
                    && last_fresh.elapsed() >= FADE_AFTER
                    && last_draw.elapsed() >= Duration::from_millis(15);
                if fresh || finish_fade {
                    let dt_ms = match (fresh, drawn_at) {
                        (true, Some(previous)) => (frame.time - previous) as f32 / 10_000.0,
                        (true, None) => 0.0,
                        (false, _) => last_draw.elapsed().as_secs_f32() * 1000.0,
                    };
                    let frame_gap_ms = match (fresh, fresh_at) {
                        (true, Some(previous)) => Some((frame.time - previous) as f32 / 10_000.0),
                        _ => None,
                    };
                    let blend = trail.blend(dt_ms, frame_gap_ms);
                    drawn_at = if fresh { Some(frame.time) } else { drawn_at.map(|at| at + (dt_ms * 10_000.0) as i64) };
                    if fresh {
                        fresh_at = Some(frame.time);
                    }
                    last_draw = Instant::now();
                    if fresh && blur_active {
                        last_fresh = last_draw;
                        fade_until = last_draw + Duration::from_secs_f32(trail.settle_ms() / 1000.0);
                    } else if fresh {
                        last_fresh = last_draw;
                    }
                    if !comp.starting() && blur_active {
                        keep_sum += blend.keep;
                        keep_count += 1;
                        if let Some(gap) = frame_gap_ms.filter(|gap| *gap > 45.0) {
                            trace!("long frame: {gap:.0} ms after the one before, drawn {dt_ms:.0} ms after the last picture, keep {:.3}", blend.keep);
                        }
                    }
                    match comp.draw(frame, &geo, blend, &cur_effect, blur_active)? {
                        Drawn::Ok { became_visible } => blur_appeared = became_visible,
                        Drawn::DeviceLost => return Ok(End::DeviceLost),
                    }
                    if fresh {
                        let delay = win::now_ticks() - arrived.load(Ordering::Relaxed);
                        delay_sum += delay;
                        delay_max = delay_max.max(delay);
                        delay_count += 1;
                    }
                }
                if fresh && capture.fit(frame.content, DRAW_BUFFERS) {
                    comp.forget_frames();
                }
            }
        }

        drop(retired);

        if let Some(hud) = hud.as_mut() {
            if geo.active {
                let values = if now >= next_panel {
                    next_panel = now + PANEL_PERIOD;
                    if now >= next_display_check {
                        next_display_check = now + Duration::from_secs(2);
                        dpi = win::monitor_dpi(hwnd);
                        refresh_hz = win::monitor_refresh_hz(hwnd);
                    }
                    mouse_locked = win::mouse_locked();
                    let frames = clock.snapshot();
                    let samples = sampler.as_ref().map(|s| &s.samples);
                    Some(Values {
                        fps: frames.fps,
                        fps_at_ceiling: (frames.fps - refresh_hz).abs() <= 1.5,
                        frame_ms: frames.frame_ms,
                        low1_fps: frames.low1_fps,
                        cpu: samples.map_or(f32::NAN, |s| s.cpu()),
                        gpu: samples.map_or(f32::NAN, |s| s.gpu()),
                        ram_mb: samples.map_or(f32::NAN, |s| s.ram_mb()),
                    })
                } else {
                    None
                };
                let state = HudState { blur_on: look.blur_on, current_pack: &look.current_pack, mouse_locked };
                hud.update(&geo, dpi, refresh_hz, values.as_ref(), &graph, state);
                if blur_appeared {
                    hud.raise();
                }
            } else {
                hud.hide();
            }
        }

        // Wake for every frame, and otherwise often enough to follow the window, hide
        // promptly on alt-tab, finish fades and animate the panel.
        let batches = !drawing && trail.rate().is_some_and(|rate| rate > BATCH_ABOVE_FPS);
        let panel_open = hud.is_some();
        let timeout = match compositor.is_some() {
            true if drawing && Instant::now() < fade_until && last_fresh.elapsed() + Duration::from_millis(30) >= FADE_AFTER => 10,
            _ if batches => 12,
            // With the panel up, wake ~60/s so the slide animation is smooth even when the
            // game is idle.
            _ if panel_open => 16,
            true => 30,
            false => 50,
        };
        if crate::dump::trace_on() {
            busy += win::now_ticks() - turn_start;
            turns += 1;
            if report.elapsed() >= Duration::from_secs(1) {
                trace!("loop: {} turns, busy {:.1} ms of which window queries {:.1} ms", turns, busy as f64 / 10_000.0, busy_geo as f64 / 10_000.0);
                if compositor.is_some() {
                    trace!(
                        "compose: {} frames, arrival-to-present avg {:.2} ms, max {:.2} ms; game at {:.1} fps, low-fps factor {:.2}, keep avg {:.3}{}{}",
                        delay_count,
                        delay_sum as f64 / delay_count.max(1) as f64 / 10_000.0,
                        delay_max as f64 / 10_000.0,
                        trail.rate().unwrap_or(0.0),
                        trail.fade(),
                        keep_sum / keep_count.max(1) as f32,
                        if parked { ", parked" } else { "" },
                        if effect_active { ", effect" } else { "" },
                    );
                }
                (busy, busy_geo, turns, report) = (0, 0, 0, Instant::now());
                (delay_sum, delay_max, delay_count, keep_sum, keep_count) = (0, 0, 0, 0.0, 0);
            }
        }
        if !win::wait_and_pump((capture.is_some() && !batches).then_some(frame_event.0), timeout) {
            return Ok(End::Stopped);
        }
    }
}

/// Apply a freshly read `pack_state.json` to the live look.
fn apply_state(look: &mut Look, trail: &mut Trail, state: PackState) {
    look.blur_on = state.motion_blur;
    let strength = if state.blur_strength.is_finite() { state.blur_strength.clamp(0.0, 0.95) } else { 0.0 };
    look.strength = strength;
    trail.set_strength(strength);
    if !state.pack.is_empty() {
        look.current_pack = state.pack;
    }
    look.set_effect(Instant::now(), state.effect);
    trace!("pack_state: pack {}, blur {} @ {:.2}, effect active {}", look.current_pack, look.blur_on, look.strength, !state.effect.is_identity());
}
