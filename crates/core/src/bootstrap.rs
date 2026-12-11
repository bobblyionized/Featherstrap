//! The launch sequence up to the point where the watcher takes over:
//! check for an update, install it, write settings, apply mods.

use crate::config::Config;
use crate::{cache, deployment, flags, installer, mods, paths, robloxsettings};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};

#[derive(Clone, Debug, Serialize)]
pub struct Progress {
    pub stage: &'static str,
    pub message: String,
    pub fraction: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct State {
    pub installed_version: Option<String>,
    pub channel: String,
}

impl State {
    pub fn load() -> State {
        std::fs::read_to_string(paths::state_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    fn save(&self) {
        let _ = std::fs::create_dir_all(paths::base());
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(paths::state_file(), b);
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallInfo {
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub up_to_date: bool,
    pub error: Option<String>,
}

/// No network: what is on disk.
pub fn install_info_offline() -> InstallInfo {
    InstallInfo { installed_version: installer::installed_version(), latest_version: None, up_to_date: false, error: None }
}

pub fn check_update(config: &Config) -> InstallInfo {
    let installed = installer::installed_version();
    let result = deployment::client().and_then(|http| deployment::latest(&http, &config.channel));
    match result {
        Ok((v, _)) => InstallInfo {
            up_to_date: installed.as_deref() == Some(v.client_version_upload.as_str()),
            installed_version: installed,
            latest_version: Some(v.client_version_upload),
            error: None,
        },
        Err(e) => InstallInfo {
            installed_version: installed,
            latest_version: None,
            up_to_date: false,
            error: Some(format!("Couldn't reach Roblox to check for updates ({e}).")),
        },
    }
}

pub struct Prepared {
    pub version: String,
    pub version_dir: PathBuf,
    pub channel: String,
}

/// Everything before starting Roblox. `uri_channel` is the channel named in a launch URI,
/// which wins over the configured one (Roblox sends testers to other channels this way).
pub fn prepare(config: &Config, uri_channel: Option<&str>, progress: &(dyn Fn(Progress) + Sync)) -> anyhow::Result<Prepared> {
    let say = |stage: &'static str, message: &str, fraction: Option<f64>| {
        progress(Progress { stage, message: message.to_string(), fraction })
    };
    let wanted_channel = uri_channel
        .filter(|c| !c.is_empty() && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
        .unwrap_or(&config.channel)
        .to_string();

    // The roblox.com Play button hands the client a short-lived sign-in ticket; the client
    // redeems it in its first second and quits with a 403 "Authentication Failed" if it has
    // expired. So when a client is already installed we start it straight away and put no
    // network round-trip on the path between the click and the client starting. (The watcher
    // brings the install up to date in the background, once the game is running.) Only when
    // nothing suitable is installed, or a non-default channel is asked for, do we go online.
    let default_channel = wanted_channel.is_empty()
        || wanted_channel.eq_ignore_ascii_case(deployment::DEFAULT_CHANNEL)
        || wanted_channel.eq_ignore_ascii_case("live");
    let ready = installer::installed_version().filter(|v| installer::is_installed(v));
    let (version, channel, version_dir) = match (default_channel, ready) {
        (true, Some(v)) => {
            let dir = installer::version_dir(&v);
            (v, config.channel.clone(), dir)
        }
        _ => {
            say("checking", "Checking for a Roblox update", None);
            let http = deployment::client()?;
            let (version, channel) = match deployment::latest(&http, &wanted_channel) {
                Ok((v, ch)) => (v.client_version_upload, ch),
                Err(e) => match installer::installed_version() {
                    // Offline or Roblox's servers are down: use what we have rather than refuse to launch.
                    Some(v) => {
                        crate::log(format!("version check failed ({e}); launching installed {v}"));
                        (v, wanted_channel.clone())
                    }
                    None => {
                        return Err(e.context("Couldn't reach Roblox to download the game. Check your internet connection."))
                    }
                },
            };
            let version_dir = if installer::is_installed(&version) {
                installer::version_dir(&version)
            } else {
                let last_pct = AtomicI64::new(-1);
                let report = |done: u64, total: u64, phase: &'static str| {
                    let frac = if total == 0 { 0.0 } else { done as f64 / total as f64 };
                    // Thousands of byte-level callbacks would flood the UI; send whole percents only.
                    let key = (frac * 100.0) as i64 + if phase == "installing" { 1000 } else { 0 };
                    if last_pct.swap(key, Ordering::SeqCst) != key {
                        let message = if phase == "downloading" {
                            format!("Downloading Roblox ({} of {} MB)", done / 1_048_576, total / 1_048_576)
                        } else {
                            "Unpacking Roblox".to_string()
                        };
                        progress(Progress { stage: phase, message, fraction: Some(frac) });
                    }
                };
                say("downloading", "Downloading Roblox", Some(0.0));
                let dir = installer::install(&http, &channel, &version, &report)?;
                cache::clean_versions(Some(&version));
                dir
            };
            (version, channel, version_dir)
        }
    };
    State { installed_version: Some(version.clone()), channel: channel.clone() }.save();

    say("applying", "Writing your settings", None);
    // The chosen pack can carry a graphics flavour; fold it over the user's graphics
    // before the allowlisted flags are worked out.
    let mut config = config.clone();
    if let Some(pack) = crate::packs::get(&config.pack) {
        config.graphics = crate::packs::graphics_for(&pack, &config.graphics);
        if pack.textures == "potato" {
            if let Err(e) = crate::mods::apply_texture_set("potato", &version_dir) {
                crate::log(format!("potato textures not applied: {e}"));
            }
        } else {
            crate::mods::clear_texture_set(&version_dir);
        }
    }
    let config = &config;
    // The overlay reads this to draw the pack's screen effect and motion blur, live.
    crate::packs::write_state(&config.pack, config.motion_blur.enabled, config.motion_blur.strength);
    let allow = flags::allowlist();
    let (effective, ignored) = flags::effective(config, &allow);
    if !ignored.is_empty() {
        crate::log(format!("custom flags not on the allowlist (Roblox will likely deny them): {}", ignored.join(", ")));
    }
    flags::write(&version_dir, &effective)?;
    flags::LastLaunchFlags { written: effective.keys().cloned().collect(), denied: vec![], checked: false }.save();
    if let Err(e) = robloxsettings::apply_frame_cap(config.graphics.frame_cap) {
        crate::log(format!("frame cap not written: {e}"));
    }
    // Reverting a removed mod re-downloads one package; the client is built only if that
    // actually happens, so the common (no mod change) launch stays fully offline.
    let restore = |rel: &str| {
        let http = deployment::client()?;
        installer::restore_file(&http, &channel, &version, rel)
    };
    match mods::apply(&version_dir, &restore) {
        Ok(n) if n > 0 => crate::log(format!("{n} mod file(s) applied")),
        Ok(_) => {}
        Err(e) => crate::log(format!("mods not applied: {e}")),
    }
    if config.session.clean_logs {
        cache::clean_logs(3);
    }
    Ok(Prepared { version, version_dir, channel })
}

/// Downloads the current Roblox for the configured channel if it is not already installed,
/// then drops older versions. The launch path no longer checks for updates (the roblox.com
/// sign-in ticket is too short-lived to wait on the network), so this keeps the install
/// current out of band — the watcher starts it, via `--update`, once a session has ended.
pub fn update_latest() -> anyhow::Result<()> {
    let config = crate::config::Config::load().sanitized();
    let http = deployment::client()?;
    let (v, ch) = deployment::latest(&http, &config.channel)?;
    let id = v.client_version_upload;
    if installer::is_installed(&id) {
        return Ok(());
    }
    crate::log(format!("updating Roblox to {id} for next launch"));
    let noop = |_: u64, _: u64, _: &'static str| {};
    installer::install(&http, &ch, &id, &noop)?;
    State { installed_version: Some(id.clone()), channel: ch }.save();
    // Reclaim space, but never delete a version a client is still running from.
    if crate::process::running_under(installer::PLAYER_EXE, &paths::versions()).is_empty() {
        cache::clean_versions(Some(&id));
    }
    crate::log(format!("Roblox {id} ready for next launch"));
    Ok(())
}

/// What the watcher writes once Roblox has (or has not) started, for the launcher to read.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LastLaunch {
    pub token: String,
    pub pid: u32,
    pub error: Option<String>,
}

impl LastLaunch {
    pub fn write(&self) {
        let _ = std::fs::create_dir_all(paths::base());
        if let Ok(b) = serde_json::to_vec(self) {
            let _ = std::fs::write(paths::last_launch_file(), b);
        }
    }
    pub fn read() -> Option<LastLaunch> {
        serde_json::from_str(&std::fs::read_to_string(paths::last_launch_file()).ok()?).ok()
    }
}
