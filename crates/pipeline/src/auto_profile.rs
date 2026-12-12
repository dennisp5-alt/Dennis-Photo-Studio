//! Tuning profiles for Smart Auto (Luma Photography, Generation 2).
//!
//! The adjustable thresholds and strengths of the one-tap plan ([`crate::smart_auto`]), as data:
//! versioned, validated against safe bounds, identifiable by a fingerprint, importable and
//! exportable as JSON. The Research Lab and the app read the same definitions, so a profile tried
//! on the desktop behaves identically on the phone, and a new profile can be tested without a new
//! APK. A profile is data only — numbers and switches, never code.
//!
//! The default profile, [`AutoProfile::lumaworks_beta9`], is exactly LumaWorks 0.6.33-beta.9's
//! Smart Auto (the comparison baseline); the built-in Generation 2 profiles are variations of it.
use serde::{Deserialize, Serialize};

/// Bumped when a field's meaning changes; older profiles are rejected rather than misread.
pub const SCHEMA: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AutoProfile {
    pub schema: u32,
    /// Short stable name, e.g. `lumaworks-0.6.33-beta.9`, `g2-balanced`.
    pub id: String,
    pub description: String,
    pub tone: ToneProfile,
    pub finish: FinishProfile,
    pub effects: EffectsProfile,
    pub detail: DetailProfile,
    pub subject: SubjectProfile,
    pub background: BackgroundProfile,
    pub sky: SkyProfile,
    pub guard: GuardProfile,
    pub wb: WbProfile,
    pub dusk: DuskProfile,
    /// Round 6: night and low-key photos keep their darkness.
    pub night: NightProfile,
}

/// The global tone and white balance (the established Smart Auto tone planner).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToneProfile {
    /// Keep the planner's enhancement moves (contrast, vibrance, saturation, parametric curve).
    /// Off: technical correction only — exposure, highlights, shadows, whites, blacks and white
    /// balance.
    pub enhance: bool,
}

/// The measured global finish (full tonal range, livelier colour).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FinishProfile {
    pub enabled: bool,
    /// Night / low-key: median below this (8-bit display luma) keeps its look.
    pub low_key_median: f64,
    /// … or 95th percentile below this.
    pub low_key_p95: f64,
    /// Whites move when p99 is below this …
    pub whites_trigger_p99: f64,
    /// … until p99 reaches this …
    pub whites_target_p99: f64,
    /// … never past this Whites total.
    pub whites_cap: f64,
    /// New white clipping allowed by the whites move (fraction of pixels).
    pub whites_clip_allowance: f64,
    /// Blacks move when p02 is above this …
    pub blacks_trigger_p02: f64,
    /// … (and only when p05 is below this: real darks exist) …
    pub blacks_need_p05: f64,
    /// … until p02 reaches this …
    pub blacks_target_p02: f64,
    /// … never past this Blacks total (a negative number).
    pub blacks_cap: f64,
    pub blacks_clip_allowance: f64,
    /// Blacks are never pulled on a portrait (dark hair and clothes lose detail).
    pub blacks_on_portraits: bool,
    /// Contrast added while the p05..p95 spread is below this …
    pub contrast_spread: f64,
    /// … never past this Contrast total.
    pub contrast_cap: f64,
    /// Colour goal: the photo's colourfulness times this …
    pub colour_gain: f64,
    /// … only when colourfulness is below this (strong colour is left alone).
    pub colour_ceiling: f64,
    /// Most Vibrance the finish adds …
    pub vibrance_step: f64,
    /// … on a portrait …
    pub vibrance_step_portrait: f64,
    /// … and the Vibrance total it never passes.
    pub vibrance_cap: f64,
    /// A person covering more than this is a portrait.
    pub portrait_cover: f64,
}

/// Auto Effects (Texture, Clarity).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EffectsProfile {
    pub enabled: bool,
    /// Multiplies Auto Effects' Texture / Clarity.
    pub texture_scale: f64,
    pub clarity_scale: f64,
    /// Noise-aware enhancement: Texture / Clarity (global and the subject's top-up) are scaled
    /// down as the photo's measured noise (Auto Detail's luminance NR estimate, plus 4 per EV of
    /// planned brightening) rises from `noise_soft` to `noise_hard`, to `noise_min_scale` at most.
    /// 1.0 = off.
    pub noise_soft: f64,
    pub noise_hard: f64,
    pub noise_min_scale: f64,
}

/// Auto Detail (noise reduction, sharpening).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DetailProfile {
    pub enabled: bool,
    /// Multiplies Auto Detail's sharpening amount.
    pub sharpen_scale: f64,
    /// Round 5: no capture sharpening when the file is already sharpened (edge overshoot measured at
    /// native resolution above this). 0 = off.
    pub sharpened_overshoot: f64,
}

/// The adaptive subject mask.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SubjectProfile {
    pub enabled: bool,
    pub min_cover: f64,
    pub max_cover: f64,
    /// A "subject" this much inside the sky is a cloud, not a subject.
    pub max_inside_sky: f64,
    pub object_exposure_min: f64,
    pub object_exposure_max: f64,
    /// Texture / Clarity totals (with Auto Effects) an object subject is topped up to.
    pub object_texture_total: f64,
    pub object_clarity_total: f64,
    pub object_texture_max: f64,
    pub object_clarity_max: f64,
    /// Clarity total for a person, and the most their mask adds.
    pub person_clarity_total: f64,
    pub person_clarity_max: f64,
    pub person_saturation_max: f64,
    /// Below this colourfulness the subject gets no extra saturation.
    pub colourful_min: f64,
}

/// The background (not subject, not sky).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackgroundProfile {
    pub enabled: bool,
    /// Only when the subject covers at most this.
    pub max_subject_cover: f64,
    /// Darkest it is set back (EV, negative).
    pub darken_limit: f64,
}

/// The final inspection: after every stage, the planned result is rendered and compared with
/// the photo as it came in; new white or black clipping above these limits is taken back
/// (Whites, Highlights and a little Exposure for whites; Blacks and Shadows for blacks).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GuardProfile {
    pub enabled: bool,
    /// New white clipping allowed (fraction of pixels).
    pub white_clip: f64,
    /// New black clipping allowed.
    pub black_clip: f64,
    /// Round 5: the edit may not flatten the photo — global contrast (OKLab lightness spread) kept at
    /// least this share of the original's; shadow lifts are taken back first. 0 = off.
    pub contrast_floor: f64,
    /// Round 5: colour limits — the 95th percentile of chroma may grow by this factor (photos that are
    /// already vivid stay vivid, not neon), the mean by `chroma_mean_gain`. 0 = off.
    pub chroma_p95_gain: f64,
    pub chroma_mean_gain: f64,
    /// Round 5: the Dark-areas repair's exposure limit in every scene (EV).
    pub dark_repair_max: f64,
    /// Round 6: a Dehaze that Smart Auto itself set is recognised on the next tap (it would set the
    /// same amount on the photo without it) and planned afresh, so it neither compounds nor stays
    /// at full strength on Gentle.
    pub own_dehaze: bool,
}

/// White balance confidence (round 4): the planned white balance checked against independent
/// estimators (protected Gray World, Shades of Gray, Gray Edge, White Patch).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WbProfile {
    pub gate: bool,
    /// Estimator agreement at which the planned move is trusted in full.
    pub full_agreement: f64,
    /// The least of the move kept when they disagree.
    pub min_scale: f64,
}

/// Dusk and blue hour (round 4): a twilight sky over a dark foreground keeps its mood — the global
/// brightening and the Dark-areas repair are limited.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DuskProfile {
    pub enabled: bool,
    pub sky_min_cover: f64,
    /// Sky median (display levels, as the photo came in) between these: darker is night, brighter is day.
    pub sky_min_median: f64,
    pub sky_max_median: f64,
    /// The foreground must be darker than this (display levels).
    pub ground_max_median: f64,
    /// Exposure the plan may add at dusk (EV) and the Dark-areas repair's exposure limit.
    pub max_exposure: f64,
    pub dark_repair_max: f64,
}

/// Night and low-key (round 6): a frame that is mostly dark (the moon, a campfire, a white bird on
/// black water) or has a night sky keeps its darkness — the planned brightening, the Dark-areas
/// repair and the subject's own brightening are limited. Measured on the photo as it came in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NightProfile {
    pub enabled: bool,
    /// Low-key: the frame's median (display levels) at or below this.
    pub low_key_median: f64,
    /// Night sky: the scene map's sky covers at least this share of the frame …
    pub sky_min_cover: f64,
    /// … and its median (display levels) is at or below this (dusk starts above it).
    pub sky_max_median: f64,
    /// Exposure the plan may add (EV), the Dark-areas repair's exposure limit, and the subject
    /// mask's brightening limit.
    pub max_exposure: f64,
    pub dark_repair_max: f64,
    pub subject_max_exposure: f64,
}
/// The sky.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SkyProfile {
    pub enabled: bool,
    pub min_cover: f64,
    /// Median below this: night or a dark storm, left alone.
    pub night_median: f64,
    /// A sky this blue (blueness) is treated as blue.
    pub blue_blueness: f64,
    /// A blue sky below this colourfulness is pale and gets colour back.
    pub pale_chroma: f64,
    pub blue_highlights: f64,
    pub pale_saturation: f64,
    pub grey_highlights: f64,
    pub grey_dehaze: f64,
    pub grey_clarity: f64,
    /// A sky whose median sits this far (display levels) above its 10th percentile holds dark cloud
    /// masses: a storm — treated as grey (no added colour). 255 = off.
    pub storm_spread: f64,
    /// Upper limit on the saturation a pale blue sky is given.
    pub pale_saturation_max: f64,
}

impl Default for AutoProfile {
    fn default() -> Self {
        Self::lumaworks_beta9()
    }
}
impl Default for ToneProfile {
    fn default() -> Self {
        ToneProfile { enhance: true }
    }
}
impl Default for FinishProfile {
    fn default() -> Self {
        FinishProfile {
            enabled: true,
            low_key_median: 60.0,
            low_key_p95: 120.0,
            whites_trigger_p99: 226.0,
            whites_target_p99: 232.0,
            whites_cap: 40.0,
            whites_clip_allowance: 0.004,
            blacks_trigger_p02: 24.0,
            blacks_need_p05: 70.0,
            blacks_target_p02: 16.0,
            blacks_cap: -35.0,
            blacks_clip_allowance: 0.006,
            blacks_on_portraits: false,
            contrast_spread: 165.0,
            contrast_cap: 15.0,
            colour_gain: 1.10,
            colour_ceiling: 0.24,
            vibrance_step: 15.0,
            vibrance_step_portrait: 8.0,
            vibrance_cap: 30.0,
            portrait_cover: 0.25,
        }
    }
}
impl Default for EffectsProfile {
    fn default() -> Self {
        EffectsProfile {
            enabled: true,
            texture_scale: 1.0,
            clarity_scale: 1.0,
            noise_soft: 2.0,
            noise_hard: 10.0,
            noise_min_scale: 1.0,
        }
    }
}
impl Default for DetailProfile {
    fn default() -> Self {
        DetailProfile { enabled: true, sharpen_scale: 1.0, sharpened_overshoot: 0.0 }
    }
}
impl Default for SubjectProfile {
    fn default() -> Self {
        SubjectProfile {
            enabled: true,
            min_cover: 0.06,
            max_cover: 0.85,
            max_inside_sky: 0.5,
            object_exposure_min: -0.4,
            object_exposure_max: 0.8,
            object_texture_total: 18.0,
            object_clarity_total: 18.0,
            object_texture_max: 12.0,
            object_clarity_max: 10.0,
            person_clarity_total: 10.0,
            person_clarity_max: 6.0,
            person_saturation_max: 4.0,
            colourful_min: 0.12,
        }
    }
}
impl Default for BackgroundProfile {
    fn default() -> Self {
        BackgroundProfile { enabled: true, max_subject_cover: 0.70, darken_limit: -0.35 }
    }
}
impl Default for GuardProfile {
    fn default() -> Self {
        GuardProfile {
            enabled: false,
            white_clip: 0.003,
            black_clip: 0.004,
            contrast_floor: 0.0,
            chroma_p95_gain: 0.0,
            chroma_mean_gain: 0.0,
            dark_repair_max: 2.0,
            own_dehaze: false,
        }
    }
}
impl Default for WbProfile {
    fn default() -> Self {
        WbProfile { gate: false, full_agreement: 0.3, min_scale: 0.35 }
    }
}
impl Default for DuskProfile {
    fn default() -> Self {
        DuskProfile {
            enabled: false,
            sky_min_cover: 0.12,
            sky_min_median: 22.0,
            sky_max_median: 150.0,
            ground_max_median: 75.0,
            max_exposure: 0.6,
            dark_repair_max: 0.5,
        }
    }
}
impl Default for NightProfile {
    fn default() -> Self {
        NightProfile {
            enabled: false,
            low_key_median: 20.0,
            sky_min_cover: 0.12,
            sky_max_median: 40.0,
            max_exposure: 0.3,
            dark_repair_max: 0.3,
            subject_max_exposure: 0.3,
        }
    }
}
impl Default for SkyProfile {
    fn default() -> Self {
        SkyProfile {
            enabled: true,
            min_cover: 0.05,
            night_median: 70.0,
            blue_blueness: 8.0,
            pale_chroma: 0.22,
            blue_highlights: -15.0,
            pale_saturation: 10.0,
            grey_highlights: -25.0,
            grey_dehaze: 10.0,
            grey_clarity: 8.0,
            storm_spread: 255.0,
            pale_saturation_max: 100.0,
        }
    }
}

/// One validated bound: (path, value, min, max).
type Bound<'a> = (&'static str, &'a mut f64, f64, f64);

/// Round 4 (research round 3's borrowings): white balance checked against independent estimators,
/// dusk kept as dusk, storm skies kept grey and pale skies given colour within limits.
fn round4(p: &mut AutoProfile) {
    p.wb.gate = true;
    p.dusk.enabled = true;
    p.sky.storm_spread = 45.0;
    p.sky.pale_saturation_max = 12.0;
    // round 5 (Dennis's phone, alpha.2): flattened HDR look and neon greens on vivid phone files
    p.guard.contrast_floor = 0.93;
    p.guard.chroma_p95_gain = 1.08;
    p.guard.chroma_mean_gain = 1.18;
    p.guard.dark_repair_max = 0.7;
    p.sky.pale_saturation_max = 6.0;
    p.detail.sharpened_overshoot = 0.62;
}

/// Round 6 (review of alpha.3, 12 Dec 2026): night and low-key photos keep their darkness (the moon
/// was given +1.3 EV, the night driveway +1.0 EV and a lilac sky), and Smart Auto's own Dehaze no
/// longer counts as the person's on the next tap.
fn round6(p: &mut AutoProfile) {
    p.night.enabled = true;
    p.guard.own_dehaze = true;
}

impl AutoProfile {
    /// LumaWorks 0.6.33-beta.9's Smart Auto, unchanged: the comparison baseline.
    pub fn lumaworks_beta9() -> Self {
        AutoProfile {
            schema: SCHEMA,
            id: "lumaworks-0.6.33-beta.9".into(),
            description: "LumaWorks 0.6.33-beta.9 Smart Auto (baseline)".into(),
            tone: ToneProfile::default(),
            finish: FinishProfile::default(),
            effects: EffectsProfile::default(),
            detail: DetailProfile::default(),
            subject: SubjectProfile::default(),
            background: BackgroundProfile::default(),
            sky: SkyProfile::default(),
            guard: GuardProfile::default(),
            wb: WbProfile::default(),
            dusk: DuskProfile::default(),
            night: NightProfile::default(),
        }
    }

    /// Generation 2, technical correction only: exposure, highlight and shadow placement, white
    /// balance, Auto Repair's local fixes and noise reduction / capture sharpening. No contrast,
    /// colour, texture or regional enhancement.
    pub fn g2_correct() -> Self {
        let mut p = Self::lumaworks_beta9();
        p.id = "g2-correct".into();
        p.description = "Luma Photography G2: technical correction only".into();
        p.tone.enhance = false;
        p.finish.enabled = false;
        p.effects.enabled = false;
        p.subject.enabled = false;
        p.background.enabled = false;
        // round 1: holding a bright sky's highlights is correction (d06 clipped 10.9 % without it)
        p.sky.pale_saturation = 0.0;
        p.sky.grey_dehaze = 0.0;
        p.sky.grey_clarity = 0.0;
        p.guard.enabled = true;
        round4(&mut p);
        round6(&mut p);
        p
    }

    /// Generation 2, correction with balanced enhancement (round-1 starting point: the beta.9
    /// structure with gentler local contrast — Texture/Clarity stacking caused the crunch Dennis
    /// saw — and a slightly smaller colour step).
    pub fn g2_balanced() -> Self {
        let mut p = Self::lumaworks_beta9();
        p.id = "g2-balanced".into();
        p.description = "Luma Photography G2: correction with balanced enhancement".into();
        // round 1 (P2 "quiet"): half texture, less clarity, a lower whites cap — rejects 13 → 8
        p.effects.texture_scale = 0.5;
        p.effects.clarity_scale = 0.6;
        p.finish.colour_gain = 1.08;
        p.finish.whites_cap = 25.0;
        p.subject.object_texture_total = 10.0;
        p.subject.object_clarity_total = 10.0;
        // round 2: noise-aware local contrast and a final clipping inspection
        p.effects.noise_min_scale = 0.4;
        p.guard.enabled = true;
        round4(&mut p);
        round6(&mut p);
        p
    }

    /// Generation 2, correction with advanced (stronger, still bounded) enhancement.
    pub fn g2_advanced() -> Self {
        let mut p = Self::lumaworks_beta9();
        p.id = "g2-advanced".into();
        p.description = "Luma Photography G2: correction with advanced enhancement".into();
        p.finish.whites_cap = 50.0;
        p.finish.whites_target_p99 = 236.0;
        p.finish.blacks_trigger_p02 = 18.0;
        p.finish.blacks_target_p02 = 12.0;
        p.finish.blacks_cap = -45.0;
        p.finish.contrast_spread = 175.0;
        p.finish.contrast_cap = 25.0;
        p.finish.colour_gain = 1.15;
        p.finish.colour_ceiling = 0.28;
        p.finish.vibrance_step = 22.0;
        p.finish.vibrance_cap = 35.0;
        p.sky.pale_saturation = 14.0;
        p.sky.blue_highlights = -20.0;
        p.subject.object_texture_total = 20.0;
        p.subject.object_clarity_total = 20.0;
        p.effects.noise_min_scale = 0.5;
        p.guard.enabled = true;
        p.guard.white_clip = 0.005;
        round4(&mut p);
        round6(&mut p);
        p
    }

    /// The built-in profiles, by id.
    pub fn builtin(id: &str) -> Option<Self> {
        match id {
            "lumaworks-0.6.33-beta.9" | "lumaworks" | "baseline" => Some(Self::lumaworks_beta9()),
            "g2-correct" => Some(Self::g2_correct()),
            "g2-balanced" => Some(Self::g2_balanced()),
            "g2-advanced" => Some(Self::g2_advanced()),
            _ => None,
        }
    }

    pub fn builtin_ids() -> &'static [&'static str] {
        &["lumaworks-0.6.33-beta.9", "g2-correct", "g2-balanced", "g2-advanced"]
    }

    /// Read a profile from JSON (fields left out keep the baseline's values), validated: an unknown
    /// field or schema is an error; numbers outside their safe bounds are clamped and reported.
    pub fn from_json(text: &str) -> Result<(Self, Vec<String>), String> {
        let mut p: AutoProfile = serde_json::from_str(text).map_err(|e| format!("profile: {e}"))?;
        if p.schema != SCHEMA {
            return Err(format!("profile schema {} is not supported (this build reads schema {SCHEMA})", p.schema));
        }
        if p.id.trim().is_empty() || p.id.len() > 64 {
            return Err("profile id must be 1 to 64 characters".into());
        }
        let notes = p.validate();
        Ok((p, notes))
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Clamp every number to its safe bounds; returns what was changed.
    pub fn validate(&mut self) -> Vec<String> {
        let mut notes = Vec::new();
        let f = &mut self.finish;
        let e = &mut self.effects;
        let d = &mut self.detail;
        let s = &mut self.subject;
        let b = &mut self.background;
        let k = &mut self.sky;
        let g = &mut self.guard;
        let w = &mut self.wb;
        let dk = &mut self.dusk;
        let nt = &mut self.night;
        let bounds: Vec<Bound> = vec![
            ("finish.low_key_median", &mut f.low_key_median, 20.0, 120.0),
            ("finish.low_key_p95", &mut f.low_key_p95, 60.0, 200.0),
            ("finish.whites_trigger_p99", &mut f.whites_trigger_p99, 180.0, 250.0),
            ("finish.whites_target_p99", &mut f.whites_target_p99, 180.0, 250.0),
            ("finish.whites_cap", &mut f.whites_cap, 0.0, 80.0),
            ("finish.whites_clip_allowance", &mut f.whites_clip_allowance, 0.0, 0.02),
            ("finish.blacks_trigger_p02", &mut f.blacks_trigger_p02, 0.0, 80.0),
            ("finish.blacks_need_p05", &mut f.blacks_need_p05, 0.0, 160.0),
            ("finish.blacks_target_p02", &mut f.blacks_target_p02, 0.0, 60.0),
            ("finish.blacks_cap", &mut f.blacks_cap, -80.0, 0.0),
            ("finish.blacks_clip_allowance", &mut f.blacks_clip_allowance, 0.0, 0.03),
            ("finish.contrast_spread", &mut f.contrast_spread, 100.0, 230.0),
            ("finish.contrast_cap", &mut f.contrast_cap, 0.0, 50.0),
            ("finish.colour_gain", &mut f.colour_gain, 1.0, 1.4),
            ("finish.colour_ceiling", &mut f.colour_ceiling, 0.0, 0.5),
            ("finish.vibrance_step", &mut f.vibrance_step, 0.0, 40.0),
            ("finish.vibrance_step_portrait", &mut f.vibrance_step_portrait, 0.0, 40.0),
            ("finish.vibrance_cap", &mut f.vibrance_cap, 0.0, 60.0),
            ("finish.portrait_cover", &mut f.portrait_cover, 0.05, 0.9),
            ("effects.texture_scale", &mut e.texture_scale, 0.0, 2.0),
            ("effects.clarity_scale", &mut e.clarity_scale, 0.0, 2.0),
            ("effects.noise_soft", &mut e.noise_soft, 0.0, 30.0),
            ("effects.noise_hard", &mut e.noise_hard, 0.0, 40.0),
            ("effects.noise_min_scale", &mut e.noise_min_scale, 0.0, 1.0),
            ("wb.full_agreement", &mut w.full_agreement, 0.01, 1.0),
            ("wb.min_scale", &mut w.min_scale, 0.0, 1.0),
            ("dusk.sky_min_cover", &mut dk.sky_min_cover, 0.0, 1.0),
            ("dusk.sky_min_median", &mut dk.sky_min_median, 0.0, 255.0),
            ("dusk.sky_max_median", &mut dk.sky_max_median, 0.0, 255.0),
            ("dusk.ground_max_median", &mut dk.ground_max_median, 0.0, 255.0),
            ("dusk.max_exposure", &mut dk.max_exposure, 0.0, 2.0),
            ("dusk.dark_repair_max", &mut dk.dark_repair_max, 0.0, 2.0),
            ("night.low_key_median", &mut nt.low_key_median, 0.0, 80.0),
            ("night.sky_min_cover", &mut nt.sky_min_cover, 0.0, 1.0),
            ("night.sky_max_median", &mut nt.sky_max_median, 0.0, 120.0),
            ("night.max_exposure", &mut nt.max_exposure, 0.0, 2.0),
            ("night.dark_repair_max", &mut nt.dark_repair_max, 0.0, 2.0),
            ("night.subject_max_exposure", &mut nt.subject_max_exposure, 0.0, 1.5),
            ("sky.storm_spread", &mut k.storm_spread, 0.0, 255.0),
            ("sky.pale_saturation_max", &mut k.pale_saturation_max, 0.0, 100.0),
            ("guard.contrast_floor", &mut g.contrast_floor, 0.0, 1.0),
            ("guard.chroma_p95_gain", &mut g.chroma_p95_gain, 0.0, 2.0),
            ("guard.chroma_mean_gain", &mut g.chroma_mean_gain, 0.0, 2.0),
            ("guard.dark_repair_max", &mut g.dark_repair_max, 0.0, 2.0),
            ("detail.sharpened_overshoot", &mut d.sharpened_overshoot, 0.0, 5.0),
            ("guard.white_clip", &mut g.white_clip, 0.0, 0.02),
            ("guard.black_clip", &mut g.black_clip, 0.0, 0.03),
            ("detail.sharpen_scale", &mut d.sharpen_scale, 0.0, 2.0),
            ("subject.min_cover", &mut s.min_cover, 0.0, 0.5),
            ("subject.max_cover", &mut s.max_cover, 0.3, 1.0),
            ("subject.max_inside_sky", &mut s.max_inside_sky, 0.0, 1.0),
            ("subject.object_exposure_min", &mut s.object_exposure_min, -1.5, 0.0),
            ("subject.object_exposure_max", &mut s.object_exposure_max, 0.0, 1.5),
            ("subject.object_texture_total", &mut s.object_texture_total, 0.0, 40.0),
            ("subject.object_clarity_total", &mut s.object_clarity_total, 0.0, 40.0),
            ("subject.object_texture_max", &mut s.object_texture_max, 0.0, 30.0),
            ("subject.object_clarity_max", &mut s.object_clarity_max, 0.0, 30.0),
            ("subject.person_clarity_total", &mut s.person_clarity_total, 0.0, 25.0),
            ("subject.person_clarity_max", &mut s.person_clarity_max, 0.0, 15.0),
            ("subject.person_saturation_max", &mut s.person_saturation_max, 0.0, 15.0),
            ("subject.colourful_min", &mut s.colourful_min, 0.0, 0.5),
            ("background.max_subject_cover", &mut b.max_subject_cover, 0.1, 0.95),
            ("background.darken_limit", &mut b.darken_limit, -1.0, 0.0),
            ("sky.min_cover", &mut k.min_cover, 0.0, 0.5),
            ("sky.night_median", &mut k.night_median, 0.0, 140.0),
            ("sky.blue_blueness", &mut k.blue_blueness, 0.0, 40.0),
            ("sky.pale_chroma", &mut k.pale_chroma, 0.0, 0.5),
            ("sky.blue_highlights", &mut k.blue_highlights, -60.0, 0.0),
            ("sky.pale_saturation", &mut k.pale_saturation, 0.0, 30.0),
            ("sky.grey_highlights", &mut k.grey_highlights, -60.0, 0.0),
            ("sky.grey_dehaze", &mut k.grey_dehaze, 0.0, 40.0),
            ("sky.grey_clarity", &mut k.grey_clarity, 0.0, 30.0),
        ];
        for (name, v, lo, hi) in bounds {
            if !v.is_finite() {
                notes.push(format!("{name}: not a number, set to {lo}"));
                *v = lo;
            } else if *v < lo || *v > hi {
                let c = v.clamp(lo, hi);
                notes.push(format!("{name}: {v} outside {lo}..{hi}, set to {c}"));
                *v = c;
            }
        }
        if self.subject.min_cover > self.subject.max_cover {
            notes.push("subject.min_cover above max_cover: swapped".into());
            std::mem::swap(&mut self.subject.min_cover, &mut self.subject.max_cover);
        }
        if self.effects.noise_hard <= self.effects.noise_soft {
            notes.push("effects.noise_hard not above noise_soft: set to noise_soft + 1".into());
            self.effects.noise_hard = self.effects.noise_soft + 1.0;
        }
        if self.finish.whites_target_p99 < self.finish.whites_trigger_p99 {
            notes.push("finish.whites_target_p99 below its trigger: raised to it".into());
            self.finish.whites_target_p99 = self.finish.whites_trigger_p99;
        }
        notes
    }

    /// A short stable fingerprint of the profile's content (for reproducible experiment records).
    pub fn fingerprint(&self) -> String {
        let json = serde_json::to_string(self).unwrap_or_default();
        // FNV-1a 64: dependency-free and stable across builds
        let mut h: u64 = 0xcbf29ce484222325;
        for b in json.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        format!("{h:016x}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_round_trip_and_validate_clean() {
        for id in AutoProfile::builtin_ids() {
            let mut p = AutoProfile::builtin(id).unwrap();
            assert!(p.validate().is_empty(), "{id} is within its own bounds");
            let (q, notes) = AutoProfile::from_json(&p.to_json()).unwrap();
            assert!(notes.is_empty());
            assert_eq!(p, q);
            assert_eq!(p.fingerprint(), q.fingerprint());
        }
        assert_ne!(AutoProfile::g2_balanced().fingerprint(), AutoProfile::lumaworks_beta9().fingerprint());
    }

    #[test]
    fn imported_profiles_are_data_checked_and_clamped() {
        // partial profile: the rest is the baseline
        let (p, notes) = AutoProfile::from_json(r#"{"schema":1,"id":"mine","finish":{"vibrance_cap":500}}"#).unwrap();
        assert_eq!(p.finish.vibrance_cap, 60.0);
        assert_eq!(notes.len(), 1);
        assert_eq!(p.sky, SkyProfile::default());
        assert!(AutoProfile::from_json(r#"{"schema":1,"id":"x","run":"rm -rf /"}"#).is_err(), "unknown fields");
        assert!(AutoProfile::from_json(r#"{"schema":2,"id":"x"}"#).is_err(), "future schema");
        assert!(AutoProfile::from_json(r#"{"schema":1,"id":""}"#).is_err());
    }
}
