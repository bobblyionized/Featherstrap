//! Starting the official client.

use crate::installer::PLAYER_EXE;
use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};

const HIGH_PRIORITY_CLASS: u32 = 0x0000_0080;

/// Splits a `roblox-player:1+launchmode:play+placelauncherurl:...` URI into its key:value
/// pairs. The value keeps any further colons (URLs have them).
pub fn parse_uri(uri: &str) -> BTreeMap<String, String> {
    uri.split('+')
        .filter_map(|part| {
            let (k, v) = part.split_once(':')?;
            Some((k.to_string(), v.to_string()))
        })
        .collect()
}

/// Only pass through things that look like a Roblox launch URI, never arbitrary arguments.
pub fn is_launch_uri(uri: &str) -> bool {
    let lower = uri.to_ascii_lowercase();
    (lower.starts_with("roblox-player:") || lower.starts_with("roblox:"))
        && uri.len() < 8192
        && !uri.chars().any(|c| c.is_control() || c == '"')
}

/// Starts RobloxPlayerBeta.exe from its own folder with the URI as its only argument
/// (or `--app` to open the Roblox home screen) and returns its process id.
///
/// The handles Windows gives the parent are closed straight away. A launcher that keeps
/// a handle open on the client is something its anti-cheat can notice (Fishstrap's source
/// says so), and nothing here needs one: the priority is set at creation, and "is it
/// still running" is answered from the process list.
pub fn spawn(version_dir: &Path, uri: Option<&str>, high_priority: bool) -> anyhow::Result<u32> {
    let exe = version_dir.join(PLAYER_EXE);
    let mut cmd = Command::new(&exe);
    cmd.current_dir(version_dir);
    match uri {
        Some(u) if is_launch_uri(u) => {
            cmd.arg(u);
        }
        _ => {
            cmd.arg("--app");
        }
    }
    if high_priority {
        cmd.creation_flags(HIGH_PRIORITY_CLASS);
    }
    let child: Child = cmd.spawn()?;
    let pid = child.id();
    drop(child);
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_play_uri() {
        let m = parse_uri("roblox-player:1+launchmode:play+gameinfo:abc+launchtime:17+placelauncherurl:https%3A%2F%2Fassetgame.roblox.com%2Fgame%2FPlaceLauncher.ashx%3FplaceId%3D123+channel:zbeta");
        assert_eq!(m["roblox-player"], "1");
        assert_eq!(m["launchmode"], "play");
        assert_eq!(m["channel"], "zbeta");
        assert!(m["placelauncherurl"].contains("placeId%3D123"));
    }

    #[test]
    fn only_roblox_uris_pass() {
        assert!(is_launch_uri("roblox-player:1+launchmode:play"));
        assert!(is_launch_uri("roblox://experiences/start?placeId=1818"));
        assert!(!is_launch_uri("--some-flag"));
        assert!(!is_launch_uri("roblox-player:1\" --evil"));
        assert!(!is_launch_uri("https://example.com"));
    }
}
