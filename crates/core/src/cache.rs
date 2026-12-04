//! Housekeeping: old Roblox logs, old Featherstrap-installed versions, leftover downloads.

use crate::{deployment, paths};
use std::path::Path;
use std::time::{Duration, SystemTime};

fn dir_size(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .map(|e| {
            let p = e.path();
            if p.is_dir() {
                dir_size(&p)
            } else {
                e.metadata().map(|m| m.len()).unwrap_or(0)
            }
        })
        .sum()
}

/// Deletes Roblox log files older than `days`. Returns bytes freed.
pub fn clean_logs(days: u64) -> u64 {
    let cutoff = SystemTime::now() - Duration::from_secs(days * 86_400);
    let mut freed = 0;
    let Ok(rd) = std::fs::read_dir(paths::roblox_logs()) else { return 0 };
    for e in rd.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        let is_log = e.path().extension().map(|x| x == "log").unwrap_or(false);
        if is_log && meta.is_file() && meta.modified().map(|m| m < cutoff).unwrap_or(false) && std::fs::remove_file(e.path()).is_ok() {
            freed += meta.len();
        }
    }
    freed
}

/// Deletes versions other than `keep`, half-finished installs and leftover downloads.
pub fn clean_versions(keep: Option<&str>) -> u64 {
    let mut freed = 0;
    if let Ok(rd) = std::fs::read_dir(paths::versions()) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let partial = name.ends_with(".partial");
            let old_version = deployment::valid_version_id(&name) && Some(name.as_str()) != keep;
            if (partial || old_version) && e.path().is_dir() {
                let size = dir_size(&e.path());
                if std::fs::remove_dir_all(e.path()).is_ok() {
                    freed += size;
                }
            }
        }
    }
    let dl = paths::downloads();
    if dl.exists() {
        let size = dir_size(&dl);
        if std::fs::remove_dir_all(&dl).is_ok() {
            freed += size;
        }
    }
    freed
}
