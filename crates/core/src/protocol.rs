//! The roblox: and roblox-player: URL handlers (what roblox.com's Play button opens).

use crate::paths;
use std::collections::BTreeMap;
use std::path::Path;
use winreg::enums::*;
use winreg::RegKey;

const PROTOCOLS: [&str; 2] = ["roblox", "roblox-player"];

fn command_key(proto: &str) -> String {
    format!("Software\\Classes\\{proto}\\shell\\open\\command")
}

fn current_command(proto: &str) -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(command_key(proto))
        .ok()?
        .get_value::<String, _>("")
        .ok()
}

fn our_command(exe: &Path) -> String {
    format!("\"{}\" -player \"%1\"", exe.display())
}

pub fn is_registered(exe: &Path) -> bool {
    let want = our_command(exe).to_lowercase();
    PROTOCOLS.iter().all(|p| current_command(p).map(|c| c.to_lowercase() == want).unwrap_or(false))
}

/// If roblox.com is pointed at a Featherstrap exe that no longer exists (the app was
/// moved or reinstalled somewhere else), point it at this one instead.
pub fn heal(exe: &Path) {
    let stale = PROTOCOLS.iter().any(|p| {
        current_command(p)
            .filter(|c| c.to_lowercase().contains("-player"))
            .and_then(|c| c.split('"').nth(1).map(|old| !Path::new(old).exists()))
            .unwrap_or(false)
    });
    if stale {
        crate::log("protocol pointed at a missing Featherstrap exe; re-registering");
        let _ = register(exe);
    }
}

fn backup_file() -> std::path::PathBuf {
    paths::base().join("protocol_backup.json")
}

fn write_protocol(proto: &str, command: &str, icon: &str) -> std::io::Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (root, _) = hkcu.create_subkey(format!("Software\\Classes\\{proto}"))?;
    root.set_value("", &"URL: Roblox Protocol")?;
    root.set_value("URL Protocol", &"")?;
    let (ico, _) = root.create_subkey("DefaultIcon")?;
    ico.set_value("", &icon)?;
    let (cmd, _) = hkcu.create_subkey(command_key(proto))?;
    cmd.set_value("", &command)?;
    Ok(())
}

/// Points both protocols at `exe -player "%1"`. The first time, the commands that were
/// there before are saved so `unregister` can put them back.
pub fn register(exe: &Path) -> anyhow::Result<()> {
    if !backup_file().exists() {
        let mut backup: BTreeMap<String, String> = BTreeMap::new();
        for p in PROTOCOLS {
            if let Some(cmd) = current_command(p) {
                if !cmd.to_lowercase().contains("featherstrap") {
                    backup.insert(p.to_string(), cmd);
                }
            }
        }
        std::fs::create_dir_all(paths::base())?;
        std::fs::write(backup_file(), serde_json::to_vec_pretty(&backup)?)?;
    }
    let exe_str = exe.display().to_string();
    for p in PROTOCOLS {
        write_protocol(p, &our_command(exe), &exe_str)?;
    }
    Ok(())
}

/// The newest stock Roblox install's player exe, if there is one.
fn stock_player() -> Option<std::path::PathBuf> {
    let mut found: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(paths::roblox_local().join("Versions"))
        .ok()?
        .flatten()
        .filter_map(|e| {
            let exe = e.path().join(crate::installer::PLAYER_EXE);
            let t = exe.metadata().and_then(|m| m.modified()).ok()?;
            Some((t, exe))
        })
        .collect();
    found.sort();
    found.pop().map(|(_, p)| p)
}

/// Hands the protocols back: to the saved commands if their exe still exists, else to the
/// stock Roblox install, else removes our handler.
pub fn unregister() -> anyhow::Result<()> {
    let backup: BTreeMap<String, String> = std::fs::read_to_string(backup_file())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    for p in PROTOCOLS {
        let ours = current_command(p).map(|c| c.to_lowercase().contains("featherstrap")).unwrap_or(false);
        if !ours {
            continue;
        }
        let saved = backup.get(p).filter(|cmd| {
            // "C:\path\RobloxPlayerBeta.exe" %1  -> check the exe is still there
            cmd.split('"').nth(1).map(|exe| Path::new(exe).exists()).unwrap_or(false)
        });
        if let Some(cmd) = saved {
            let icon = cmd.split('"').nth(1).unwrap_or_default().to_string();
            write_protocol(p, cmd, &icon)?;
        } else if let Some(exe) = stock_player() {
            write_protocol(p, &format!("\"{}\" %1", exe.display()), &exe.display().to_string())?;
        } else {
            let _ = hkcu.delete_subkey_all(format!("Software\\Classes\\{p}"));
        }
    }
    let _ = std::fs::remove_file(backup_file());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_format() {
        assert_eq!(
            our_command(Path::new("C:\\Apps\\Featherstrap.exe")),
            "\"C:\\Apps\\Featherstrap.exe\" -player \"%1\""
        );
    }
}
