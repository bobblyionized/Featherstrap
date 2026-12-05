//! How much of the previous output each blurred frame keeps.
//!
//! The setting is a share per 1/60 s, not per frame: `keep = strength ^ (dt / 16.67 ms)`,
//! so a trail lasts the same time whatever the frame rate. On top of that the blur backs
//! off when there are too few frames for blending to read as blur (below 45 fps, gone by
//! 20), and a single very long frame keeps nothing of what came before it.
//!
//! Pure arithmetic, no Windows calls: see the tests at the bottom.

/// The interval `blur_strength` refers to, in milliseconds (one frame at 60 fps).
pub(crate) const REFERENCE_MS: f32 = 1000.0 / 60.0;
/// Below this rate the blur is fully off.
pub(crate) const FADE_OUT_FPS: f32 = 20.0;
/// At and above this rate the blur has its full strength.
pub(crate) const FADE_IN_FPS: f32 = 45.0;
/// How fast the low-frame-rate fade follows the frame rate (time constant).
const FADE_SMOOTHING_MS: f32 = 350.0;
/// A frame that took longer than this starts losing the history ...
const HITCH_START_MS: f32 = 40.0;
/// ... and one that took this long keeps none of it.
const HITCH_END_MS: f32 = 80.0;
/// Intervals longer than this are a pause, not a frame rate.
const PAUSE_MS: f32 = 250.0;
/// The faint end of a trail is cut by this many 8-bit steps per 1/60 s, so a trail ends
/// instead of lingering as a smudge. (Some such step is needed anyway: an 8-bit history
/// blended with a high `keep` never quite reaches the current picture by itself.)
const TAIL_CUT_STEPS: f32 = 2.0;
/// Frame intervals remembered for the rate estimate.
const WINDOW: usize = 15;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Blend {
    /// Share of the previous output kept, 0..1.
    pub keep: f32,
    /// Extra move towards the current frame, as a fraction of full scale.
    pub tail_cut: f32,
}

pub(crate) struct Trail {
    strength: f32,
    intervals: [f32; WINDOW],
    count: usize,
    next: usize,
    /// Smoothed low-frame-rate factor, 0 (off) .. 1 (full).
    fade: f32,
    /// Test switch: never fade for a low frame rate.
    fade_disabled: bool,
    /// Tail cut owed but not yet applied, in 8-bit steps (only whole steps can be applied).
    cut_owed: f32,
}

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Trail {
    pub(crate) fn new(strength: f32, fade_disabled: bool) -> Self {
        Self { strength: strength.clamp(0.0, 0.95), intervals: [0.0; WINDOW], count: 0, next: 0, fade: 1.0, fade_disabled, cut_owed: 0.0 }
    }

    /// Change the blur strength live (the in-game panel and `pack_state.json` can both do
    /// this between frames). The frame-rate estimate and fade are left running.
    pub(crate) fn set_strength(&mut self, strength: f32) {
        self.strength = strength.clamp(0.0, 0.95);
    }

    /// Feed the time between two consecutive frames of the game (every captured frame,
    /// drawn or not).
    pub(crate) fn observe(&mut self, interval_ms: f32) {
        if !(interval_ms > 0.0 && interval_ms < PAUSE_MS) {
            return;
        }
        self.intervals[self.next] = interval_ms;
        self.next = (self.next + 1) % WINDOW;
        self.count = (self.count + 1).min(WINDOW);
        let target = self.rate().map_or(1.0, |fps| smoothstep(FADE_OUT_FPS, FADE_IN_FPS, fps));
        self.fade += (target - self.fade) * (1.0 - (-interval_ms / FADE_SMOOTHING_MS).exp());
    }

    /// The game's frame rate over the recent intervals, leaving out the longest one so a
    /// single hitch among normal frames does not read as a low frame rate. None until
    /// there are a few. (Not a median: capture times are whole display refreshes, so a
    /// 45 fps game is a mix of one- and two-refresh intervals whose median says 60.)
    pub(crate) fn rate(&self) -> Option<f32> {
        if self.count < 4 {
            return None;
        }
        let seen = &self.intervals[..self.count];
        let longest = seen.iter().copied().fold(0.0f32, f32::max);
        let sum: f32 = seen.iter().sum();
        Some(1000.0 * (self.count - 1) as f32 / (sum - longest).max(0.001))
    }

    /// The low-frame-rate factor currently applied, 0..1.
    pub(crate) fn fade(&self) -> f32 {
        if self.fade_disabled {
            1.0
        } else if self.fade < 0.004 {
            0.0 // the smoothing only ever approaches zero
        } else {
            self.fade
        }
    }

    /// The blend for a picture drawn `dt_ms` after the previous one. `frame_gap_ms` is the
    /// time between this game frame and the one before it; None when the same frame is
    /// drawn again (finishing a fade while the game is not presenting). The two differ
    /// after a stall, when the old frame was redrawn while waiting for the new one.
    pub(crate) fn blend(&mut self, dt_ms: f32, frame_gap_ms: Option<f32>) -> Blend {
        let dt = if dt_ms.is_finite() { dt_ms.clamp(0.5, PAUSE_MS) } else { PAUSE_MS };
        let per_reference = dt / REFERENCE_MS;
        let gap = frame_gap_ms.map_or(0.0, |gap| if gap.is_finite() { gap } else { PAUSE_MS });
        let hitch = 1.0 - smoothstep(HITCH_START_MS, HITCH_END_MS, gap);
        let keep = self.strength.powf(per_reference) * self.fade() * hitch;
        // Whole steps only; above 120 fps that means a step on some frames and none on others.
        self.cut_owed = (self.cut_owed + TAIL_CUT_STEPS * per_reference).min(16.0);
        let steps = self.cut_owed.floor();
        self.cut_owed -= steps;
        Blend { keep: keep.clamp(0.0, 0.995), tail_cut: steps / 255.0 }
    }

    /// How long after the last new frame a full-contrast trail needs to be gone, in
    /// milliseconds (the picture is re-blended that long when the game stops presenting).
    pub(crate) fn settle_ms(&self) -> f32 {
        // Worst case is a bright trail over a dark picture: the blend works on squared
        // values, so the encoded value only falls by the root of `keep` each step.
        let per_step = self.strength.sqrt();
        let (mut left, mut steps) = (1.0f32, 0u32);
        while left > 0.0 && steps < 600 {
            left = left * per_step - TAIL_CUT_STEPS / 255.0;
            steps += 1;
        }
        // Some margin: 8-bit rounding makes the real thing a little slower than this estimate.
        steps as f32 * REFERENCE_MS * 1.15 + 3.0 * REFERENCE_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the shader does to one channel: blend on squared values, then the tail cut,
    /// then 8-bit rounding.
    fn shade(current: f32, old: f32, blend: Blend) -> f32 {
        let mixed = (current * current * (1.0 - blend.keep) + old * old * blend.keep).sqrt();
        let rest = current - mixed;
        let moved = mixed + rest.signum() * rest.abs().min(blend.tail_cut);
        (moved * 255.0).round() / 255.0
    }

    /// A white object leaves a black pixel at time 0; returns the pixel's value `after_ms`
    /// later when the game runs at `fps`.
    fn trail_value(strength: f32, fps: f32, after_ms: f32) -> f32 {
        let mut trail = Trail::new(strength, true);
        let dt = 1000.0 / fps;
        for _ in 0..30 {
            trail.observe(dt);
        }
        let (mut value, mut t) = (1.0f32, 0.0f32);
        while t + dt <= after_ms + 0.01 {
            value = shade(0.0, value, trail.blend(dt, Some(dt)));
            t += dt;
        }
        value
    }

    #[test]
    fn at_sixty_the_keep_is_the_setting() {
        let mut trail = Trail::new(0.7, false);
        let blend = trail.blend(REFERENCE_MS, Some(REFERENCE_MS));
        assert!((blend.keep - 0.7).abs() < 1e-4);
        assert!((blend.tail_cut - 2.0 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn trail_lasts_the_same_time_at_any_frame_rate() {
        for strength in [0.5f32, 0.7, 0.9] {
            for after_ms in [100.0f32, 200.0, 400.0] {
                let at_60 = trail_value(strength, 60.0, after_ms);
                for fps in [30.0f32, 120.0, 144.0, 240.0] {
                    let here = trail_value(strength, fps, after_ms);
                    // Within a few 8-bit steps: rounding and the one-step-a-frame floor of
                    // the tail cut are per frame, everything else is per unit of time.
                    assert!((here - at_60).abs() < 0.035, "strength {strength} {fps} fps after {after_ms} ms: {here} vs {at_60} at 60 fps");
                }
            }
        }
    }

    #[test]
    fn trails_end() {
        for strength in [0.3f32, 0.7, 0.9, 0.95] {
            let settle = Trail::new(strength, true).settle_ms();
            for fps in [30.0f32, 60.0, 144.0] {
                assert_eq!(trail_value(strength, fps, settle), 0.0, "strength {strength} at {fps} fps after {settle} ms");
            }
        }
    }

    #[test]
    fn fades_out_at_low_frame_rates() {
        let steady = |fps: f32| {
            let mut trail = Trail::new(0.7, false);
            for _ in 0..200 {
                trail.observe(1000.0 / fps);
            }
            trail
        };
        assert!((steady(60.0).fade() - 1.0).abs() < 1e-3);
        assert!((steady(45.0).fade() - 1.0).abs() < 1e-3);
        let (at_40, at_30, at_25) = (steady(40.0).fade(), steady(30.0).fade(), steady(25.0).fade());
        assert!(at_40 < 1.0 && at_40 > at_30 && at_30 > at_25 && at_25 > 0.0, "{at_40} {at_30} {at_25}");
        assert_eq!(steady(20.0).fade(), 0.0);
        assert_eq!(steady(15.0).blend(1000.0 / 15.0, Some(1000.0 / 15.0)).keep, 0.0);
    }

    #[test]
    fn fade_does_not_pump() {
        // Frame times alternating around a threshold: the factor settles instead of swinging.
        let mut trail = Trail::new(0.7, false);
        for i in 0..300 {
            trail.observe(if i % 2 == 0 { 1000.0 / 43.0 } else { 1000.0 / 47.0 });
        }
        let (mut low, mut high) = (f32::MAX, f32::MIN);
        for i in 0..100 {
            trail.observe(if i % 2 == 0 { 1000.0 / 43.0 } else { 1000.0 / 47.0 });
            low = low.min(trail.fade());
            high = high.max(trail.fade());
        }
        assert!(high - low < 0.02, "fade swings between {low} and {high}");
    }

    #[test]
    fn one_hitch_leaves_no_ghost_and_does_not_switch_the_blur_off() {
        let mut trail = Trail::new(0.9, false);
        for _ in 0..60 {
            trail.observe(REFERENCE_MS);
        }
        // The long frame itself keeps nothing of the picture before it ...
        assert_eq!(trail.blend(120.0, Some(120.0)).keep, 0.0);
        assert!(trail.blend(70.0, Some(70.0)).keep < 0.15);
        // Also when the old frame was redrawn during the stall, so little time has passed
        // since the last draw.
        assert_eq!(trail.blend(12.0, Some(150.0)).keep, 0.0);
        // Redrawing the same frame is not a hitch, however long it goes on.
        assert!(trail.blend(REFERENCE_MS, None).keep > 0.89);
        // ... and the frames after it are blurred as before.
        trail.observe(120.0);
        trail.observe(REFERENCE_MS);
        assert!(trail.fade() > 0.99, "fade {}", trail.fade());
        assert!((trail.blend(REFERENCE_MS, Some(REFERENCE_MS)).keep - 0.9).abs() < 0.01);
        // One dropped frame at 60 fps is not a hitch.
        assert!((trail.blend(2.0 * REFERENCE_MS, Some(2.0 * REFERENCE_MS)).keep - 0.81).abs() < 0.01);
    }

    #[test]
    fn pauses_are_not_a_frame_rate() {
        let mut trail = Trail::new(0.7, false);
        for _ in 0..30 {
            trail.observe(REFERENCE_MS);
        }
        trail.observe(5000.0);
        assert!((trail.rate().unwrap_or(0.0) - 60.0).abs() < 0.1);
        assert_eq!(trail.blend(5000.0, Some(5000.0)).keep, 0.0);
        assert_eq!(trail.blend(f32::NAN, Some(f32::NAN)).keep, 0.0);
    }
}
