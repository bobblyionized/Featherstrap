//! Featherstrap core: everything the launcher does, with no UI.
//! Nothing in here modifies, injects into or reads the memory of the Roblox client.

pub mod account;
pub mod bootstrap;
pub mod cache;
pub mod config;
pub mod cursors;
pub mod deployment;
pub mod flags;
pub mod fonts;
pub mod home;
pub mod installer;
pub mod launch;
pub mod logwatch;
pub mod manifest;
pub mod mods;
pub mod multi;
pub mod packs;
pub mod paths;
pub mod pcinfo;
pub mod process;
pub mod protocol;
pub mod robloxsettings;
pub mod session;

/// Appends a line to %LOCALAPPDATA%\Featherstrap\featherstrap.log. Never fails loudly.
pub fn log(msg: impl AsRef<str>) {
    use std::io::Write;
    let path = paths::base().join("featherstrap.log");
    let _ = std::fs::create_dir_all(paths::base());
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 2_000_000 {
            let _ = std::fs::remove_file(&path);
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{} pid {}] {}", secs, std::process::id(), msg.as_ref());
    }
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
