//! Mods: plain file replacements. %LOCALAPPDATA%\Featherstrap\Modifications mirrors the
//! Roblox version folder; on launch every file in it is copied over the matching file.
//! Only content files (sounds, fonts, textures) make sense here; program files are refused.

use crate::{installer, paths};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

const STATE_FILE: &str = ".featherstrap-mods.json";
const CUSTOM_FONT: &str = "content\\fonts\\CustomFont.ttf";
const FAMILIES_DIR: &str = "content\\fonts\\families";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModFile {
    pub path: String,
    pub size_kb: u64,
}

#[derive(Serialize)]
pub struct ModsInfo {
    pub files: Vec<ModFile>,
    pub font: Option<String>,
    /// A cursor preset id, "custom", or None for Roblox's own cursor.
    pub cursor: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Applied {
    files: Vec<String>,
}

/// Normalises a relative path and refuses anything that leaves the folder, or that would
/// replace a program file or our own flag file.
pub fn safe_rel(rel: &str) -> anyhow::Result<PathBuf> {
    let p = Path::new(rel.trim_matches(['\\', '/']));
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(part) => out.push(part),
            _ => anyhow::bail!("\"{rel}\" is not a path inside the mods folder"),
        }
    }
    if out.as_os_str().is_empty() {
        anyhow::bail!("empty path");
    }
    let lower = out.to_string_lossy().to_lowercase();
    let ext = out.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ["exe", "dll", "sys", "bat", "cmd", "ps1", "lnk", "com", "scr", "msi"].contains(&ext.as_str()) {
        anyhow::bail!("program files can't be used as mods");
    }
    if lower.starts_with("clientsettings") {
        anyhow::bail!("flags are managed on the Flags page, not as a mod");
    }
    Ok(out)
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, base, out);
        } else if let Ok(rel) = p.strip_prefix(base) {
            out.push(rel.to_path_buf());
        }
    }
}

fn rel_string(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\")
}

fn font_name_file() -> PathBuf {
    paths::base().join("font_name.txt")
}

/// Shows this name for the custom font instead of its file name (used for library fonts).
pub fn set_font_label(name: &str) {
    let _ = std::fs::write(font_name_file(), name);
}

pub fn list() -> ModsInfo {
    let base = paths::mods();
    let mut rels = Vec::new();
    walk(&base, &base, &mut rels);
    rels.sort();
    let font_set = base.join(CUSTOM_FONT).exists();
    let files = rels
        .iter()
        .filter(|r| {
            // The font's generated family files are an implementation detail of "Font".
            let s = rel_string(r).to_lowercase();
            !(font_set && (s == CUSTOM_FONT.to_lowercase() || s.starts_with(&FAMILIES_DIR.to_lowercase())))
        })
        .map(|r| ModFile {
            path: rel_string(r),
            size_kb: base.join(r).metadata().map(|m| m.len().div_ceil(1024)).unwrap_or(0),
        })
        .collect();
    let font = font_set.then(|| {
        std::fs::read_to_string(font_name_file()).map(|s| s.trim().to_string()).unwrap_or_else(|_| "Custom font".into())
    });
    ModsInfo { files, font, cursor: crate::cursors::current() }
}

pub fn import(source: &Path, target_rel: &str) -> anyhow::Result<()> {
    let rel = safe_rel(target_rel)?;
    if !source.is_file() {
        anyhow::bail!("{} is not a file", source.display());
    }
    let dest = paths::mods().join(rel);
    std::fs::create_dir_all(dest.parent().unwrap())?;
    std::fs::copy(source, &dest)?;
    Ok(())
}

pub fn remove(rel: &str) -> anyhow::Result<()> {
    let rel = safe_rel(rel)?;
    let file = paths::mods().join(&rel);
    if file.exists() {
        std::fs::remove_file(&file)?;
    }
    // Tidy empty folders, but never the mods folder itself.
    let mut dir = file.parent().map(Path::to_path_buf);
    while let Some(d) = dir {
        if d == paths::mods() || std::fs::remove_dir(&d).is_err() {
            break;
        }
        dir = d.parent().map(Path::to_path_buf);
    }
    Ok(())
}

/// Rewrites one font family file so every face points at the custom font.
pub fn rewrite_family(json: &str) -> Option<String> {
    let mut v: serde_json::Value = serde_json::from_str(json).ok()?;
    let faces = v.get_mut("faces")?.as_array_mut()?;
    for face in faces {
        if let Some(obj) = face.as_object_mut() {
            obj.insert("assetId".into(), serde_json::Value::String("rbxasset://fonts/CustomFont.ttf".into()));
        }
    }
    serde_json::to_string_pretty(&v).ok()
}

/// Sets (or with None, removes) the custom font. Needs an installed version to read the
/// original family files from.
pub fn set_font(source: Option<&Path>, version_dir: Option<&Path>) -> anyhow::Result<()> {
    let mods = paths::mods();
    let families_out = mods.join(FAMILIES_DIR);
    let _ = std::fs::remove_dir_all(&families_out);
    let _ = std::fs::remove_file(mods.join(CUSTOM_FONT));
    let _ = std::fs::remove_file(font_name_file());
    let Some(source) = source else { return Ok(()) };

    let ext = source.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !["ttf", "otf"].contains(&ext.as_str()) {
        anyhow::bail!("choose a .ttf or .otf font file");
    }
    let version_dir = version_dir.ok_or_else(|| anyhow::anyhow!("launch Roblox once first, so its fonts are installed"))?;
    let families_in = version_dir.join(FAMILIES_DIR);
    std::fs::create_dir_all(&families_out)?;
    let mut n = 0;
    for e in std::fs::read_dir(&families_in)?.flatten() {
        let p = e.path();
        if p.extension().map(|x| x == "json").unwrap_or(false) {
            if let Some(out) = std::fs::read_to_string(&p).ok().and_then(|t| rewrite_family(&t)) {
                std::fs::write(families_out.join(e.file_name()), out)?;
                n += 1;
            }
        }
    }
    if n == 0 {
        anyhow::bail!("no font family files found in this Roblox version");
    }
    std::fs::copy(source, mods.join(CUSTOM_FONT))?;
    let name = source.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    std::fs::write(font_name_file(), name)?;
    Ok(())
}

fn writable(path: &Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
}

/// Copies the mods over the version folder. Files that were applied last time but are no
/// longer in the mods folder are handed to `restore` (which puts the original back).
/// Returns how many files were copied.
pub fn apply(version_dir: &Path, restore: &dyn Fn(&str) -> anyhow::Result<()>) -> anyhow::Result<usize> {
    let base = paths::mods();
    std::fs::create_dir_all(&base)?;
    let mut rels = Vec::new();
    walk(&base, &base, &mut rels);
    let wanted: Vec<String> = rels.iter().map(|r| rel_string(r)).filter(|r| safe_rel(r).is_ok()).collect();

    let state_path = version_dir.join(STATE_FILE);
    let previous: Applied =
        std::fs::read_to_string(&state_path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();

    let mut still_applied: Vec<String> = Vec::new();
    for old in &previous.files {
        if !wanted.iter().any(|w| w.eq_ignore_ascii_case(old)) {
            if let Err(e) = restore(old) {
                crate::log(format!("could not restore {old}: {e}"));
                still_applied.push(old.clone()); // try again next launch
            }
        }
    }

    let mut copied = 0;
    for rel in &wanted {
        let src = base.join(rel);
        let dst = version_dir.join(rel);
        let same = match (std::fs::read(&src), std::fs::read(&dst)) {
            (Ok(a), Ok(b)) => installer::md5_bytes(&a) == installer::md5_bytes(&b),
            _ => false,
        };
        if !same {
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            writable(&dst);
            std::fs::copy(&src, &dst)?;
            copied += 1;
        }
        still_applied.push(rel.clone());
    }
    std::fs::write(&state_path, serde_json::to_vec(&Applied { files: still_applied })?)?;
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_paths_are_checked() {
        assert!(safe_rel("content\\sounds\\ouch.ogg").is_ok());
        assert!(safe_rel("..\\outside.txt").is_err());
        assert!(safe_rel("C:\\Windows\\x.ogg").is_err());
        assert!(safe_rel("RobloxPlayerBeta.exe").is_err());
        assert!(safe_rel("some\\thing.dll").is_err());
        assert!(safe_rel("ClientSettings\\ClientAppSettings.json").is_err());
    }

    #[test]
    fn family_faces_point_at_the_custom_font() {
        let src = r#"{"name":"Arial","faces":[{"name":"Regular","weight":400,"style":"normal","assetId":"rbxasset://fonts/arial.ttf"},{"name":"Bold","weight":700,"style":"normal","assetId":"rbxasset://fonts/arialbd.ttf"}]}"#;
        let out = rewrite_family(src).unwrap();
        assert_eq!(out.matches("rbxasset://fonts/CustomFont.ttf").count(), 2);
        assert!(!out.contains("arialbd"));
        assert!(out.contains("\"weight\": 700"));
    }

    // The mods folder comes from FEATHERSTRAP_HOME, which is process-wide, so everything
    // that needs it lives in this one test.
    #[test]
    fn apply_copies_changed_files_and_restores_removed_ones() {
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("FEATHERSTRAP_HOME", home.path());
        let version = home.path().join("Versions").join("version-0123456789abcdef");
        std::fs::create_dir_all(version.join("content\\sounds")).unwrap();
        std::fs::write(version.join("content\\sounds\\ouch.ogg"), b"original").unwrap();

        let src = home.path().join("my.ogg");
        std::fs::write(&src, b"modded").unwrap();
        import(&src, "content\\sounds\\ouch.ogg").unwrap();
        assert_eq!(list().files.len(), 1);
        assert_eq!(list().files[0].path, "content\\sounds\\ouch.ogg");

        let never = |_: &str| -> anyhow::Result<()> { panic!("nothing to restore yet") };
        assert_eq!(apply(&version, &never).unwrap(), 1);
        assert_eq!(std::fs::read(version.join("content\\sounds\\ouch.ogg")).unwrap(), b"modded");
        // Second launch: identical file, nothing copied.
        assert_eq!(apply(&version, &never).unwrap(), 0);

        remove("content\\sounds\\ouch.ogg").unwrap();
        assert!(list().files.is_empty());
        let restored = std::sync::Mutex::new(Vec::new());
        let rec = |rel: &str| -> anyhow::Result<()> {
            restored.lock().unwrap().push(rel.to_string());
            Ok(())
        };
        assert_eq!(apply(&version, &rec).unwrap(), 0);
        assert_eq!(*restored.lock().unwrap(), vec!["content\\sounds\\ouch.ogg".to_string()]);
        // And it is not asked for again.
        assert_eq!(apply(&version, &never).unwrap(), 0);

        // Custom font: family files are rewritten, and hidden from the plain file list.
        std::fs::create_dir_all(version.join(FAMILIES_DIR)).unwrap();
        std::fs::write(
            version.join(FAMILIES_DIR).join("Arial.json"),
            r#"{"name":"Arial","faces":[{"name":"Regular","weight":400,"style":"normal","assetId":"rbxasset://fonts/arial.ttf"}]}"#,
        )
        .unwrap();
        let font = home.path().join("Comic.ttf");
        std::fs::write(&font, b"fontbytes").unwrap();
        set_font(Some(&font), Some(&version)).unwrap();
        let info = list();
        assert_eq!(info.font.as_deref(), Some("Comic.ttf"));
        assert!(info.files.is_empty());
        assert_eq!(apply(&version, &never).unwrap(), 2);
        assert!(std::fs::read_to_string(version.join(FAMILIES_DIR).join("Arial.json")).unwrap().contains("CustomFont.ttf"));
        set_font(None, Some(&version)).unwrap();
        assert!(list().font.is_none());
        std::env::remove_var("FEATHERSTRAP_HOME");
    }
}
