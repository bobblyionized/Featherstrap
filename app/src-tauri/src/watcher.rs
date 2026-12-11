//! The small headless process that stays alive while Roblox runs.
//!
//! It applies the session-only Windows changes, starts the official client, runs the
//! overlay, reads Roblox's log, and puts everything back when Roblox closes. The launcher
//! window (and its WebView) has already exited by then, so this is all that is left
//! in memory next to the game.

use base64::Engine;
use fs_core::bootstrap::LastLaunch;
use fs_core::config::Config;
use fs_core::{installer, launch, logwatch, multi, paths, process, session};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatcherArgs {
    pub version_dir: String,
    pub uri: Option<String>,
    pub token: String,
}

pub fn encode(args: &WatcherArgs) -> String {
    base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(args).unwrap_or_default())
}

fn decode(b64: &str) -> Option<WatcherArgs> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn overlay_options(config: &Config) -> fs_overlay::Options {
    let corner = match config.overlay.corner.as_str() {
        "top-right" => fs_overlay::Corner::TopRight,
        "bottom-left" => fs_overlay::Corner::BottomLeft,
        "bottom-right" => fs_overlay::Corner::BottomRight,
        _ => fs_overlay::Corner::TopLeft,
    };
    // fs-core and fs-overlay keep their own copies of the look types; bridge by JSON.
    let effect = serde_json::from_str(&serde_json::to_string(&fs_core::packs::effect_for(&config.pack)).unwrap_or_default())
        .unwrap_or_default();
    let packs: Vec<fs_overlay::PackInfo> =
        serde_json::from_str(&serde_json::to_string(&fs_core::packs::all()).unwrap_or_default()).unwrap_or_default();
    fs_overlay::Options {
        stats: config.overlay.enabled,
        corner,
        motion_blur: config.motion_blur.enabled,
        blur_strength: config.motion_blur.strength,
        // Set FEATHERSTRAP_STATS_LOG to a file path to record one line of numbers per second.
        log_path: std::env::var_os("FEATHERSTRAP_STATS_LOG").map(PathBuf::from),
        effect,
        // The overlay watches this file so an in-game pack change takes effect at once.
        pack_state_path: Some(fs_core::paths::base().join("pack_state.json")),
        packs,
        show_graph: true,
    }
}

/// How long after leaving a game we wait for a teleport's next join before going home.
const LEAVE_GRACE: Duration = Duration::from_secs(6);

pub fn run(b64: Option<&String>) -> i32 {
    let Some(args) = b64.and_then(|s| decode(s)) else {
        fs_core::log("watcher started without valid arguments");
        return 2;
    };
    let fail = |message: String| {
        fs_core::log(&message);
        LastLaunch { token: args.token.clone(), pid: 0, error: Some(message) }.write();
    };

    // Only ever start a client that Featherstrap itself installed.
    let version_dir = PathBuf::from(&args.version_dir);
    let inside = version_dir.parent().map(|p| p == paths::versions()).unwrap_or(false);
    if !inside || !version_dir.join(installer::PLAYER_EXE).exists() {
        fail("Roblox isn't installed where Featherstrap expected it. Launch again to reinstall it.".into());
        return 2;
    }
    let player_exe = version_dir.join(installer::PLAYER_EXE);
    let config = Config::load().sanitized();

    // This process draws the motion-blur picture and the readout over the game, so it
    // should not be scheduled behind the game (which runs at High priority). Measured
    // under full CPU load at Normal priority: the readout's once-a-second sampling
    // stalled for up to 3.5 s at a time.
    process::raise_self();

    session::recover_if_orphaned();
    // The first watcher owns the Windows-wide changes; later ones (extra Roblox windows) don't repeat them.
    let owner = multi::claim("Local\\Featherstrap_SessionOwner");

    let since = SystemTime::now() - Duration::from_secs(2);
    let pid = match launch::spawn(&version_dir, args.uri.as_deref(), config.session.high_priority) {
        Ok(pid) => pid,
        Err(e) => {
            fail(format!("Windows couldn't start Roblox ({e})."));
            return 1;
        }
    };
    fs_core::log(format!("roblox started, pid {pid}, owner={}", owner.is_some()));
    LastLaunch { token: args.token.clone(), pid, error: None }.write();

    // The session-only Windows changes (process priority, GPU preference, "Best
    // performance" power mode, background-app throttling) go on AFTER the client is up.
    // The client redeems its short-lived roblox.com sign-in ticket within its first
    // second, so nothing — not even a few hundred milliseconds of power-mode switching —
    // may sit between the launch and the client starting, or the ticket expires and
    // sign-in fails with a 403. These changes take effect for the rest of the session
    // whenever during it they are applied.
    let sess = owner.as_ref().map(|_| session::Session::begin(&config, &player_exe));

    let stop = Arc::new(AtomicBool::new(false));

    // Multi-instance: hold Roblox's singleton so a second window can open. Grab it only
    // AFTER this client is up. Holding it before the client starts makes the client think
    // it is a second instance, which breaks the roblox.com Play sign-in — the client's
    // WebLogin ticket redeem returns 403 and it quits with "Authentication Failed". The
    // client checks the singleton once at startup (within ~1s), so a short wait is safe.
    let singleton_thread = config.multi_instance.then(|| {
        let stop = stop.clone();
        std::thread::spawn(move || {
            for _ in 0..16 {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            let _hold = multi::hold();
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(500));
            }
        })
    });

    // Set by the log reader when the player has left a game and stayed out of one.
    let go_home = Arc::new(AtomicBool::new(false));
    // Coming home only makes sense for a launch that went straight into a game. Someone
    // who opened the Roblox app itself wants its home screen.
    let came_for_a_game = args.uri.as_deref().map(launch::is_launch_uri).unwrap_or(false);
    let watch_for_leaving = config.return_home && came_for_a_game && !config.multi_instance;

    // The overlay runs when the readout is on, motion blur is on, or the pack paints an
    // effect — anything that has to be drawn over the game.
    let pack_has_effect = !fs_core::packs::effect_for(&config.pack).is_identity();
    let overlay_thread = (config.overlay.enabled || config.motion_blur.enabled || pack_has_effect).then(|| {
        let options = overlay_options(&config);
        let stop = stop.clone();
        std::thread::spawn(move || {
            if let Err(e) = fs_overlay::run(pid, options, stop) {
                fs_core::log(format!("overlay stopped: {e:#}"));
            }
        })
    });

    // The in-game panel writes the chosen pack and motion-blur state into pack_state.json.
    // Mirror those into config.json so a change made while playing sticks for next time.
    let pack_mirror_thread = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut last: Option<(String, bool)> = None;
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs(2));
                if let Some(state) = fs_core::packs::read_state() {
                    let now = (state.pack.clone(), state.motion_blur);
                    if last.as_ref() != Some(&now) {
                        if last.is_some() && fs_core::packs::exists(&state.pack) {
                            let mut c = Config::load();
                            if c.pack != state.pack || c.motion_blur.enabled != state.motion_blur {
                                c.pack = state.pack.clone();
                                c.motion_blur.enabled = state.motion_blur;
                                let _ = c.save();
                                fs_core::log(format!("in-game change saved: pack {}, blur {}", state.pack, state.motion_blur));
                            }
                        }
                        last = Some(now);
                    }
                }
            }
        })
    };

    let log_thread = {
        let stop = stop.clone();
        let go_home = go_home.clone();
        std::thread::spawn(move || {
            let mut tail = None;
            for _ in 0..30 {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(p) = logwatch::newest_player_log(since) {
                    tail = Some(logwatch::Tail::new(p));
                    break;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            let Some(mut tail) = tail else { return };
            // Roblox names every flag it refuses in its first second. Record them so the
            // Flags page can say, per flag, what this client version really did with it.
            let mut flags = fs_core::flags::LastLaunchFlags::load();
            let mut polls = 0u32;
            let mut left_at: Option<Instant> = None;
            let mut joined_once = false;
            while !stop.load(Ordering::SeqCst) {
                let mut changed = false;
                for ev in tail.poll() {
                    match &ev {
                        logwatch::Event::Joining { place_id, .. } => {
                            fs_core::home::record_play(*place_id);
                            joined_once = true;
                            left_at = None;
                        }
                        logwatch::Event::Joined | logwatch::Event::Teleporting => left_at = None,
                        logwatch::Event::Left => left_at = Some(Instant::now()),
                        logwatch::Event::FlagDenied(_) => {}
                    }
                    match ev {
                        logwatch::Event::FlagDenied(name) => {
                            if !flags.denied.contains(&name) {
                                flags.denied.push(name);
                                changed = true;
                            }
                        }
                        other => fs_core::log(format!("roblox: {other:?}")),
                    }
                }
                polls += 1;
                // After a few seconds of log the startup lines are in: mark it checked
                // even when nothing was denied.
                if changed || (polls == 3 && !flags.checked) {
                    flags.checked = true;
                    flags.save();
                    if changed {
                        fs_core::log(format!("roblox denied {} flag(s): {}", flags.denied.len(), flags.denied.join(", ")));
                    }
                }
                // A teleport also logs "left", followed within moments by the next join.
                // Only a leave that stays a leave sends the player home.
                if watch_for_leaving && joined_once && left_at.is_some_and(|t| t.elapsed() >= LEAVE_GRACE) {
                    fs_core::log("left the game and stayed out: going home");
                    go_home.store(true, Ordering::SeqCst);
                    return;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        })
    };

    // No handle is kept on the game: its exit is seen in the process list.
    let mut reopen = false;
    while process::is_alive(pid, installer::PLAYER_EXE) {
        if go_home.swap(false, Ordering::SeqCst) {
            // Close Roblox the way its X button would, then make sure it is gone (it can
            // otherwise settle into the system tray and keep the session open).
            reopen = true;
            process::close_windows(pid);
            for _ in 0..8 {
                if !process::is_alive(pid, installer::PLAYER_EXE) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            process::terminate(pid, installer::PLAYER_EXE);
        }
        std::thread::sleep(Duration::from_millis(1000));
    }
    fs_core::log(format!("roblox pid {pid} exited"));

    if sess.is_some() {
        // With more than one Roblox window, keep the tuning until the last one closes.
        // Only clients from our own install count: Roblox leaves a stock copy in the tray.
        while !process::running_under(installer::PLAYER_EXE, &paths::versions()).is_empty() {
            std::thread::sleep(Duration::from_secs(2));
        }
    }
    stop.store(true, Ordering::SeqCst);
    if let Some(s) = sess {
        s.end();
    }
    if let Some(t) = overlay_thread {
        let _ = t.join();
    }
    let _ = pack_mirror_thread.join();
    if let Some(t) = singleton_thread {
        let _ = t.join();
    }
    let _ = log_thread.join();

    // The launch path never waits on the network now, so the install is kept current here
    // instead: once the game (and, with multiple windows, every one of ours) has closed,
    // a detached helper downloads any newer Roblox silently for next time. Started only by
    // the session owner, after play, so it never competes with the game for bandwidth.
    if owner.is_some() {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe)
                .arg("--update")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
    }

    if reopen {
        // Everything is restored by now; show Home again.
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).spawn();
        }
    }
    0
}
