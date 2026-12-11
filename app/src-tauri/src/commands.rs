//! The commands in docs/contract.md.

use crate::watcher::{self, WatcherArgs};
use fs_core::bootstrap::{self, InstallInfo, LastLaunch, Progress};
use fs_core::config::{Config, Preset, Resolution};
use fs_core::{cache, flags, installer, launch, mods, paths, pcinfo, process, protocol, session};
use serde::Serialize;
use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

#[derive(Default)]
pub struct AppData {
    /// Result of the last online version check, so get_state can stay offline.
    pub checked: Mutex<Option<InstallInfo>>,
    /// The Roblox session cookie, in memory only. Never logged, never written by us.
    pub session: Mutex<Option<String>>,
    /// Set when the user signs out, so a cookie left in the web view is not picked up again.
    pub signed_out: AtomicBool,
    /// The running app's version (from tauri.conf.json, which releases stamp).
    pub version: Mutex<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    config: Config,
    install: InstallInfo,
    pc: pcinfo::PcInfo,
    allowlist: Vec<flags::FlagInfo>,
    effective_flags: BTreeMap<String, String>,
    ignored_flags: Vec<String>,
    /// What Roblox's log said about the flags at the last launch.
    flag_report: flags::LastLaunchFlags,
    protocol_registered: bool,
    app_version: String,
}

fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

fn build_state(data: &AppData) -> AppState {
    let config = Config::load().sanitized();
    let allowlist = flags::allowlist();
    let (effective_flags, _) = flags::effective(&config, &allowlist);
    let flag_report = flags::LastLaunchFlags::load();
    let ignored_flags = flags::ignored_custom(&config, &allowlist, &flag_report);
    let installed = installer::installed_version();
    let install = match data.checked.lock().unwrap().clone() {
        Some(mut info) => {
            info.up_to_date = info.latest_version.is_some() && info.latest_version == installed;
            info.installed_version = installed;
            info
        }
        None => bootstrap::install_info_offline(),
    };
    AppState {
        config,
        install,
        pc: pcinfo::read(),
        allowlist,
        effective_flags,
        ignored_flags,
        flag_report,
        protocol_registered: protocol::is_registered(&exe()),
        app_version: data.version.lock().unwrap().clone(),
    }
}

fn err(e: anyhow::Error) -> String {
    fs_core::log(format!("command failed: {e:#}"));
    e.to_string()
}

#[tauri::command]
pub fn get_state(data: State<AppData>) -> AppState {
    build_state(&data)
}

#[tauri::command]
pub fn save_config(config: Config, data: State<AppData>) -> Result<AppState, String> {
    config.sanitized().save().map_err(err)?;
    Ok(build_state(&data))
}

#[tauri::command]
pub fn apply_preset(preset: Preset, data: State<AppData>) -> Result<AppState, String> {
    let mut config = Config::load();
    config.apply_preset(preset);
    config.save().map_err(err)?;
    Ok(build_state(&data))
}

#[tauri::command]
pub async fn check_update(data: State<'_, AppData>) -> Result<InstallInfo, String> {
    let info = tauri::async_runtime::spawn_blocking(|| bootstrap::check_update(&Config::load().sanitized()))
        .await
        .map_err(|e| e.to_string())?;
    *data.checked.lock().unwrap() = Some(info.clone());
    Ok(info)
}

/// Parses a pasted flag list. Nothing is saved; the page decides what to do with it.
#[tauri::command]
pub fn flags_parse(text: String) -> Result<flags::Import, String> {
    flags::parse_import(&text).map_err(|e| e.to_string())
}

/// Reads and parses a flag list file the user picked.
#[tauri::command]
pub fn flags_read_file(path: String) -> Result<flags::Import, String> {
    let meta = std::fs::metadata(&path).map_err(|e| format!("Couldn't open that file ({e})."))?;
    if meta.len() > 4 * 1024 * 1024 {
        return Err("That file is too large to be a flag list.".into());
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("Couldn't read that file ({e})."))?;
    flags::parse_import(&text).map_err(|e| e.to_string())
}

/// The user's own flags (or everything that will be written) as JSON text.
#[tauri::command]
pub fn flags_export_text(include_presets: bool) -> String {
    let config = Config::load().sanitized();
    if include_presets {
        flags::export_json(&flags::effective(&config, &flags::allowlist()).0)
    } else {
        flags::export_json(&config.custom_flags)
    }
}

/// Saves that JSON to a file the user chose in the save dialog.
#[tauri::command]
pub fn flags_export_file(path: String, include_presets: bool) -> Result<(), String> {
    if !path.to_lowercase().ends_with(".json") {
        return Err("Save the flag list as a .json file.".into());
    }
    std::fs::write(&path, flags_export_text(include_presets)).map_err(|e| format!("Couldn't save the file ({e})."))
}

#[tauri::command]
pub fn list_processes() -> Vec<process::AppUsage> {
    process::usage()
}

#[tauri::command]
pub fn list_display_modes() -> Vec<Resolution> {
    session::display_modes()
}

#[tauri::command]
pub fn mods_list() -> mods::ModsInfo {
    mods::list()
}

#[tauri::command]
pub fn mods_import(source_path: String, target_rel_path: String) -> Result<mods::ModsInfo, String> {
    mods::import(&PathBuf::from(source_path), &target_rel_path).map_err(err)?;
    Ok(mods::list())
}

#[tauri::command]
pub fn mods_remove(rel_path: String) -> Result<mods::ModsInfo, String> {
    mods::remove(&rel_path).map_err(err)?;
    Ok(mods::list())
}

#[tauri::command]
pub fn mods_set_font(source_path: Option<String>) -> Result<mods::ModsInfo, String> {
    let version_dir = installer::installed_version().map(|v| installer::version_dir(&v));
    mods::set_font(source_path.as_deref().map(std::path::Path::new), version_dir.as_deref()).map_err(err)?;
    Ok(mods::list())
}

#[tauri::command]
pub fn set_protocol(enabled: bool, data: State<AppData>) -> Result<AppState, String> {
    if enabled {
        protocol::register(&exe()).map_err(err)?;
    } else {
        protocol::unregister().map_err(err)?;
    }
    Ok(build_state(&data))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Freed {
    freed_mb: u64,
}

#[tauri::command]
pub fn clean_cache() -> Freed {
    let keep = installer::installed_version();
    let bytes = cache::clean_logs(3) + cache::clean_versions(keep.as_deref());
    Freed { freed_mb: bytes / 1_048_576 }
}

#[tauri::command]
pub fn open_folder(which: String) -> Result<(), String> {
    let dir = match which.as_str() {
        "mods" => paths::mods(),
        "logs" => paths::roblox_logs(),
        "install" => paths::versions(),
        _ => return Err("unknown folder".into()),
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::process::Command::new("explorer.exe").arg(dir).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn launch(app: AppHandle) {
    start_launch(app, None);
}

/// Starts Roblox straight into one game.
#[tauri::command]
pub fn launch_place(app: AppHandle, place_id: u64) -> Result<(), String> {
    if place_id == 0 {
        return Err("That game has no place to start.".into());
    }
    start_launch(app, Some(format!("roblox://experiences/start?placeId={place_id}")));
    Ok(())
}

// ---------- Home ----------

#[tauri::command]
pub async fn home_feed(app: AppHandle, data: State<'_, AppData>, refresh: bool) -> Result<fs_core::home::HomeFeed, String> {
    let cookie = crate::account::current_session(&app, &data);
    let had_cookie = cookie.is_some();
    let feed = tauri::async_runtime::spawn_blocking(move || fs_core::home::feed(refresh, cookie.as_deref()))
        .await
        .map_err(|e| e.to_string())?;
    // Roblox reachable but the session refused: it has expired.
    if had_cookie && feed.account.is_none() && feed.error.is_none() {
        crate::account::forget_session(&data);
    }
    Ok(feed)
}

// ---------- fonts and cursors ----------

#[tauri::command]
pub async fn fonts_list() -> Result<Vec<fs_core::fonts::FontEntry>, String> {
    tauri::async_runtime::spawn_blocking(fs_core::fonts::list).await.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub async fn fonts_use(id: String) -> Result<mods::ModsInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let version_dir = installer::installed_version().map(|v| installer::version_dir(&v));
        fs_core::fonts::apply(&id, version_dir.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)?;
    Ok(mods::list())
}

#[tauri::command]
pub fn cursors_list() -> Vec<fs_core::cursors::CursorPreset> {
    fs_core::cursors::list()
}

#[tauri::command]
pub fn cursors_use(id: Option<String>) -> Result<mods::ModsInfo, String> {
    fs_core::cursors::apply(id.as_deref()).map_err(err)?;
    Ok(mods::list())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackCard {
    id: String,
    name: String,
    tier: u32,
    cost: String,
    description: String,
}

#[tauri::command]
pub fn packs_list() -> Vec<PackCard> {
    fs_core::packs::all()
        .into_iter()
        .map(|p| PackCard { id: p.id, name: p.name, tier: p.tier, cost: p.cost, description: p.description })
        .collect()
}

#[tauri::command]
pub async fn home_search(query: String) -> Result<Vec<fs_core::home::Game>, String> {
    tauri::async_runtime::spawn_blocking(move || fs_core::home::search(&query))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn home_game(universe_id: u64) -> Result<fs_core::home::GameDetail, String> {
    tauri::async_runtime::spawn_blocking(move || fs_core::home::game(universe_id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn home_pin(game: fs_core::home::Game, pinned: bool) -> Vec<fs_core::home::Game> {
    fs_core::home::pin(game, pinned)
}

#[tauri::command]
pub fn home_forget(universe_id: u64) -> Vec<fs_core::home::Game> {
    fs_core::home::forget(universe_id)
}

static LAUNCHING: AtomicBool = AtomicBool::new(false);

/// True while a launch is being prepared or started.
pub fn is_launching() -> bool {
    LAUNCHING.load(Ordering::SeqCst)
}

/// Runs the whole launch on a background thread and reports through `launch-progress`.
pub fn start_launch(app: AppHandle, uri: Option<String>) {
    if LAUNCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let last: Arc<Mutex<Option<Progress>>> = Arc::new(Mutex::new(None));
        let finished = Arc::new(AtomicBool::new(false));

        // A window that is still loading misses events, so the latest one is repeated.
        {
            let (app, last, finished) = (app.clone(), last.clone(), finished.clone());
            std::thread::spawn(move || {
                while !finished.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(400));
                    if let Some(p) = last.lock().unwrap().clone() {
                        let _ = app.emit("launch-progress", &p);
                    }
                }
            });
        }
        let emit = |p: Progress| {
            *last.lock().unwrap() = Some(p.clone());
            let _ = app.emit("launch-progress", &p);
        };

        match do_launch(&emit, uri) {
            Ok(()) => {
                emit(Progress { stage: "done", message: "Roblox is starting".into(), fraction: None });
                std::thread::sleep(Duration::from_millis(1200));
                finished.store(true, Ordering::SeqCst);
                app.exit(0);
            }
            Err(e) => {
                fs_core::log(format!("launch failed: {e:#}"));
                emit(Progress { stage: "error", message: e.to_string(), fraction: None });
                std::thread::sleep(Duration::from_millis(900));
                finished.store(true, Ordering::SeqCst);
                LAUNCHING.store(false, Ordering::SeqCst);
            }
        }
    });
}

/// Launches without a window, for the roblox.com Play path when a client is already
/// installed. Spinning up a WebView2 progress window costs a second or more on a weak PC,
/// and Roblox's one-time sign-in ticket does not survive that delay (the client redeems it
/// in its first second and quits with a 403 otherwise). Returns a process exit code.
pub fn do_launch_headless(uri: Option<String>) -> i32 {
    session::recover_if_orphaned();
    protocol::heal(&exe());
    let noop = |_p: Progress| {};
    match do_launch(&noop, uri) {
        Ok(()) => 0,
        Err(e) => {
            fs_core::log(format!("launch failed: {e:#}"));
            1
        }
    }
}

fn do_launch(emit: &(dyn Fn(Progress) + Sync), uri: Option<String>) -> anyhow::Result<()> {
    let config = Config::load().sanitized();
    let uri = uri.filter(|u| launch::is_launch_uri(u));
    let uri_channel = uri.as_deref().and_then(|u| launch::parse_uri(u).get("channel").cloned());
    let prepared = bootstrap::prepare(&config, uri_channel.as_deref(), emit)?;

    emit(Progress { stage: "starting", message: "Starting Roblox".into(), fraction: None });
    let token = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
    );
    let args = WatcherArgs { version_dir: prepared.version_dir.display().to_string(), uri, token: token.clone() };
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    std::process::Command::new(exe())
        .arg("--watcher")
        .arg(watcher::encode(&args))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn()?;

    // The watcher reports back through a small file once Roblox has a process.
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(30) {
        if let Some(l) = LastLaunch::read() {
            if l.token == token {
                return match l.error {
                    Some(message) => Err(anyhow::anyhow!(message)),
                    None => Ok(()),
                };
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    anyhow::bail!("Roblox didn't start within 30 seconds. Try again.")
}
