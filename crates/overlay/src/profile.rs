//! The public look types: the screen-effect profile the overlay grades each frame with,
//! the pack list the in-game panel offers, and the live-state file the watcher writes.
//!
//! These mirror `fs_core::packs` field for field (same camelCase JSON), but the overlay
//! keeps its own copy so it depends on nothing but `serde`: it reads `pack_state.json`
//! straight into [`PackState`] and is handed the [`PackInfo`] list through `Options`.
//!
//! Pure data and arithmetic, no Windows calls: see the tests at the bottom.

use serde::{Deserialize, Serialize};

/// A screen-effect profile applied over the game, exactly the way motion blur is: one
/// grading pass (plus bloom passes when `bloom > 0`) on each captured frame before present.
///
/// Every field is centred so that all-zero (with the default `bloom_threshold`) is the
/// identity: it changes nothing and the overlay does no effect passes at all. This is the
/// exact JSON the watcher writes, in camelCase, with missing fields defaulting to identity.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EffectProfile {
    /// Brightness, in rough stops. 0 = unchanged.
    pub exposure: f32,
    /// Contrast around mid-grey. 0 = unchanged.
    pub contrast: f32,
    /// -1 = greyscale, 0 = unchanged, +1 = very saturated.
    pub saturation: f32,
    /// -1 = cool, 0 = neutral, +1 = warm (white-balance style).
    pub temperature: f32,
    /// A small RGB push added everywhere.
    pub tint: [f32; 3],
    /// Darkening towards the frame's corners, 0..1.
    pub vignette: f32,
    /// Unsharp amount, 0..1.
    pub sharpen: f32,
    /// Glow strength, 0..1. 0 = off (and then the overlay skips the bloom passes).
    pub bloom: f32,
    /// Only pixels brighter than this (luminance 0..1) bloom.
    pub bloom_threshold: f32,
    /// A soft full-frame haze, a cheap depth-of-field stand-in, 0..1.
    pub softness: f32,
    /// Animated film grain, 0..1.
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
    /// The identity profile (does nothing).
    pub fn identity() -> Self {
        Self::default()
    }

    /// True when the profile would visibly change nothing, so the overlay can skip every
    /// post-process pass for it. `bloom_threshold` alone never makes a profile active: it
    /// only matters when `bloom > 0`.
    pub fn is_identity(&self) -> bool {
        self.exposure == 0.0
            && self.contrast == 0.0
            && self.saturation == 0.0
            && self.temperature == 0.0
            && self.tint == [0.0, 0.0, 0.0]
            && self.vignette == 0.0
            && self.sharpen == 0.0
            && self.bloom == 0.0
            && self.softness == 0.0
            && self.grain == 0.0
    }

    /// Whether this profile needs the bloom bright-pass and blur passes.
    pub fn has_bloom(&self) -> bool {
        self.bloom > 0.0
    }

    /// A profile `t` of the way from `self` to `other` (t clamped to 0..1). Used for the
    /// short crossfade when the pack changes, so a switch ramps instead of popping.
    pub fn lerp(&self, other: &EffectProfile, t: f32) -> EffectProfile {
        let t = t.clamp(0.0, 1.0);
        let m = |a: f32, b: f32| a + (b - a) * t;
        EffectProfile {
            exposure: m(self.exposure, other.exposure),
            contrast: m(self.contrast, other.contrast),
            saturation: m(self.saturation, other.saturation),
            temperature: m(self.temperature, other.temperature),
            tint: [m(self.tint[0], other.tint[0]), m(self.tint[1], other.tint[1]), m(self.tint[2], other.tint[2])],
            vignette: m(self.vignette, other.vignette),
            sharpen: m(self.sharpen, other.sharpen),
            bloom: m(self.bloom, other.bloom),
            // Blend the threshold only while both sides actually bloom; otherwise keep the
            // blooming side's threshold so a fade in/out does not drift the cutoff.
            bloom_threshold: if self.bloom > 0.0 && other.bloom > 0.0 {
                m(self.bloom_threshold, other.bloom_threshold)
            } else if other.bloom > 0.0 {
                other.bloom_threshold
            } else {
                self.bloom_threshold
            },
            softness: m(self.softness, other.softness),
            grain: m(self.grain, other.grain),
        }
    }
}

/// One entry of the pack list the in-game panel shows: what to display and the effect to
/// apply (and copy into `pack_state.json`) when it is picked.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackInfo {
    pub id: String,
    pub name: String,
    /// "free" | "light" | "medium" | "heavy": drives the cost dot's colour.
    pub cost: String,
    #[serde(default)]
    pub effect: EffectProfile,
}

/// The live selection the watcher writes to `pack_state.json` and the overlay watches:
/// which pack is current, whether motion blur is on and how strong, and the effect profile
/// for that pack (copied in so the overlay needs only this one file).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PackState {
    pub pack: String,
    pub motion_blur: bool,
    pub blur_strength: f32,
    pub effect: EffectProfile,
}

impl PackState {
    /// Parse `pack_state.json` bytes, tolerating a BOM and missing fields (which default to
    /// identity / off).
    pub fn parse(text: &str) -> Option<PackState> {
        serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_identity_and_does_nothing() {
        let id = EffectProfile::identity();
        assert!(id.is_identity());
        assert!(!id.has_bloom());
        // The documented neutral threshold does not make it active.
        assert_eq!(id.bloom_threshold, 0.7);
    }

    #[test]
    fn any_single_live_field_makes_it_active() {
        for set in [
            |p: &mut EffectProfile| p.exposure = 0.2,
            |p: &mut EffectProfile| p.contrast = 0.1,
            |p: &mut EffectProfile| p.saturation = -0.5,
            |p: &mut EffectProfile| p.temperature = 0.3,
            |p: &mut EffectProfile| p.tint = [0.0, 0.01, 0.0],
            |p: &mut EffectProfile| p.vignette = 0.3,
            |p: &mut EffectProfile| p.sharpen = 0.2,
            |p: &mut EffectProfile| p.bloom = 0.4,
            |p: &mut EffectProfile| p.softness = 0.1,
            |p: &mut EffectProfile| p.grain = 0.05,
        ] {
            let mut p = EffectProfile::identity();
            set(&mut p);
            assert!(!p.is_identity(), "field should make the profile active: {p:?}");
        }
        // The threshold on its own, with no bloom, stays identity.
        let mut only_threshold = EffectProfile::identity();
        only_threshold.bloom_threshold = 0.2;
        assert!(only_threshold.is_identity());
    }

    #[test]
    fn camel_case_json_parses_and_missing_fields_default_to_identity() {
        // The exact shape the watcher writes.
        let json = r#"{
            "pack": "max",
            "motionBlur": true,
            "blurStrength": 0.7,
            "effect": { "bloom": 0.72, "bloomThreshold": 0.62, "saturation": 0.3, "sharpen": 0.35 }
        }"#;
        let state = PackState::parse(json).expect("parses");
        assert_eq!(state.pack, "max");
        assert!(state.motion_blur);
        assert!((state.blur_strength - 0.7).abs() < 1e-6);
        assert!((state.effect.bloom - 0.72).abs() < 1e-6);
        assert!((state.effect.bloom_threshold - 0.62).abs() < 1e-6);
        // Fields absent from the JSON default to identity.
        assert_eq!(state.effect.exposure, 0.0);
        assert_eq!(state.effect.vignette, 0.0);
        assert_eq!(state.effect.grain, 0.0);
        assert!(!state.effect.is_identity());
    }

    #[test]
    fn empty_and_missing_everything_is_identity_and_off() {
        let state = PackState::parse("{}").expect("empty object parses");
        assert_eq!(state.pack, "");
        assert!(!state.motion_blur);
        assert_eq!(state.blur_strength, 0.0);
        assert!(state.effect.is_identity());
        // An empty effect object too.
        let only_effect = PackState::parse(r#"{"effect":{}}"#).expect("parses");
        assert!(only_effect.effect.is_identity());
        // A leading BOM is tolerated.
        assert!(PackState::parse("\u{feff}{}").is_some());
        // Garbage is rejected, not panicked on.
        assert!(PackState::parse("not json").is_none());
    }

    #[test]
    fn lerp_interpolates_every_field_and_clamps_t() {
        let a = EffectProfile::identity();
        let mut b = EffectProfile::identity();
        b.exposure = 1.0;
        b.saturation = 0.5;
        b.tint = [0.2, 0.4, 0.6];
        let mid = a.lerp(&b, 0.5);
        assert!((mid.exposure - 0.5).abs() < 1e-6);
        assert!((mid.saturation - 0.25).abs() < 1e-6);
        assert!((mid.tint[2] - 0.3).abs() < 1e-6);
        // t clamps.
        assert_eq!(a.lerp(&b, -1.0), a);
        assert_eq!(a.lerp(&b, 2.0), b);
    }

    #[test]
    fn crossfade_into_an_identity_pack_ends_identity() {
        let mut active = EffectProfile::identity();
        active.bloom = 0.6;
        active.saturation = 0.4;
        let id = EffectProfile::identity();
        // Fully faded back to classic: identity again, so the overlay can drop the passes.
        assert!(active.lerp(&id, 1.0).is_identity());
        // Mid-fade it is still active.
        assert!(!active.lerp(&id, 0.5).is_identity());
    }
}
