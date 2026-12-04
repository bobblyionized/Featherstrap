use std::path::PathBuf;

fn local_app_data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Must match `identifier` in tauri.conf.json: the uninstaller's "delete app data" option
/// removes exactly this folder.
pub const APP_ID: &str = "com.featherstrap.app";

/// %LOCALAPPDATA%\com.featherstrap.app. FEATHERSTRAP_HOME overrides it (used by tests).
pub fn base() -> PathBuf {
    if let Some(p) = std::env::var_os("FEATHERSTRAP_HOME") {
        return PathBuf::from(p);
    }
    local_app_data().join(APP_ID)
}

pub fn versions() -> PathBuf {
    base().join("Versions")
}
pub fn downloads() -> PathBuf {
    base().join("Downloads")
}
pub fn mods() -> PathBuf {
    base().join("Modifications")
}
pub fn config_file() -> PathBuf {
    base().join("config.json")
}
pub fn state_file() -> PathBuf {
    base().join("state.json")
}
pub fn restore_file() -> PathBuf {
    base().join("restore.json")
}
pub fn last_launch_file() -> PathBuf {
    base().join("last_launch.json")
}
pub fn backups() -> PathBuf {
    base().join("Backups")
}

/// %LOCALAPPDATA%\Roblox, which the official client uses for settings, logs and login
/// no matter where the client itself is installed.
pub fn roblox_local() -> PathBuf {
    local_app_data().join("Roblox")
}
pub fn roblox_logs() -> PathBuf {
    roblox_local().join("logs")
}
