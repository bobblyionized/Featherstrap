use crate::paths;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    /// Featherweight plus a lower screen resolution while playing.
    Maximum,
    Featherweight,
    Balanced,
    Off,
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Renderer {
    Auto,
    D3d11,
    Vulkan,
    Opengl,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Graphics {
    pub low_textures: bool,
    pub no_msaa: bool,
    pub hide_grass: bool,
    pub simplify_distant: bool,
    pub pause_voxelizer: bool,
    pub renderer: Renderer,
    /// 0 = choose in game, otherwise 1..=21.
    pub quality_level: u32,
    /// 60, 120, 144, 240, or 0 for no limit.
    pub frame_cap: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    pub high_priority: bool,
    pub power_mode: bool,
    pub eco_apps: Vec<String>,
    /// Process names frozen (suspended) while Roblox runs, so their memory stays out of RAM.
    pub pause_apps: Vec<String>,
    pub disable_fso: bool,
    pub lower_resolution: Option<Resolution>,
    pub clean_logs: bool,
    /// Turn Windows Game Mode on for the session (some tweak packs switch it off).
    pub game_mode: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Overlay {
    pub enabled: bool,
    pub corner: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MotionBlur {
    pub enabled: bool,
    pub strength: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub channel: String,
    pub preset: Preset,
    pub graphics: Graphics,
    pub session: Session,
    pub custom_flags: BTreeMap<String, String>,
    /// Off = Featherstrap writes no flag file at all (and removes the one it wrote).
    pub flags_enabled: bool,
    /// Leaving a game closes Roblox and reopens Featherstrap on its Home page.
    pub return_home: bool,
    pub multi_instance: bool,
    pub overlay: Overlay,
    pub motion_blur: MotionBlur,
    /// The texture pack (look): its id from data/packs.json. Drives the screen effect the
    /// overlay draws, and a graphics flavour applied at launch.
    pub pack: String,
}

impl Default for Graphics {
    fn default() -> Self {
        preset_graphics(Preset::Featherweight)
    }
}
impl Default for Session {
    fn default() -> Self {
        preset_session(Preset::Featherweight, &Session::empty())
    }
}
impl Default for Overlay {
    fn default() -> Self {
        Overlay { enabled: false, corner: "bottom-left".into() }
    }
}
impl Default for MotionBlur {
    fn default() -> Self {
        MotionBlur { enabled: false, strength: 0.5 }
    }
}
impl Default for Config {
    fn default() -> Self {
        Config {
            channel: "production".into(),
            preset: Preset::Featherweight,
            graphics: Graphics::default(),
            session: Session::default(),
            custom_flags: BTreeMap::new(),
            flags_enabled: true,
            return_home: true,
            multi_instance: false,
            overlay: Overlay::default(),
            motion_blur: MotionBlur::default(),
            pack: crate::packs::DEFAULT_PACK.into(),
        }
    }
}

impl Session {
    fn empty() -> Session {
        Session {
            high_priority: false,
            power_mode: false,
            eco_apps: vec![],
            pause_apps: vec![],
            disable_fso: false,
            lower_resolution: None,
            clean_logs: false,
            game_mode: false,
        }
    }
}

pub fn preset_graphics(p: Preset) -> Graphics {
    match p {
        Preset::Maximum => Graphics {
            low_textures: true,
            no_msaa: true,
            hide_grass: true,
            simplify_distant: true,
            pause_voxelizer: false,
            renderer: Renderer::D3d11,
            quality_level: 1,
            frame_cap: 0,
        },
        Preset::Featherweight | Preset::Custom => Graphics {
            low_textures: true,
            no_msaa: true,
            hide_grass: true,
            simplify_distant: true,
            pause_voxelizer: false,
            renderer: Renderer::D3d11,
            quality_level: 1,
            frame_cap: 240,
        },
        Preset::Balanced => Graphics {
            low_textures: true,
            no_msaa: true,
            hide_grass: false,
            simplify_distant: false,
            pause_voxelizer: false,
            renderer: Renderer::Auto,
            quality_level: 0,
            frame_cap: 240,
        },
        Preset::Off => Graphics {
            low_textures: false,
            no_msaa: false,
            hide_grass: false,
            simplify_distant: false,
            pause_voxelizer: false,
            renderer: Renderer::Auto,
            quality_level: 0,
            frame_cap: 240,
        },
    }
}

/// The chosen background apps are personal, so the "on" presets keep whatever the user
/// already picked. "Off" clears them. Only Maximum lowers the screen resolution.
pub fn preset_session(p: Preset, current: &Session) -> Session {
    match p {
        // The one thing Maximum adds: fewer pixels to draw. On integrated graphics that
        // is the largest single saving there is.
        Preset::Maximum => Session {
            high_priority: true,
            power_mode: true,
            eco_apps: current.eco_apps.clone(),
            pause_apps: current.pause_apps.clone(),
            disable_fso: false,
            lower_resolution: crate::session::aggressive_low_resolution().or(current.lower_resolution),
            clean_logs: true,
            game_mode: true,
        },
        Preset::Featherweight | Preset::Custom => Session {
            high_priority: true,
            power_mode: true,
            eco_apps: current.eco_apps.clone(),
            pause_apps: current.pause_apps.clone(),
            disable_fso: false,
            lower_resolution: None,
            clean_logs: true,
            game_mode: true,
        },
        Preset::Balanced => Session {
            high_priority: true,
            power_mode: true,
            eco_apps: current.eco_apps.clone(),
            pause_apps: current.pause_apps.clone(),
            disable_fso: false,
            lower_resolution: None,
            clean_logs: false,
            game_mode: true,
        },
        Preset::Off => Session::empty(),
    }
}

impl Config {
    pub fn load() -> Config {
        let Ok(text) = std::fs::read_to_string(paths::config_file()) else {
            return Config::default();
        };
        // A BOM would make serde reject the file; strip it rather than lose the settings.
        let text = text.trim_start_matches('\u{feff}');
        serde_json::from_str(text).unwrap_or_else(|e| {
            crate::log(format!("config.json unreadable ({e}); using defaults"));
            Config::default()
        })
    }

    pub fn save(&self) -> anyhow::Result<()> {
        std::fs::create_dir_all(paths::base())?;
        let tmp = paths::config_file().with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.sanitized())?)?;
        std::fs::rename(&tmp, paths::config_file())?;
        Ok(())
    }

    pub fn apply_preset(&mut self, p: Preset) {
        if p == Preset::Custom {
            return;
        }
        self.graphics = preset_graphics(p);
        self.session = preset_session(p, &self.session);
        // "Everything, looks be damned": Maximum forces the lightest look and turns the
        // overlay's own extras off, so nothing is drawn over the game.
        if p == Preset::Maximum {
            self.pack = "potato".into();
            self.motion_blur.enabled = false;
            self.overlay.enabled = false;
        }
        self.preset = p;
    }

    /// Clamps values that came from the UI or a hand-edited file.
    pub fn sanitized(&self) -> Config {
        let mut c = self.clone();
        c.graphics.quality_level = c.graphics.quality_level.min(21);
        // 0 means no limit. 240 is the highest cap Roblox officially supports, so it is
        // the fallback for anything unexpected.
        if ![0, 60, 120, 144, 240].contains(&c.graphics.frame_cap) {
            c.graphics.frame_cap = 240;
        }
        c.motion_blur.strength = if c.motion_blur.strength.is_finite() {
            c.motion_blur.strength.clamp(0.1, 0.9)
        } else {
            0.5
        };
        c.channel = c.channel.trim().to_string();
        if c.channel.is_empty() || !c.channel.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
            c.channel = "production".into();
        }
        if !["top-left", "top-right", "bottom-left", "bottom-right"].contains(&c.overlay.corner.as_str()) {
            c.overlay.corner = "bottom-left".into();
        }
        if !crate::packs::exists(&c.pack) {
            c.pack = crate::packs::DEFAULT_PACK.into();
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_camel_case_and_round_trips() {
        let c = Config::default();
        let s = serde_json::to_string(&c).unwrap();
        assert!(s.contains("\"lowTextures\""));
        assert!(s.contains("\"motionBlur\""));
        assert!(s.contains("\"preset\":\"featherweight\""));
        assert!(serde_json::to_string(&Preset::Maximum).unwrap().contains("maximum"));
        assert!(s.contains("\"renderer\":\"d3d11\""));
        let back: Config = serde_json::from_str(&s).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let c: Config = serde_json::from_str(r#"{"channel":"production","graphics":{"hideGrass":false}}"#).unwrap();
        assert!(!c.graphics.hide_grass);
        assert!(c.graphics.low_textures);
        assert_eq!(c.motion_blur.strength, 0.5);
    }

    #[test]
    fn presets_keep_personal_choices_except_off() {
        let mut c = Config::default();
        c.session.eco_apps = vec!["chrome.exe".into()];
        c.session.pause_apps = vec!["brave.exe".into()];
        c.apply_preset(Preset::Featherweight);
        assert_eq!(c.session.eco_apps, vec!["chrome.exe".to_string()]);
        assert_eq!(c.session.pause_apps, vec!["brave.exe".to_string()]);
        assert!(c.session.lower_resolution.is_none());
        assert!(c.session.game_mode);
        c.apply_preset(Preset::Maximum);
        assert_eq!(c.preset, Preset::Maximum);
        assert_eq!(c.sanitized().graphics.frame_cap, 0);
        assert_eq!(c.session.pause_apps, vec!["brave.exe".to_string()]);
        // Whatever Maximum picks must be a real, smaller mode of this screen.
        if let (Some(low), Some((w, h, _))) = (c.session.lower_resolution, crate::session::current_resolution()) {
            assert!(low.width * low.height < w * h);
            assert!(crate::session::display_modes().contains(&low));
        }
        c.apply_preset(Preset::Off);
        assert!(c.session.eco_apps.is_empty());
        assert!(c.session.pause_apps.is_empty());
        assert!(c.session.lower_resolution.is_none());
        assert!(!c.graphics.low_textures);
    }

    #[test]
    fn sanitize_clamps() {
        let mut c = Config::default();
        c.motion_blur.strength = 7.0;
        c.graphics.frame_cap = 999;
        c.channel = "../evil".into();
        let s = c.sanitized();
        assert_eq!(s.motion_blur.strength, 0.9);
        assert_eq!(s.graphics.frame_cap, 240);
        assert_eq!(s.channel, "production");
    }
}
