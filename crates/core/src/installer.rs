//! Downloads the official Roblox packages and unpacks them into
//! %LOCALAPPDATA%\Featherstrap\Versions\{version}. Files are used exactly as Roblox ships them.

use crate::{deployment, manifest, paths};
use anyhow::{anyhow, bail, Context};
use md5::{Digest, Md5};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

pub const PLAYER_EXE: &str = "RobloxPlayerBeta.exe";
const COMPLETE_MARKER: &str = ".featherstrap-complete";
const APP_SETTINGS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<Settings>\r\n\t<ContentFolder>content</ContentFolder>\r\n\t<BaseUrl>http://www.roblox.com</BaseUrl>\r\n</Settings>\r\n";

pub fn version_dir(version: &str) -> PathBuf {
    paths::versions().join(version)
}

pub fn is_installed(version: &str) -> bool {
    let dir = version_dir(version);
    dir.join(COMPLETE_MARKER).exists() && dir.join(PLAYER_EXE).exists()
}

/// Newest fully installed version, if any.
pub fn installed_version() -> Option<String> {
    let mut found: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(paths::versions())
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if deployment::valid_version_id(&name) && is_installed(&name) {
                let t = e.path().join(COMPLETE_MARKER).metadata().and_then(|m| m.modified()).ok()?;
                Some((t, name))
            } else {
                None
            }
        })
        .collect();
    found.sort();
    found.pop().map(|(_, n)| n)
}

fn md5_file(path: &Path) -> anyhow::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Md5::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub fn md5_bytes(bytes: &[u8]) -> String {
    Md5::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads one package into the Downloads folder (named by its md5) and verifies it.
fn fetch_package(
    http: &reqwest::blocking::Client,
    base_url: &str,
    pkg: &manifest::Package,
    on_bytes: &dyn Fn(u64),
) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(paths::downloads())?;
    let dest = paths::downloads().join(&pkg.md5);
    if dest.exists() && md5_file(&dest).map(|m| m == pkg.md5).unwrap_or(false) {
        on_bytes(pkg.packed_size);
        return Ok(dest);
    }
    let url = format!("{base_url}{}", pkg.name);
    let mut last = anyhow!("download did not start");
    for attempt in 1..=3 {
        let mut counted = 0u64;
        let result = (|| -> anyhow::Result<()> {
            let mut resp = http.get(&url).send()?.error_for_status()?;
            let tmp = dest.with_extension("part");
            let mut out = std::fs::File::create(&tmp)?;
            let mut hasher = Md5::new();
            let mut buf = vec![0u8; 128 * 1024];
            loop {
                let n = resp.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                hasher.update(&buf[..n]);
                counted += n as u64;
                on_bytes(n as u64);
            }
            out.flush()?;
            drop(out);
            let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
            if got != pkg.md5 {
                let _ = std::fs::remove_file(&tmp);
                bail!("{} did not match its checksum", pkg.name);
            }
            std::fs::rename(&tmp, &dest)?;
            Ok(())
        })();
        match result {
            Ok(()) => return Ok(dest),
            Err(e) => {
                crate::log(format!("download {} attempt {attempt} failed: {e}", pkg.name));
                // Take back the bytes this attempt reported so the progress bar stays honest.
                on_bytes(0u64.wrapping_sub(counted));
                last = e;
            }
        }
    }
    Err(last.context(format!("could not download {}", pkg.name)))
}

/// Roblox's zips use backslashes. Returns a safe relative path, or None for anything that
/// would escape the destination or is a directory entry.
pub fn safe_entry_path(name: &str) -> Option<PathBuf> {
    let norm = name.replace('\\', "/");
    if norm.ends_with('/') || norm.is_empty() {
        return None;
    }
    let mut out = PathBuf::new();
    for part in norm.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') {
            return None;
        }
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn extract_zip(zip_path: &Path, dest: &Path, only: Option<&str>) -> anyhow::Result<usize> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file))?;
    let only_norm = only.map(|o| o.replace('\\', "/").to_lowercase());
    let mut written = 0;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(rel) = safe_entry_path(entry.name()) else { continue };
        if let Some(want) = &only_norm {
            if rel.to_string_lossy().replace('\\', "/").to_lowercase() != *want {
                continue;
            }
        }
        let out_path = dest.join(&rel);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if let Ok(meta) = std::fs::metadata(&out_path) {
            let mut perms = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(&out_path, perms);
        }
        let mut out = std::fs::File::create(&out_path).with_context(|| format!("writing {}", out_path.display()))?;
        std::io::copy(&mut entry, &mut out)?;
        written += 1;
    }
    Ok(written)
}

/// Installs `version` if it is not already there. `progress(done_bytes, total_bytes, phase)`
/// with phase "downloading" or "installing".
pub fn install(
    http: &reqwest::blocking::Client,
    channel: &str,
    version: &str,
    progress: &(dyn Fn(u64, u64, &'static str) + Sync),
) -> anyhow::Result<PathBuf> {
    if !deployment::valid_version_id(version) {
        bail!("refusing odd version id {version}");
    }
    let final_dir = version_dir(version);
    if is_installed(version) {
        return Ok(final_dir);
    }
    let base_url = deployment::package_base(http, channel, version)?;
    let text = http.get(format!("{base_url}rbxPkgManifest.txt")).send()?.error_for_status()?.text()?;
    let packages: Vec<manifest::Package> = manifest::parse(&text)?
        .into_iter()
        .filter(|p| {
            let known = manifest::package_dir(&p.name).is_some();
            if !known && p.name.ends_with(".zip") {
                crate::log(format!("unknown package {} skipped", p.name));
            }
            known
        })
        .collect();
    if !packages.iter().any(|p| p.name == "RobloxApp.zip") {
        bail!("the package list has no RobloxApp.zip");
    }

    // Download, four at a time.
    let total: u64 = packages.iter().map(|p| p.packed_size).sum();
    let done = AtomicU64::new(0);
    let next = AtomicUsize::new(0);
    let failure: Mutex<Option<anyhow::Error>> = Mutex::new(None);
    let paths_out: Mutex<Vec<Option<PathBuf>>> = Mutex::new(vec![None; packages.len()]);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= packages.len() || failure.lock().unwrap().is_some() {
                    break;
                }
                let on_bytes = |n: u64| {
                    let now = done.fetch_add(n, Ordering::SeqCst).wrapping_add(n);
                    progress(now.min(total), total, "downloading");
                };
                match fetch_package(http, &base_url, &packages[i], &on_bytes) {
                    Ok(p) => paths_out.lock().unwrap()[i] = Some(p),
                    Err(e) => {
                        failure.lock().unwrap().get_or_insert(e);
                        break;
                    }
                }
            });
        }
    });
    if let Some(e) = failure.into_inner().unwrap() {
        return Err(e);
    }
    let zips = paths_out.into_inner().unwrap();

    // Unpack into a staging folder, then swap it in, so a half-finished install is never used.
    let staging = paths::versions().join(format!("{version}.partial"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    let unpack_total: u64 = packages.iter().map(|p| p.size).sum();
    let mut unpacked = 0u64;
    for (pkg, zip_path) in packages.iter().zip(zips.iter()) {
        let zip_path = zip_path.as_ref().ok_or_else(|| anyhow!("{} went missing", pkg.name))?;
        let dir = manifest::package_dir(&pkg.name).unwrap_or("");
        extract_zip(zip_path, &staging.join(dir), None).with_context(|| format!("unpacking {}", pkg.name))?;
        unpacked += pkg.size;
        progress(unpacked.min(unpack_total), unpack_total, "installing");
    }
    std::fs::write(staging.join("AppSettings.xml"), APP_SETTINGS)?;
    if !staging.join(PLAYER_EXE).exists() {
        bail!("the download did not contain {PLAYER_EXE}");
    }
    std::fs::write(staging.join(COMPLETE_MARKER), version)?;
    let _ = std::fs::remove_dir_all(&final_dir);
    std::fs::rename(&staging, &final_dir).context("moving the new version into place")?;
    let _ = std::fs::remove_dir_all(paths::downloads());
    Ok(final_dir)
}

/// Puts one original file back (used when a mod is removed) by downloading only the
/// package that owns it.
pub fn restore_file(http: &reqwest::blocking::Client, channel: &str, version: &str, rel_path: &str) -> anyhow::Result<()> {
    let (pkg_name, inner) =
        manifest::owning_package(rel_path).ok_or_else(|| anyhow!("{rel_path} does not belong to a known package"))?;
    let base_url = deployment::package_base(http, channel, version)?;
    let text = http.get(format!("{base_url}rbxPkgManifest.txt")).send()?.error_for_status()?.text()?;
    let pkg = manifest::parse(&text)?
        .into_iter()
        .find(|p| p.name == pkg_name)
        .ok_or_else(|| anyhow!("{pkg_name} is not in this version"))?;
    let zip_path = fetch_package(http, &base_url, &pkg, &|_| {})?;
    let dest = version_dir(version).join(manifest::package_dir(pkg_name).unwrap_or(""));
    let n = extract_zip(&zip_path, &dest, Some(&inner))?;
    let _ = std::fs::remove_file(&zip_path);
    if n == 0 {
        // Not an original Roblox file: the mod added it, so removing it is the whole job.
        let _ = std::fs::remove_file(version_dir(version).join(rel_path));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_paths_are_made_safe() {
        assert_eq!(safe_entry_path("content\\fonts\\Arial.ttf"), Some(PathBuf::from("content/fonts/Arial.ttf")));
        assert_eq!(safe_entry_path("a/./b.txt"), Some(PathBuf::from("a/b.txt")));
        assert_eq!(safe_entry_path("..\\..\\evil.exe"), None);
        assert_eq!(safe_entry_path("C:\\evil.exe"), None);
        assert_eq!(safe_entry_path("folder\\"), None);
    }

    #[test]
    fn extracts_backslash_zip_and_single_entries() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("t.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opt = zip::write::SimpleFileOptions::default();
            w.start_file("families\\Arial.json", opt).unwrap();
            w.write_all(b"{}").unwrap();
            w.start_file("Arial.ttf", opt).unwrap();
            w.write_all(b"font").unwrap();
            w.finish().unwrap();
        }
        let out = dir.path().join("out");
        assert_eq!(extract_zip(&zip_path, &out, None).unwrap(), 2);
        assert_eq!(std::fs::read(out.join("families").join("Arial.json")).unwrap(), b"{}");

        let one = dir.path().join("one");
        assert_eq!(extract_zip(&zip_path, &one, Some("families\\arial.json")).unwrap(), 1);
        assert!(!one.join("Arial.ttf").exists());
    }

    #[test]
    fn md5_matches_known_value() {
        assert_eq!(md5_bytes(b"hello"), "5d41402abc4b2a76b9719d911017c592");
    }
}
