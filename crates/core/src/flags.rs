//! Fast flags. Since 29 Sept 2025 Roblox only reads an allowlist of client flags. Our own
//! presets use only those. Flags the user types in are written exactly as typed: Roblox
//! ignores the ones it does not allow (and says it takes no action over them), and its log
//! names each one it denied, which is how the Flags page reports the truth per flag.

use crate::config::{Config, Renderer};
use crate::paths;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FlagInfo {
    pub name: String,
    pub kind: String,
    pub group: String,
    pub description: String,
}

const BUILT_IN: &str = include_str!("../../../data/allowlist.json");

pub fn allowlist() -> Vec<FlagInfo> {
    if let Ok(text) = std::fs::read_to_string(paths::base().join("allowlist.json")) {
        if let Ok(list) = serde_json::from_str::<Vec<FlagInfo>>(text.trim_start_matches('\u{feff}')) {
            if !list.is_empty() {
                return list;
            }
        }
    }
    serde_json::from_str(BUILT_IN).expect("built-in allowlist is valid JSON")
}

/// Returns (flags that will be written, custom flag names that are not on the allowlist).
pub fn effective(config: &Config, allow: &[FlagInfo]) -> (BTreeMap<String, String>, Vec<String>) {
    let mut f: BTreeMap<String, String> = BTreeMap::new();
    if !config.flags_enabled {
        return (f, Vec::new());
    }
    let mut set = |k: &str, v: &str| {
        f.insert(k.to_string(), v.to_string());
    };
    let g = &config.graphics;
    if g.low_textures {
        set("DFFlagTextureQualityOverrideEnabled", "True");
        set("DFIntTextureQualityOverride", "0");
    }
    if g.no_msaa {
        set("FIntDebugForceMSAASamples", "1");
    }
    if g.hide_grass {
        set("FIntFRMMaxGrassDistance", "0");
        set("FIntFRMMinGrassDistance", "0");
    }
    if g.simplify_distant {
        set("DFIntCSGLevelOfDetailSwitchingDistance", "0");
        set("DFIntCSGLevelOfDetailSwitchingDistanceL12", "0");
        set("DFIntCSGLevelOfDetailSwitchingDistanceL23", "0");
        set("DFIntCSGLevelOfDetailSwitchingDistanceL34", "0");
    }
    if g.pause_voxelizer {
        set("DFFlagDebugPauseVoxelizer", "True");
    }
    match g.renderer {
        Renderer::Auto => {}
        Renderer::D3d11 => set("FFlagDebugGraphicsPreferD3D11", "True"),
        Renderer::Vulkan => set("FFlagDebugGraphicsPreferVulkan", "True"),
        Renderer::Opengl => set("FFlagDebugGraphicsPreferOpenGL", "True"),
    }
    if g.quality_level > 0 {
        set("DFIntDebugFRMQualityLevelOverride", &g.quality_level.min(21).to_string());
    }

    let mut ignored = Vec::new();
    for (name, value) in &config.custom_flags {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        if !valid_flag_name(name) {
            continue;
        }
        f.insert(name.to_string(), value.trim().to_string());
        if !allow.iter().any(|a| a.name == name) {
            ignored.push(name.to_string());
        }
    }
    (f, ignored)
}

/// Flag names are plain identifiers; anything else is a typo or worse.
pub fn valid_flag_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// What happened to the flags at the last launch: which names were written, and which of
/// them Roblox's own log said it denied.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LastLaunchFlags {
    pub written: Vec<String>,
    pub denied: Vec<String>,
    /// False until the watcher has read Roblox's log for that launch.
    pub checked: bool,
}

fn last_launch_file() -> std::path::PathBuf {
    paths::base().join("flags_last_launch.json")
}

impl LastLaunchFlags {
    pub fn load() -> LastLaunchFlags {
        std::fs::read_to_string(last_launch_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        let _ = std::fs::create_dir_all(paths::base());
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(last_launch_file(), b);
        }
    }
}

/// Custom flags Roblox will not use: denied in its log at the last launch if that launch
/// included them, otherwise judged by the allowlist.
pub fn ignored_custom(config: &Config, allow: &[FlagInfo], last: &LastLaunchFlags) -> Vec<String> {
    config
        .custom_flags
        .keys()
        .map(|n| n.trim().to_string())
        .filter(|n| valid_flag_name(n))
        .filter(|n| {
            if last.checked && last.written.contains(n) {
                last.denied.contains(n)
            } else {
                !allow.iter().any(|a| &a.name == n)
            }
        })
        .collect()
}

/// The result of reading a flag list someone pasted or picked as a file.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Import {
    pub flags: BTreeMap<String, String>,
    /// Entries left out, each with the reason, for showing to the user.
    pub skipped: Vec<String>,
}

const IMPORT_LIMIT: usize = 5000;

/// Reads the JSON every flag tool uses: one object of name → value. Values may be
/// strings, numbers or true/false; they are stored the way Roblox's file spells them.
pub fn parse_import(text: &str) -> anyhow::Result<Import> {
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        anyhow::bail!("There is nothing to import yet. Paste a flag list or choose a file.");
    }
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| anyhow::anyhow!("That isn't valid JSON (line {}, column {}).", e.line(), e.column()))?;
    let serde_json::Value::Object(map) = value else {
        anyhow::bail!("A flag list is one JSON object, like {{\"FFlagExample\": \"True\"}}.");
    };
    let mut out = Import::default();
    for (name, v) in map {
        let name = name.trim().to_string();
        if !valid_flag_name(&name) {
            out.skipped.push(format!("{name}: not a flag name"));
            continue;
        }
        let value = match v {
            serde_json::Value::String(s) => s.trim().to_string(),
            serde_json::Value::Bool(b) => if b { "True" } else { "False" }.to_string(),
            serde_json::Value::Number(n) => n.to_string(),
            _ => {
                out.skipped.push(format!("{name}: the value is not text, a number or true/false"));
                continue;
            }
        };
        if value.len() > 4096 {
            out.skipped.push(format!("{name}: the value is too long"));
            continue;
        }
        if out.flags.len() >= IMPORT_LIMIT {
            out.skipped.push(format!("{name}: over the limit of {IMPORT_LIMIT} flags"));
            continue;
        }
        out.flags.insert(name, value);
    }
    Ok(out)
}

/// The same JSON shape, for saving or copying.
pub fn export_json(flags: &BTreeMap<String, String>) -> String {
    serde_json::to_string_pretty(flags).unwrap_or_else(|_| "{}".into())
}

/// Writes {version}\ClientSettings\ClientAppSettings.json. An empty set removes the file.
pub fn write(version_dir: &Path, flags: &BTreeMap<String, String>) -> anyhow::Result<()> {
    let dir = version_dir.join("ClientSettings");
    let file = dir.join("ClientAppSettings.json");
    if flags.is_empty() {
        let _ = std::fs::remove_file(&file);
        return Ok(());
    }
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&file, serde_json::to_vec_pretty(flags)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Preset;

    fn builtin() -> Vec<FlagInfo> {
        serde_json::from_str(BUILT_IN).unwrap()
    }

    #[test]
    fn allowlist_has_the_18_flags() {
        assert_eq!(builtin().len(), 18);
    }

    #[test]
    fn featherweight_writes_only_allowlisted_flags() {
        let allow = builtin();
        let (flags, ignored) = effective(&Config::default(), &allow);
        assert!(ignored.is_empty());
        assert_eq!(flags["DFIntTextureQualityOverride"], "0");
        assert_eq!(flags["FIntDebugForceMSAASamples"], "1");
        assert_eq!(flags["DFIntDebugFRMQualityLevelOverride"], "1");
        // The presets themselves never go outside the allowlist.
        assert!(flags.keys().all(|k| allow.iter().any(|a| &a.name == k)));
    }

    #[test]
    fn custom_flags_are_written_as_typed_and_unlisted_ones_reported() {
        let mut c = Config::default();
        c.custom_flags.insert("DFIntTaskSchedulerTargetFps".into(), "9999".into());
        c.custom_flags.insert("FFlagDebugSkyGray".into(), "True".into());
        c.custom_flags.insert("not a flag\"}".into(), "x".into());
        let allow = builtin();
        let (flags, unlisted) = effective(&c, &allow);
        assert_eq!(flags["DFIntTaskSchedulerTargetFps"], "9999");
        assert_eq!(flags["FFlagDebugSkyGray"], "True");
        assert!(!flags.keys().any(|k| k.contains(' ')));
        assert_eq!(unlisted, vec!["DFIntTaskSchedulerTargetFps".to_string()]);

        // Before any launch the allowlist decides; afterwards Roblox's own log does.
        let none = LastLaunchFlags::default();
        assert_eq!(ignored_custom(&c, &allow, &none), vec!["DFIntTaskSchedulerTargetFps".to_string()]);
        let accepted_now = LastLaunchFlags {
            written: vec!["DFIntTaskSchedulerTargetFps".into(), "FFlagDebugSkyGray".into()],
            denied: vec![],
            checked: true,
        };
        assert!(ignored_custom(&c, &allow, &accepted_now).is_empty());
        let denied = LastLaunchFlags { denied: vec!["FFlagDebugSkyGray".into()], ..accepted_now };
        assert_eq!(ignored_custom(&c, &allow, &denied), vec!["FFlagDebugSkyGray".to_string()]);
    }

    #[test]
    fn import_accepts_the_usual_json_and_explains_what_it_skipped() {
        let got = parse_import(
            "\u{feff} {\"FFlagDebugSkyGray\": true, \"DFIntTaskSchedulerTargetFps\": 9999, \"FIntX\": \" 12 \", \"bad name\": \"1\", \"FFlagNested\": {\"a\": 1}, \"FStringEmpty\": \"\"}",
        )
        .unwrap();
        assert_eq!(got.flags["FFlagDebugSkyGray"], "True");
        assert_eq!(got.flags["DFIntTaskSchedulerTargetFps"], "9999");
        assert_eq!(got.flags["FIntX"], "12");
        assert_eq!(got.flags["FStringEmpty"], "");
        assert_eq!(got.flags.len(), 4);
        assert_eq!(got.skipped.len(), 2);
        assert!(got.skipped.iter().any(|s| s.starts_with("bad name")));

        assert!(parse_import("").is_err());
        assert!(parse_import("[1,2]").unwrap_err().to_string().contains("one JSON object"));
        assert!(parse_import("{\"a\": ").unwrap_err().to_string().contains("valid JSON"));

        // Export then import gives the same list back.
        let again = parse_import(&export_json(&got.flags)).unwrap();
        assert_eq!(again.flags, got.flags);
        assert!(again.skipped.is_empty());
    }

    #[test]
    fn switching_flags_off_writes_nothing() {
        let mut c = Config::default();
        c.custom_flags.insert("FFlagDebugSkyGray".into(), "True".into());
        c.flags_enabled = false;
        let (flags, unlisted) = effective(&c, &builtin());
        assert!(flags.is_empty() && unlisted.is_empty());
    }

    #[test]
    fn off_preset_writes_nothing_and_removes_the_file() {
        let mut c = Config::default();
        c.apply_preset(Preset::Off);
        let (flags, _) = effective(&c, &builtin());
        assert!(flags.is_empty());

        let dir = tempfile::tempdir().unwrap();
        let mut some = BTreeMap::new();
        some.insert("FFlagDebugSkyGray".to_string(), "True".to_string());
        write(dir.path(), &some).unwrap();
        let file = dir.path().join("ClientSettings").join("ClientAppSettings.json");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"FFlagDebugSkyGray\": \"True\""));
        write(dir.path(), &flags).unwrap();
        assert!(!file.exists());
    }
}
