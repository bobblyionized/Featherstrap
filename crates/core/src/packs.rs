//! Texture packs: a named look made of three parts, none of which touch the Roblox
//! process. A pack can carry (1) a graphics flavour, written as allowlisted flags and
//! Roblox's own settings before launch; (2) a texture set copied into the mods folder;
//! and (3) a screen-effect profile the overlay draws over the game, live, the same way it
//! draws motion blur. The effect profile is the part that changes instantly in game.

use crate::config::Graphics;
use crate::paths;
use serde::{Deserialize, Serialize};

const BUILT_IN: &str = include_str!("../../../data/packs.json");
pub const DEFAULT_PACK: &str = "classic";

/// Post-process settings, all centred so every default is "do nothing".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EffectProfile {
    /// Brightness, in rough stops. 0 = unchanged.
    pub exposure: f32,
    pub contrast: f32,
    /// -1 = greyscale, 0 = unchanged, +1 = very saturated.
    pub saturation: f32,
    /// -1 = cold, 0 = neutral, +1 = warm.
    pub temperature: f32,
    /// A small colour push added everywhere.
    pub tint: [f32; 3],
    pub vignette: f32,
    pub sharpen: f32,
    /// Glow strength. 0 = off (and then the overlay skips the bloom passes).
    pub bloom: f32,
    /// Only pixels brighter than this glow.
    pub bloom_threshold: f32,
    /// A soft full-frame haze, standing in for depth of field.
    pub softness: f32,
    pub grain: f32,
}

impl Default for EffectProfile {
    fn default() -> Self {
        EffectProfile {
            exposure: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            temperature: 0.0,
            tint: [0.0, 0.0, 0.0],
            vignette: 0.0,
            sharpen: 0.0,
            bloom: 0.0,
            bloom_threshold: 0.7,
            softness: 0.0,
            grain: 0.0,
        }
    }
}

impl EffectProfile {
    /// True when the profile would visibly change nothing, so the overlay can skip all
    /// post-processing for it.
    pub fn is_identity(&self) -> bool {
        *self == EffectProfile::default()
            || (self.exposure == 0.0
                && self.contrast == 0.0
                && self.saturation == 0.0
                && self.temperature == 0.0
                && self.tint == [0.0, 0.0, 0.0]
                && self.vignette == 0.0
                && self.sharpen == 0.0
                && self.bloom == 0.0
                && self.softness == 0.0
                && self.grain == 0.0)
    }

    /// How many drawing passes this needs: 1 for plain grading, more for bloom.
    pub fn passes(&self) -> u32 {
        if self.is_identity() {
            0
        } else if self.bloom > 0.0 {
            4
        } else {
            1
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PackGraphics {
    pub low_textures: Option<bool>,
    pub no_msaa: Option<bool>,
    pub hide_grass: Option<bool>,
    pub simplify_distant: Option<bool>,
    pub pause_voxelizer: Option<bool>,
    pub quality_level: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pack {
    pub id: String,
    pub name: String,
    /// 0 (most potato) to 10 (max quality), for ordering.
    pub tier: u32,
    /// "free" | "light" | "medium" | "heavy": the rough FPS cost of its effects.
    pub cost: String,
    pub description: String,
    #[serde(default)]
    pub graphics: Option<PackGraphics>,
    /// "none" | "potato".
    #[serde(default)]
    pub textures: String,
    #[serde(default)]
    pub effect: EffectProfile,
}

/// Every pack, lowest tier first. A packs.json next to config.json overrides the built-in
/// list, so the set can grow without an app update.
pub fn all() -> Vec<Pack> {
    let text = std::fs::read_to_string(paths::base().join("packs.json"))
        .ok()
        .filter(|t| serde_json::from_str::<Vec<Pack>>(t.trim_start_matches('\u{feff}')).is_ok())
        .unwrap_or_else(|| BUILT_IN.to_string());
    let mut packs: Vec<Pack> = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default();
    packs.sort_by_key(|p| p.tier);
    packs
}

pub fn get(id: &str) -> Option<Pack> {
    all().into_iter().find(|p| p.id == id)
}

pub fn exists(id: &str) -> bool {
    all().iter().any(|p| p.id == id)
}

/// The graphics a pack asks for, laid over the user's current graphics. Fields the pack
/// leaves out keep the user's value.
pub fn graphics_for(pack: &Pack, base: &Graphics) -> Graphics {
    let mut g = base.clone();
    if let Some(o) = &pack.graphics {
        if let Some(v) = o.low_textures {
            g.low_textures = v;
        }
        if let Some(v) = o.no_msaa {
            g.no_msaa = v;
        }
        if let Some(v) = o.hide_grass {
            g.hide_grass = v;
        }
        if let Some(v) = o.simplify_distant {
            g.simplify_distant = v;
        }
        if let Some(v) = o.pause_voxelizer {
            g.pause_voxelizer = v;
        }
        if let Some(v) = o.quality_level {
            g.quality_level = v.min(21);
        }
    }
    g
}

pub fn effect_for(id: &str) -> EffectProfile {
    get(id).map(|p| p.effect).unwrap_or_default()
}

// ---------- the live selection the overlay reads ----------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PackState {
    pub pack: String,
    pub motion_blur: bool,
    pub blur_strength: f32,
    /// The effect profile for `pack`, copied here so the overlay needs only this one file.
    pub effect: EffectProfile,
}

fn state_file() -> std::path::PathBuf {
    paths::base().join("pack_state.json")
}

/// Writes the live state the in-game panel acts on. The overlay watches this file and
/// switches its screen effect and motion blur without a relaunch.
pub fn write_state(pack: &str, motion_blur: bool, blur_strength: f32) {
    let state = PackState { pack: pack.to_string(), motion_blur, blur_strength, effect: effect_for(pack) };
    let _ = std::fs::create_dir_all(paths::base());
    if let Ok(bytes) = serde_json::to_vec_pretty(&state) {
        let tmp = state_file().with_extension("json.tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, state_file());
        }
    }
}

pub fn read_state() -> Option<PackState> {
    serde_json::from_str(&std::fs::read_to_string(state_file()).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_packs_span_potato_to_max() {
        let packs = all();
        assert!(packs.len() >= 11);
        assert_eq!(packs.first().unwrap().id, "potato");
        assert_eq!(packs.last().unwrap().id, "max");
        assert!(packs.windows(2).all(|w| w[0].tier <= w[1].tier));
        assert!(exists("dreamy") && exists("classic") && !exists("nope"));
        // Every pack names a real cost and texture set.
        for p in &packs {
            assert!(["free", "light", "medium", "heavy"].contains(&p.cost.as_str()), "{} cost", p.id);
            assert!(["none", "potato"].contains(&p.textures.as_str()), "{} textures", p.id);
        }
    }

    #[test]
    fn free_packs_do_no_post_processing_and_heavy_ones_bloom() {
        assert_eq!(effect_for("classic").passes(), 0);
        assert!(effect_for("potato").is_identity());
        assert_eq!(effect_for("crisp").passes(), 1);
        assert_eq!(effect_for("max").passes(), 4);
        assert!(effect_for("dreamy").bloom > 0.0);
        assert!(effect_for("nope").is_identity());
    }

    #[test]
    fn pack_graphics_override_only_their_own_fields() {
        let base = Graphics { low_textures: false, quality_level: 5, hide_grass: false, ..Graphics::default() };
        let max = graphics_for(&get("max").unwrap(), &base);
        assert_eq!(max.quality_level, 21);
        assert!(!max.low_textures);
        let crisp = graphics_for(&get("crisp").unwrap(), &base); // no graphics block
        assert_eq!(crisp.quality_level, 5);
        assert!(!crisp.hide_grass);
        let potato = graphics_for(&get("potato").unwrap(), &base);
        assert_eq!(potato.quality_level, 1);
        assert!(potato.low_textures && potato.hide_grass && potato.pause_voxelizer);
    }

    #[test]
    fn effect_profile_json_is_camel_case_and_round_trips() {
        let e = effect_for("dreamy");
        let s = serde_json::to_string(&e).unwrap();
        assert!(s.contains("\"bloomThreshold\""));
        let back: EffectProfile = serde_json::from_str(&s).unwrap();
        assert_eq!(back, e);
        // Missing fields default to identity.
        let partial: EffectProfile = serde_json::from_str("{\"saturation\":0.5}").unwrap();
        assert_eq!(partial.saturation, 0.5);
        assert_eq!(partial.bloom, 0.0);
    }
}
