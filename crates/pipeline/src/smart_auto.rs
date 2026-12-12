//! Smart Auto, the whole one-tap edit (LumaWorks v0.6.33-beta.8).
//!
//! Lightroom's Auto sets the global sliders; its Adaptive presets then treat the subject and
//! the sky with their own AI masks. Smart Auto does both in one tap: the global tone, white
//! balance, Auto Effects and Auto Detail as before, Auto Repair's local fixes, and then the
//! adaptive part — the subject the app's Select Subject finds, the background around it, and
//! the sky the scene model finds, each as an ordinary, editable mask ("Smart Auto · Subject",
//! "· Background", "· Sky") tuned by the same per-mask Auto the person can run by hand.
//!
//! The decisions follow the regions, not pixel rules: the subject is balanced and given a
//! little presence, the background never outshines it (and is not lifted out of its
//! shadow), the sky keeps its colour and detail. One place for the plan, so the app's command
//! and the test harness run exactly the same code.
use lightcraft_develop::{
    DevelopSettings, LocalAdjustments, Mask, MaskComponent, MaskOp, MaskShape, SegMask, WbMode,
};
use lightcraft_raster::Rgb32f;
use serde::Serialize;

use crate::SourceInfo;
use crate::auto_profile::{AutoProfile, FinishProfile, SkyProfile, SubjectProfile};
use crate::auto::{AutoDetail, AutoEffects, AutoToneAuditReport, AutoWbReport};
use crate::defect_repair::{AutoRepairReport, SceneMap, auto_repair_with_scene, is_auto_repair};
use crate::mask_auto::{MaskAutoReport, mask_auto};
use crate::scene_auto::SceneReport;

pub const NAME_PREFIX: &str = "Smart Auto";
const SUBJECT_NAME: &str = "Smart Auto · Subject";
const BACKGROUND_NAME: &str = "Smart Auto · Background";
const SKY_NAME: &str = "Smart Auto · Sky";

/// A Smart Auto mask (replaced each time Smart Auto runs; the person's own masks are kept).
pub fn is_smart_auto_mask(m: &Mask) -> bool {
    m.name.starts_with("Smart Auto · ")
}

/// Where the app's Select Subject found its subject.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SubjectSource {
    /// The person matte (MODNet), kept to where the scene model saw people.
    Person,
    /// The salient-object model (U2-Netp): a flower, a bird, a boat.
    Object,
    /// Only a scene class (a tree, a house): scenery, not a subject to treat.
    Scene,
}

#[derive(Clone, Debug)]
pub struct Selection {
    pub seg: SegMask,
    pub source: SubjectSource,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub repair: bool,
    pub effects: bool,
    pub detail: bool,
    /// Subject / background / sky masks.
    pub adaptive: bool,
    /// The tuning (thresholds, strengths, stage switches); the default is LumaWorks beta.9's.
    pub profile: AutoProfile,
    /// Auto strength (0 = none, 1 = as planned, up to 1.5): applied inside the plan, before the
    /// final inspection, so the profile's limits hold at every strength.
    pub strength: f64,
}

impl Default for Options {
    fn default() -> Self {
        Options { repair: true, effects: true, detail: true, adaptive: true, profile: AutoProfile::default(), strength: 1.0 }
    }
}

pub struct Inputs<'a> {
    /// The photograph at preview size (analysis and tuning).
    pub src: &'a Rgb32f,
    /// Native pixels for Auto Detail when affordable (fine noise vanishes in a preview).
    pub detail_src: Option<&'a Rgb32f>,
    pub info: &'a SourceInfo,
    /// The edit as it is now.
    pub current: &'a DevelopSettings,
    pub scene: Option<&'a SceneMap>,
    pub subject: Option<Selection>,
    pub sky: Option<SegMask>,
    pub options: Options,
}

#[derive(Clone, Debug, Serialize)]
pub struct RegionReport {
    pub name: String,
    pub coverage: f64,
    pub adjust: LocalAdjustments,
    pub notes: Vec<&'static str>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct AdaptiveReport {
    pub regions: Vec<RegionReport>,
    pub kept: Vec<&'static str>,
}

pub struct Plan {
    /// The whole edit after Smart Auto.
    pub settings: DevelopSettings,
    pub tone: crate::auto::AutoTone,
    pub tone_audit: AutoToneAuditReport,
    pub scene: SceneReport,
    pub wb: Option<AutoWbReport>,
    pub repair: Option<AutoRepairReport>,
    pub effects: Option<AutoEffects>,
    pub detail: Option<AutoDetail>,
    pub adaptive: Option<AdaptiveReport>,
    pub finish: FinishReport,
    pub manual_wb: bool,
    /// The final inspection's corrections (profiles with `guard` on).
    pub guard: Vec<String>,
    /// Noise-aware Texture / Clarity scale (1 = untouched).
    pub noise_scale: f64,
    /// White balance confidence check (round 4).
    pub wb_gate: Vec<String>,
    /// Dusk guard (round 4).
    pub dusk: Option<String>,
    /// Night / low-key guard (round 6).
    pub night: Option<String>,
    /// The Dehaze in the plan is Smart Auto's own (set fresh, or recognised as set by an earlier
    /// tap): `apply` writes it even when the edit already has one (round 6).
    pub dehaze_owned: bool,
}

/// The photo as Smart Auto found it, with Smart Auto's own earlier work taken out: what every
/// guard measures against, so tapping Auto again gives the same result instead of compounding.
pub fn reference(d: &DevelopSettings) -> DevelopSettings {
    let mut r = d.clone();
    r.light.exposure = 0.0;
    r.light.contrast = 0.0;
    r.light.highlights = 0.0;
    r.light.shadows = 0.0;
    r.light.whites = 0.0;
    r.light.blacks = 0.0;
    r.color.vibrance = 0.0;
    r.color.saturation = 0.0;
    r.curve.shadows = 0.0;
    r.curve.darks = 0.0;
    r.curve.lights = 0.0;
    r.curve.highlights = 0.0;
    r.effects.texture = 0.0;
    r.effects.clarity = 0.0;
    if r.wb.mode == WbMode::Auto {
        r.wb.mode = WbMode::AsShot;
    }
    r.masks.retain(|m| !is_auto_repair(m) && !is_smart_auto_mask(m));
    r
}

/// Auto strength: Smart Auto's global moves scaled from the reference (0 = none, 1 = as planned,
/// up to 1.5) and its own masks' adjustments scaled with them. A Dehaze the plan added scales too;
/// one the person set (equal in `s` and the reference) is left as it is.
pub fn scale_settings(s: &mut DevelopSettings, k: f64, reference: &DevelopSettings, info: &SourceInfo, wb_planned: bool) {
    let k = k.clamp(0.0, 1.5);
    if (k - 1.0).abs() < 1e-9 {
        return;
    }
    let r = reference;
    let lerp = |a: f64, b: f64| a + (b - a) * k;
    s.light.exposure = lerp(r.light.exposure, s.light.exposure);
    for (v, b) in [
        (&mut s.light.contrast, r.light.contrast),
        (&mut s.light.highlights, r.light.highlights),
        (&mut s.light.shadows, r.light.shadows),
        (&mut s.light.whites, r.light.whites),
        (&mut s.light.blacks, r.light.blacks),
        (&mut s.color.vibrance, r.color.vibrance),
        (&mut s.color.saturation, r.color.saturation),
        (&mut s.curve.shadows, r.curve.shadows),
        (&mut s.curve.darks, r.curve.darks),
        (&mut s.curve.lights, r.curve.lights),
        (&mut s.curve.highlights, r.curve.highlights),
        (&mut s.effects.texture, r.effects.texture),
        (&mut s.effects.clarity, r.effects.clarity),
        (&mut s.effects.dehaze, r.effects.dehaze),
    ] {
        *v = (b + (*v - b) * k).round();
    }
    if wb_planned {
        let (t0, ti0) = if r.wb.mode == WbMode::AsShot { (info.as_shot_temp, info.as_shot_tint) } else { (r.wb.temp, r.wb.tint) };
        let shot_m = 1e6 / t0.max(1000.0);
        let m = 1e6 / s.wb.temp.max(1000.0);
        s.wb.temp = (1e6 / (shot_m + (m - shot_m) * k)).round();
        s.wb.tint = (ti0 + (s.wb.tint - ti0) * k).round();
    }
    s.detail.sharpen_amount = (s.detail.sharpen_amount * k.min(1.0)).round();
    for m in s.masks.iter_mut().filter(|m| is_auto_repair(m) || is_smart_auto_mask(m)) {
        let a = &mut m.adjust;
        for v in [
            &mut a.temp, &mut a.tint, &mut a.contrast, &mut a.highlights, &mut a.shadows, &mut a.whites,
            &mut a.blacks, &mut a.texture, &mut a.clarity, &mut a.dehaze, &mut a.saturation,
        ] {
            *v = (*v * k).round();
        }
        a.exposure *= k;
    }
}

impl Plan {
    /// Auto strength applied to a finished plan, after its inspection. The app passes
    /// `Options::strength` instead, so the inspection sees the scaled edit; kept for comparisons.
    pub fn scale(&mut self, k: f64, reference: &DevelopSettings, info: &SourceInfo) {
        let wb = self.wb.is_some();
        scale_settings(&mut self.settings, k, reference, info, wb);
    }

    /// Write Smart Auto's part of the edit into `d` (the edit may have moved on in between:
    /// only what Smart Auto owns is replaced — the person's RGB point curves, crop, local
    /// masks and everything else stay).
    pub fn apply(&self, d: &mut DevelopSettings) {
        let p = &self.settings;
        d.light.exposure = p.light.exposure;
        d.light.contrast = p.light.contrast;
        d.light.highlights = p.light.highlights;
        d.light.shadows = p.light.shadows;
        d.light.whites = p.light.whites;
        d.light.blacks = p.light.blacks;
        d.color.vibrance = p.color.vibrance;
        d.color.saturation = p.color.saturation;
        d.curve.shadows = p.curve.shadows;
        d.curve.darks = p.curve.darks;
        d.curve.lights = p.curve.lights;
        d.curve.highlights = p.curve.highlights;
        if self.effects.is_some() {
            d.effects.texture = p.effects.texture;
            d.effects.clarity = p.effects.clarity;
        }
        if self.detail.is_some() {
            d.detail = p.detail.clone();
        }
        if self.dehaze_owned {
            d.effects.dehaze = p.effects.dehaze;
        } else if d.effects.dehaze.abs() < 0.001 && p.effects.dehaze > 0.0 {
            d.effects.dehaze = p.effects.dehaze;
        }
        if self.wb.is_some() {
            d.wb.mode = WbMode::Auto;
            d.wb.temp = p.wb.temp;
            d.wb.tint = p.wb.tint;
        }
        if self.repair.is_some() {
            d.masks.retain(|m| !is_auto_repair(m));
        }
        if self.adaptive.is_some() {
            d.masks.retain(|m| !is_smart_auto_mask(m));
        }
        let mine: Vec<u32> = d.masks.iter().map(|m| m.id).collect();
        let mut next = d.next_mask_id();
        for m in p.masks.iter().filter(|m| {
            (self.repair.is_some() && is_auto_repair(m)) || (self.adaptive.is_some() && is_smart_auto_mask(m))
        }) {
            let mut m = m.clone();
            if mine.contains(&m.id) {
                m.id = next;
                next += 1;
            }
            d.masks.push(m);
        }
    }
}

/// Mean probability of a selection over the photograph.
fn coverage(seg: &SegMask) -> f64 {
    let Some(l) = seg.logits() else { return 0.0 };
    if l.is_empty() {
        return 0.0;
    }
    l.iter().map(|&x| 1.0 / (1.0 + (-x as f64).exp())).sum::<f64>() / l.len() as f64
}


fn region_mask(id: u32, name: &str, seg: SegMask) -> Mask {
    Mask {
        id,
        name: name.to_string(),
        visible: true,
        invert: false,
        components: vec![MaskComponent {
            name: None,
            op: MaskOp::Add,
            invert: false,
            hidden: false,
            shape: MaskShape::Object { hint: Vec::new(), exclude: Vec::new(), seg: Some(seg), detail: Vec::new(), edge: 0.0 },
        }],
        adjust: LocalAdjustments::default(),
        refine: 0.0,
    }
}

/// The subject Smart Auto treats: a person or a salient object covering a real part of the
/// frame (not a speck in a landscape, not the whole frame).
fn usable_subject(sel: &Selection, p: &SubjectProfile) -> Result<f64, &'static str> {
    if sel.source == SubjectSource::Scene {
        return Err("no subject, only scenery: no subject mask");
    }
    let c = coverage(&sel.seg);
    if c < p.min_cover {
        return Err("subject too small to treat on its own");
    }
    if c > p.max_cover {
        return Err("subject fills the frame: global edit only");
    }
    Ok(c)
}

pub fn plan(inp: &Inputs) -> Plan {
    let (src, info, d) = (inp.src, inp.info, inp.current);
    let prof = &inp.options.profile;
    // 1. Global: white balance (a Custom/eyedropper one or a preset's is kept) and tone.
    let manual_wb = !matches!(d.wb.mode, WbMode::AsShot | WbMode::Auto);
    let mut wb = (!manual_wb).then(|| crate::auto::auto_wb_report_balanced(src, info));
    // Round 4: the planned white balance checked against independent estimators.
    let mut wb_gate = Vec::new();
    if let (Some(r), true) = (wb.as_mut(), prof.wb.gate) {
        let suite = crate::wb_suite::estimate(src, info);
        let (t, ti, notes) = crate::wb_suite::gate(r.temp, r.tint, info, &suite, prof.wb.full_agreement, prof.wb.min_scale);
        r.temp = t;
        r.tint = ti;
        wb_gate = notes;
    }
    let planned_wb = wb.as_ref().map(|r| {
        let mut w = d.wb;
        w.mode = WbMode::Auto;
        w.temp = r.temp;
        w.tint = r.tint;
        w
    });
    // Everything below starts from the photo without Smart Auto's earlier work, so a second tap
    // plans the same edit instead of building on the first.
    let mut base = reference(d);
    // Round 6: a Dehaze is Smart Auto's own when Smart Auto would set that same amount (at one of
    // the app's strengths) on the photo without it; it is then planned afresh like the rest.
    let mut dehaze_owned = false;
    if prof.guard.own_dehaze {
        if base.effects.dehaze.abs() < 0.001 {
            dehaze_owned = true;
        } else {
            let mut b0 = base.clone();
            b0.effects.dehaze = 0.0;
            let (s0, _) = global_tone(src, info, &b0, planned_wb, prof);
            let fresh = crate::scene_auto::evaluate(src, info, &s0).dehaze;
            let now = base.effects.dehaze;
            if fresh > 0.0
                && [0.6, 1.0, 1.3, inp.options.strength]
                    .iter()
                    .any(|k| ((fresh * k.clamp(0.0, 1.5)).round() - now).abs() < 0.5)
            {
                base = b0;
                dehaze_owned = true;
            }
        }
    }
    let (mut s, tone_audit) = global_tone(src, info, &base, planned_wb, prof);
    let a = tone_audit.final_tone.clone();
    let scene = crate::scene_auto::evaluate(src, info, &s);
    if s.effects.dehaze.abs() < 0.001 && scene.dehaze > 0.0 {
        s.effects.dehaze = scene.dehaze;
    }
    let portrait = inp
        .subject
        .as_ref()
        .is_some_and(|x| x.source == SubjectSource::Person && coverage(&x.seg) > prof.finish.portrait_cover);
    let finish = if prof.finish.enabled {
        finish_look(src, info, &mut s, portrait, &prof.finish)
    } else {
        let st = look(&crate::render(
            &lightcraft_raster::resample::fit(src, 256, 256, lightcraft_raster::resample::Filter::Box),
            info,
            &s,
            &crate::RenderRequest::fit(256, 256),
        )
        .image
        .data);
        FinishReport { before: st, after: st, notes: vec!["finish off in this profile"], ..Default::default() }
    };
    // 2. Auto Effects and Auto Detail.
    let detail = (inp.options.detail && prof.detail.enabled).then(|| crate::auto::auto_detail(inp.detail_src.unwrap_or(src), info));
    // Noise-aware local contrast: the noisier the photo (after the planned brightening), the
    // less Texture / Clarity — they sharpen noise as readily as detail.
    let noise_scale = {
        let e = &prof.effects;
        match &detail {
            Some(a) if e.noise_min_scale < 1.0 => {
                let n = a.nr_luminance + 4.0 * s.light.exposure.max(0.0);
                let t = ((n - e.noise_soft) / (e.noise_hard - e.noise_soft)).clamp(0.0, 1.0);
                1.0 - t * (1.0 - e.noise_min_scale)
            }
            _ => 1.0,
        }
    };
    let effects = (inp.options.effects && prof.effects.enabled).then(|| crate::auto::auto_effects(src, info));
    if let Some(e) = &effects {
        s.effects.texture = (e.texture * prof.effects.texture_scale * noise_scale).round();
        s.effects.clarity = (e.clarity * prof.effects.clarity_scale * noise_scale).round();
    }
    if let Some(a) = &detail {
        s.detail.nr_luminance = a.nr_luminance;
        s.detail.nr_color = a.nr_color;
        s.detail.nr_detail = a.nr_detail;
        s.detail.nr_color_detail = a.nr_color_detail;
        s.detail.nr_color_smoothness = a.nr_color_smoothness;
        s.detail.sharpen_amount = (a.sharpen_amount * prof.detail.sharpen_scale).round();
        if prof.detail.sharpened_overshoot > 0.0 && s.detail.sharpen_amount > 0.0 {
            let o = edge_overshoot(inp.detail_src.unwrap_or(src));
            if o > prof.detail.sharpened_overshoot {
                s.detail.sharpen_amount = 0.0; // the camera already sharpened this file
            }
        }
        s.detail.sharpen_radius = a.sharpen_radius;
        s.detail.sharpen_detail = a.sharpen_detail;
        s.detail.sharpen_masking = a.sharpen_masking;
    }
    // 3. The subject mask goes in first (unadjusted) so Auto Repair can see where the
    //    subject is: a dark background behind a subject is mostly left as it is.
    let mut adaptive = inp.options.adaptive.then(AdaptiveReport::default);
    if adaptive.is_some() {
        s.masks.retain(|m| !is_smart_auto_mask(m));
    }
    let mut subject_id = None;
    let mut subject_cov = 0.0;
    if let (Some(rep), Some(sel), true) = (adaptive.as_mut(), inp.subject.as_ref(), prof.subject.enabled) {
        match usable_subject(sel, &prof.subject).and_then(|c| match inp.sky.as_ref() {
            Some(k) if share_inside(&sel.seg, k) > prof.subject.max_inside_sky => {
                Err("the salient thing is part of the sky (a cloud): no subject mask")
            }
            _ => Ok(c),
        }) {
            Ok(c) => {
                let id = s.next_mask_id();
                s.masks.push(region_mask(id, SUBJECT_NAME, sel.seg.clone()));
                subject_id = Some(id);
                subject_cov = c;
            }
            Err(why) => rep.kept.push(why),
        }
    }
    // 4. Auto Repair, on the photo as Smart Auto leaves it.
    let repair = inp.options.repair.then(|| {
        let r = auto_repair_with_scene(src, info, &s, inp.scene);
        s.masks.retain(|m| !is_auto_repair(m));
        let mut next = s.next_mask_id();
        for m in &r.masks {
            let mut m = m.clone();
            m.id = next;
            next += 1;
            s.masks.push(m);
        }
        r.report
    });
    // Round 4: dusk and blue hour keep their mood.
    let dusk = if prof.dusk.enabled { dusk_guard(src, info, &base, inp.scene, &mut s, &prof.dusk) } else { None };
    // Round 6: night and low-key frames keep their darkness.
    let night_kind = if prof.night.enabled { night_kind(src, info, &base, inp.scene, &prof.night) } else { None };
    let mut night = night_kind.map(|k| format!("{k}: {}", cap_night(&mut s, &base, &prof.night)));
    // 5. Subject, background, sky: each tuned by the per-mask Auto, in that order, on the
    //    photo with everything before it applied.
    if let Some(rep) = adaptive.as_mut() {
        if let Some(id) = subject_id {
            let person = inp.subject.as_ref().is_some_and(|x| x.source == SubjectSource::Person);
            let (gt, gc) = (s.effects.texture, s.effects.clarity);
            let mut sp = prof.subject.clone();
            sp.object_texture_total *= noise_scale;
            sp.object_clarity_total *= noise_scale;
            sp.person_clarity_total *= noise_scale;
            tune(src, info, &mut s, id, rep, |a, r| subject_finish(a, r, person, gt, gc, &sp));
            // The background: only when the subject is a part of the picture, not most of it.
            if prof.background.enabled
                && subject_cov <= prof.background.max_subject_cover
                && let Some(bg) = inp.subject.as_ref().and_then(|x| background(&x.seg, inp.sky.as_ref()))
            {
                let id = s.next_mask_id();
                s.masks.push(region_mask(id, BACKGROUND_NAME, bg));
                // A background set back a little, never greyed or emptied of its colour.
                tune(src, info, &mut s, id, rep, |mut a, _| {
                    a.exposure = a.exposure.max(prof.background.darken_limit);
                    a.saturation = a.saturation.max(0.0);
                    a
                });
            }
        }
        if let (Some(sky), true) = (inp.sky.as_ref(), prof.sky.enabled) {
            let c = coverage(sky);
            if c >= prof.sky.min_cover {
                let id = s.next_mask_id();
                s.masks.push(region_mask(id, SKY_NAME, sky.clone()));
                tune(src, info, &mut s, id, rep, |a, r| sky_finish(a, r, &prof.sky));
            } else {
                rep.kept.push("sky too small to treat on its own");
            }
        }
    }
    // Auto strength, before the inspection: the limits below hold at every strength.
    let k = inp.options.strength.clamp(0.0, 1.5);
    if (k - 1.0).abs() > 1e-9 {
        scale_settings(&mut s, k, &base, info, wb.is_some());
        if prof.dusk.enabled {
            dusk_guard(src, info, &base, inp.scene, &mut s, &prof.dusk);
        }
    }
    // The night limits also cover the subject mask, tuned after the first pass.
    if let (Some(kind), Some(n)) = (night_kind, night.as_mut()) {
        let again = cap_night(&mut s, &base, &prof.night);
        if again != "nothing to limit" {
            *n = format!("{kind}: {again}");
        }
    }
    let guard = if prof.guard.enabled { final_guard(src, info, &base, &mut s, &prof.guard) } else { Vec::new() };
    Plan {
        settings: s,
        tone: a,
        tone_audit,
        scene,
        wb,
        repair,
        effects,
        detail,
        adaptive,
        finish,
        manual_wb,
        guard,
        noise_scale,
        wb_gate,
        dusk,
        night,
        dehaze_owned,
    }
}

/// The global tone plan on `base`: exposure, the tone sliders, the parametric curve and the
/// planned white balance (the enhancement moves left out when the profile asks for correction only).
fn global_tone(
    src: &Rgb32f,
    info: &SourceInfo,
    base: &DevelopSettings,
    planned_wb: Option<lightcraft_develop::WhiteBalance>,
    prof: &AutoProfile,
) -> (DevelopSettings, AutoToneAuditReport) {
    let tone_audit = crate::auto::smart_auto_tone_report_balanced_with_wb(src, info, base, planned_wb);
    let a = &tone_audit.final_tone;
    let mut s = base.clone();
    s.light.exposure = a.exposure;
    s.light.contrast = a.contrast;
    s.light.highlights = a.highlights;
    s.light.shadows = a.shadows;
    s.light.whites = a.whites;
    s.light.blacks = a.blacks;
    s.color.vibrance = a.vibrance;
    s.color.saturation = a.saturation;
    s.curve.shadows = a.curve_shadows;
    s.curve.darks = a.curve_darks;
    s.curve.lights = a.curve_lights;
    s.curve.highlights = a.curve_highlights;
    if let Some(w) = planned_wb {
        s.wb = w;
    }
    if !prof.tone.enhance {
        // technical correction only: the planner's enhancement moves are left out
        s.light.contrast = 0.0;
        s.color.vibrance = 0.0;
        s.color.saturation = 0.0;
        s.curve.shadows = 0.0;
        s.curve.darks = 0.0;
        s.curve.lights = 0.0;
        s.curve.highlights = 0.0;
    }
    (s, tone_audit)
}

/// Night or low-key, measured on the photo as it came in: a frame whose median sits at the bottom
/// of the range (the moon, a campfire, a white bird on black water), or a dark night sky over
/// anything. Dusk (a brighter sky) is the dusk guard's.
fn night_kind(
    src: &Rgb32f,
    info: &SourceInfo,
    before: &DevelopSettings,
    scene: Option<&SceneMap>,
    p: &crate::auto_profile::NightProfile,
) -> Option<&'static str> {
    const SIDE: usize = 256;
    let proxy = lightcraft_raster::resample::fit(src, SIDE, SIDE, lightcraft_raster::resample::Filter::Box);
    let img = crate::render(&proxy, info, before, &crate::RenderRequest::fit(SIDE, SIDE)).image;
    let (w, h) = (img.width, img.height);
    if w == 0 || h == 0 {
        return None;
    }
    let (mut all, mut sky) = (Vec::with_capacity(w * h), Vec::new());
    for y in 0..h {
        for x in 0..w {
            let c = img.data[y * w + x];
            let l = 0.2126 * c[0] as f64 + 0.7152 * c[1] as f64 + 0.0722 * c[2] as f64;
            all.push(l);
            if scene.is_some_and(|m| m.at((x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64) == crate::defect_repair::Group::Sky) {
                sky.push(l);
            }
        }
    }
    let med = |v: &mut Vec<f64>| {
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    let n = all.len() as f64;
    if med(&mut all) <= p.low_key_median {
        return Some("low-key");
    }
    if sky.len() as f64 >= n * p.sky_min_cover && med(&mut sky) <= p.sky_max_median {
        return Some("night sky");
    }
    None
}

/// The night limits: global brightening, the Dark-areas repair and the subject mask's brightening.
fn cap_night(s: &mut DevelopSettings, before: &DevelopSettings, p: &crate::auto_profile::NightProfile) -> String {
    let mut did = Vec::new();
    let lift = s.light.exposure - before.light.exposure;
    if lift > p.max_exposure {
        s.light.exposure = before.light.exposure + p.max_exposure;
        did.push(format!("exposure +{lift:.2} → +{:.2} EV", p.max_exposure));
    }
    for m in s.masks.iter_mut() {
        if m.name.starts_with("Auto Repair · Dark") && m.adjust.exposure > p.dark_repair_max {
            did.push(format!("dark areas +{:.2} → +{:.2} EV", m.adjust.exposure, p.dark_repair_max));
            m.adjust.exposure = p.dark_repair_max;
            m.adjust.shadows = m.adjust.shadows.min(20.0);
        }
        if m.name == SUBJECT_NAME && m.adjust.exposure > p.subject_max_exposure {
            did.push(format!("subject +{:.2} → +{:.2} EV", m.adjust.exposure, p.subject_max_exposure));
            m.adjust.exposure = p.subject_max_exposure;
        }
    }
    if did.is_empty() { "nothing to limit".into() } else { did.join(", ") }
}

/// Twilight: a sky between night and day over a dark foreground (the scene map says which is which,
/// measured on the photo as it came in). The plan's brightening and the Dark-areas repair are
/// limited so dusk stays dusk.
fn dusk_guard(
    src: &Rgb32f,
    info: &SourceInfo,
    before: &DevelopSettings,
    scene: Option<&crate::defect_repair::SceneMap>,
    s: &mut DevelopSettings,
    p: &crate::auto_profile::DuskProfile,
) -> Option<String> {
    let scene = scene?;
    const SIDE: usize = 256;
    let proxy = lightcraft_raster::resample::fit(src, SIDE, SIDE, lightcraft_raster::resample::Filter::Box);
    let img = crate::render(&proxy, info, before, &crate::RenderRequest::fit(SIDE, SIDE)).image;
    let (w, h) = (img.width, img.height);
    let (mut sky, mut ground) = (Vec::new(), Vec::new());
    for y in 0..h {
        for x in 0..w {
            let c = img.data[y * w + x];
            let l = 0.2126 * c[0] as f64 + 0.7152 * c[1] as f64 + 0.0722 * c[2] as f64;
            let g = scene.at((x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64);
            if g == crate::defect_repair::Group::Sky { sky.push(l) } else { ground.push(l) }
        }
    }
    let n = (w * h) as f64;
    if (sky.len() as f64) < n * p.sky_min_cover || ground.is_empty() {
        return None;
    }
    let med = |v: &mut Vec<f64>| {
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    let (sm, gm) = (med(&mut sky), med(&mut ground));
    if !(p.sky_min_median..=p.sky_max_median).contains(&sm) || gm > p.ground_max_median {
        return None;
    }
    let mut did = Vec::new();
    let lift = s.light.exposure - before.light.exposure;
    if lift > p.max_exposure {
        s.light.exposure = before.light.exposure + p.max_exposure;
        did.push(format!("exposure +{lift:.2} → +{:.2} EV", p.max_exposure));
    }
    for m in s.masks.iter_mut().filter(|m| m.name.starts_with("Auto Repair · Dark")) {
        if m.adjust.exposure > p.dark_repair_max {
            did.push(format!("dark areas +{:.2} → +{:.2} EV", m.adjust.exposure, p.dark_repair_max));
            m.adjust.exposure = p.dark_repair_max;
            m.adjust.shadows = m.adjust.shadows.min(25.0);
        }
    }
    Some(format!("dusk (sky {sm:.0}, foreground {gm:.0}): {}", if did.is_empty() { "nothing to limit".into() } else { did.join(", ") }))
}

/// The final inspection: the whole planned edit rendered against the photo as it came in. New
/// white clipping past the limit is taken back (Whites, then Highlights, then up to 0.4 EV of
/// the planned brightening, together, by the least that meets the limit); new black clipping
/// likewise (Blacks, Shadows). Local masks are left as they were tuned.
fn final_guard(src: &Rgb32f, info: &SourceInfo, before: &DevelopSettings, s: &mut DevelopSettings, g: &crate::auto_profile::GuardProfile) -> Vec<String> {
    const SIDE: usize = 320;
    let proxy = lightcraft_raster::resample::fit(src, SIDE, SIDE, lightcraft_raster::resample::Filter::Box);
    let req = crate::RenderRequest::fit(SIDE, SIDE);
    let measure = |t: &DevelopSettings| look(&crate::render(&proxy, info, t, &req).image.data);
    let orig = measure(before);
    let mut notes = Vec::new();
    for m in s.masks.iter_mut().filter(|m| m.name.starts_with("Auto Repair · Dark")) {
        if m.adjust.exposure > g.dark_repair_max {
            notes.push(format!("dark areas +{:.2} → +{:.2} EV", m.adjust.exposure, g.dark_repair_max));
            m.adjust.exposure = g.dark_repair_max;
            m.adjust.shadows = m.adjust.shadows.min(30.0);
        }
    }
    let tone = |t: &DevelopSettings| tone_colour(&crate::render(&proxy, info, t, &req).image.data);
    let t0 = tone(before);
    // the edit may not flatten the photo: shadow lifts and highlight pulls are taken back first
    if g.contrast_floor > 0.0 && t0.l_std > 1e-6 {
        let now = tone(s);
        let floor = t0.l_std * g.contrast_floor;
        if now.l_std < floor {
            let base = s.clone();
            let at = |k: f64| {
                let mut t = base.clone();
                if t.light.shadows > 0.0 {
                    t.light.shadows = (base.light.shadows * (1.0 - k)).round();
                }
                if t.light.highlights < 0.0 {
                    t.light.highlights = (base.light.highlights * (1.0 - 0.6 * k)).round();
                }
                t.light.contrast = (base.light.contrast + 12.0 * k).round();
                for (m, b) in t.masks.iter_mut().zip(base.masks.iter()) {
                    if m.name.starts_with("Auto Repair · Dark") {
                        m.adjust.exposure = b.adjust.exposure * (1.0 - k);
                        m.adjust.shadows = (b.adjust.shadows * (1.0 - k)).round();
                    }
                    // highlight pulls on a bright sky flatten it to grey just as surely
                    if m.name.starts_with("Auto Repair · Blown") || m.name == SKY_NAME {
                        if b.adjust.highlights < 0.0 {
                            m.adjust.highlights = (b.adjust.highlights * (1.0 - 0.6 * k)).round();
                        }
                        if b.adjust.whites < 0.0 {
                            m.adjust.whites = (b.adjust.whites * (1.0 - 0.6 * k)).round();
                        }
                        m.adjust.dehaze = (b.adjust.dehaze * (1.0 - k)).round();
                        if b.adjust.exposure < 0.0 {
                            m.adjust.exposure = b.adjust.exposure * (1.0 - k);
                        }
                    }
                }
                t
            };
            let k = crate::mask_auto::smallest_reaching(|k| tone(&at(k)).l_std >= floor);
            let t = at(k);
            notes.push(format!("contrast kept: × {:.2} → × {:.2} (shadow lifts × {:.2})", now.l_std / t0.l_std, tone(&t).l_std / t0.l_std, 1.0 - k));
            *s = t;
        }
    }
    // colour: vivid stays vivid, not neon
    if g.chroma_p95_gain > 0.0 {
        let now = tone(s);
        let ok = |c: &ToneColour| (c.c_p95 <= t0.c_p95 * g.chroma_p95_gain || c.c_p95 <= 0.10) && c.c_mean <= t0.c_mean * g.chroma_mean_gain.max(1.0);
        if !ok(&now) {
            let base = s.clone();
            let at = |k: f64| {
                let mut t = base.clone();
                t.color.vibrance = (base.color.vibrance.max(0.0) * (1.0 - k) + base.color.vibrance.min(0.0)).round();
                t.color.saturation = (base.color.saturation.max(0.0) * (1.0 - k) + base.color.saturation.min(0.0)).round();
                for (m, b) in t.masks.iter_mut().zip(base.masks.iter()) {
                    if b.adjust.saturation > 0.0 {
                        m.adjust.saturation = (b.adjust.saturation * (1.0 - k)).round();
                    }
                }
                t
            };
            let k = crate::mask_auto::smallest_reaching(|k| ok(&tone(&at(k))));
            let t = at(k);
            notes.push(format!(
                "colour held: vivid-end chroma × {:.2} → × {:.2} (vibrance {:+} → {:+})",
                now.c_p95 / t0.c_p95.max(1e-6),
                tone(&t).c_p95 / t0.c_p95.max(1e-6),
                base.color.vibrance,
                t.color.vibrance
            ));
            *s = t;
        }
    }
    let now = measure(s);
    let wl = orig.white_clip + g.white_clip;
    if now.white_clip > wl {
        let (w0, h0, e0) = (s.light.whites, s.light.highlights, s.light.exposure);
        let back_e = (e0 - before.light.exposure).clamp(0.0, 0.4);
        let at = |k: f64| {
            let mut t = s.clone();
            t.light.whites = (w0 - k * (w0 + 30.0).max(0.0)).round();
            t.light.highlights = (h0 - k * (h0 + 60.0).max(0.0)).round();
            t.light.exposure = e0 - k * back_e;
            t
        };
        let k = crate::mask_auto::smallest_reaching(|k| measure(&at(k)).white_clip <= wl);
        let t = at(k);
        notes.push(format!(
            "highlights held: new white clipping {:.2} % → {:.2} % (whites {:+}, highlights {:+}, exposure {:+.2})",
            (now.white_clip - orig.white_clip) * 100.0,
            (measure(&t).white_clip - orig.white_clip) * 100.0,
            t.light.whites - w0,
            t.light.highlights - h0,
            t.light.exposure - e0
        ));
        s.light.whites = t.light.whites;
        s.light.highlights = t.light.highlights;
        s.light.exposure = t.light.exposure;
    }
    let now = measure(s);
    let bl = orig.black_clip + g.black_clip;
    if now.black_clip > bl {
        let (b0, sh0) = (s.light.blacks, s.light.shadows);
        let at = |k: f64| {
            let mut t = s.clone();
            t.light.blacks = (b0 + k * (-b0).max(0.0) + k * 10.0).round();
            t.light.shadows = (sh0 + k * 15.0).round();
            t
        };
        let k = crate::mask_auto::smallest_reaching(|k| measure(&at(k)).black_clip <= bl);
        let t = at(k);
        notes.push(format!(
            "shadows held: new black clipping {:.2} % → {:.2} % (blacks {:+}, shadows {:+})",
            (now.black_clip - orig.black_clip) * 100.0,
            (measure(&t).black_clip - orig.black_clip) * 100.0,
            t.light.blacks - b0,
            t.light.shadows - sh0
        ));
        s.light.blacks = t.light.blacks;
        s.light.shadows = t.light.shadows;
    }
    notes
}

/// A subject's presence: a touch of texture and clarity on things, gentler on people (skin).
///
/// People are never brightened through their own mask: from pixels a person in shade and a
/// darker-skinned person in good light look alike, and lightening someone's skin is not an
/// edit. How bright people are is left to the global exposure and to the backlit-people
/// repair, which go by the light around them. Their mask may bring down an overexposed
/// person, recover highlights and set the white point.
fn subject_finish(
    mut a: LocalAdjustments,
    r: &crate::mask_auto::RegionStats,
    person: bool,
    global_texture: f64,
    global_clarity: f64,
    p: &SubjectProfile,
) -> LocalAdjustments {
    if r.chroma < p.colourful_min {
        a.saturation = a.saturation.min(0.0); // a white bird, a grey koala: no colour to add
    }
    if person {
        a.exposure = a.exposure.min(0.0);
        a.shadows = a.shadows.min(0.0);
        // presence without grit: up to clarity 10 in all with the global Auto Effects
        a.clarity = a.clarity.max((p.person_clarity_total - global_clarity).clamp(0.0, p.person_clarity_max));
        a.saturation = a.saturation.min(p.person_saturation_max);
    } else {
        a.exposure = a.exposure.clamp(p.object_exposure_min, p.object_exposure_max);
        // texture / clarity topped up to a total with Auto Effects, never stacked past it
        a.texture = a.texture.max((p.object_texture_total - global_texture).clamp(0.0, p.object_texture_max));
        a.clarity = a.clarity.max((p.object_clarity_total - global_clarity).clamp(0.0, p.object_clarity_max));
    }
    a
}

/// Run the per-mask Auto on mask `id`; a mask it cannot tune (or that ends up doing nothing)
/// is removed again.
fn tune(
    src: &Rgb32f,
    info: &SourceInfo,
    s: &mut DevelopSettings,
    id: u32,
    rep: &mut AdaptiveReport,
    finish: impl Fn(LocalAdjustments, &crate::mask_auto::RegionStats) -> LocalAdjustments,
) {
    let Some(i) = s.masks.iter().position(|m| m.id == id) else { return };
    match mask_auto(src, info, s, id) {
        Ok(MaskAutoReport { adjust, coverage, notes, before, .. }) => {
            let adjust = finish(adjust, &before);
            if adjust == LocalAdjustments::default() {
                rep.kept.push("region already right: no mask");
                s.masks.remove(i);
                return;
            }
            s.masks[i].adjust = adjust;
            rep.regions.push(RegionReport { name: s.masks[i].name.clone(), coverage, adjust, notes });
        }
        Err(why) => {
            rep.kept.push(why);
            s.masks.remove(i);
        }
    }
}

/// The background: neither the subject nor the sky (probabilities multiplied, on the
/// subject's grid).
fn background(subject: &SegMask, sky: Option<&SegMask>) -> Option<SegMask> {
    let ls = subject.logits()?;
    let side = subject.side as usize;
    if side == 0 || ls.len() < side * side {
        return None;
    }
    let sky = sky.and_then(|k| Some((k.logits()?, k.side as usize))).filter(|(l, n)| *n > 0 && l.len() >= n * n);
    let sig = |x: f32| 1.0 / (1.0 + (-x).exp());
    let mut out = vec![0f32; side * side];
    for y in 0..side {
        for x in 0..side {
            let mut p = 1.0 - sig(ls[y * side + x]);
            if let Some((lk, n)) = &sky {
                let fx = ((x as f32 + 0.5) / side as f32 * *n as f32 - 0.5).clamp(0.0, (*n - 1) as f32);
                let fy = ((y as f32 + 0.5) / side as f32 * *n as f32 - 0.5).clamp(0.0, (*n - 1) as f32);
                let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
                let (x1, y1) = ((x0 + 1).min(n - 1), (y0 + 1).min(n - 1));
                let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
                let at = |xx: usize, yy: usize| sig(lk[yy * n + xx]);
                let k = (at(x0, y0) * (1.0 - tx) + at(x1, y0) * tx) * (1.0 - ty) + (at(x0, y1) * (1.0 - tx) + at(x1, y1) * tx) * ty;
                p *= 1.0 - k;
            }
            let p = p.clamp(1e-6, 1.0 - 1e-6);
            out[y * side + x] = (p / (1.0 - p)).ln().clamp(-15.8, 15.8);
        }
    }
    Some(SegMask { rect: subject.rect, ..SegMask::from_logits(side, &out) })
}

/// What the finishing step did to the global sliders.
#[derive(Clone, Debug, Default, Serialize)]
pub struct FinishReport {
    pub whites: f64,
    pub blacks: f64,
    pub contrast: f64,
    pub vibrance: f64,
    pub before: LookStats,
    pub after: LookStats,
    pub notes: Vec<&'static str>,
}

/// The look of a render: luma percentiles, mean colourfulness, clipping.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct LookStats {
    pub p02: f64,
    pub p05: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub chroma: f64,
    pub white_clip: f64,
    pub black_clip: f64,
}

#[derive(Clone, Copy, Debug, Default)]
struct ToneColour {
    l_std: f64,
    c_p95: f64,
    c_mean: f64,
}

/// OKLab lightness spread and chroma distribution of a display render.
fn tone_colour(img: &[[u8; 4]]) -> ToneColour {
    fn lin(v: u8) -> f64 {
        let x = v as f64 / 255.0;
        if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
    }
    let mut ls = Vec::with_capacity(img.len());
    let mut cs = Vec::with_capacity(img.len());
    for p in img {
        let (r, g, b) = (lin(p[0]), lin(p[1]), lin(p[2]));
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        let ll = 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s;
        let a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s;
        let bb = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s;
        ls.push(ll);
        cs.push((a * a + bb * bb).sqrt());
    }
    if ls.is_empty() {
        return ToneColour::default();
    }
    let n = ls.len() as f64;
    let mean = ls.iter().sum::<f64>() / n;
    let l_std = (ls.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n).sqrt();
    let c_mean = cs.iter().sum::<f64>() / n;
    cs.sort_by(|a, b| a.total_cmp(b));
    ToneColour { l_std, c_p95: cs[((cs.len() - 1) as f64 * 0.95) as usize], c_mean }
}

/// How much a file has already been sharpened: overshoot beside strong edges relative to the edge
/// contrast itself, on a native-resolution window at the centre (phone JPEGs score high).
fn edge_overshoot(src: &Rgb32f) -> f64 {
    let side = 768.min(src.width).min(src.height);
    if side < 64 {
        return 0.0;
    }
    let (x0, y0) = ((src.width - side) / 2, (src.height - side) / 2);
    let mut l = vec![0f32; side * side];
    for y in 0..side {
        for x in 0..side {
            let c = src.data[(y0 + y) * src.width + x0 + x];
            l[y * side + x] = (0.2627 * c[0] + 0.6780 * c[1] + 0.0593 * c[2]).max(0.0).powf(1.0 / 2.2);
        }
    }
    let boxb = |v: &[f32], r: usize| -> Vec<f32> {
        let n = side;
        let mut tmp = vec![0f32; n * n];
        let mut out = vec![0f32; n * n];
        for y in 0..n {
            for x in 0..n {
                let (a, b) = (x.saturating_sub(r), (x + r).min(n - 1));
                tmp[y * n + x] = v[y * n + a..=y * n + b].iter().sum::<f32>() / (b - a + 1) as f32;
            }
        }
        for y in 0..n {
            for x in 0..n {
                let (a, b) = (y.saturating_sub(r), (y + r).min(n - 1));
                out[y * n + x] = (a..=b).map(|yy| tmp[yy * n + x]).sum::<f32>() / (b - a + 1) as f32;
            }
        }
        out
    };
    let s1 = boxb(&boxb(&l, 1), 1);
    let s2 = boxb(&boxb(&l, 2), 2);
    let n = side;
    let mut g = vec![0f32; n * n];
    for y in 1..n - 1 {
        for x in 1..n - 1 {
            let gx = s1[y * n + x + 1] - s1[y * n + x - 1];
            let gy = s1[(y + 1) * n + x] - s1[(y - 1) * n + x];
            g[y * n + x] = (gx * gx + gy * gy).sqrt();
        }
    }
    let mut sorted = g.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let thr = sorted[(sorted.len() as f64 * 0.97) as usize];
    if thr <= 1e-4 {
        return 0.0;
    }
    let strong: Vec<bool> = g.iter().map(|v| *v > thr).collect();
    let (mut on, mut non, mut near, mut nnear) = (0f64, 0f64, 0f64, 0f64);
    for y in 2..n - 2 {
        for x in 2..n - 2 {
            let i = y * n + x;
            let d = (l[i] - s2[i]).abs() as f64;
            if strong[i] {
                on += d;
                non += 1.0;
            } else if (y - 2..=y + 2).any(|yy| (x - 2..=x + 2).any(|xx| strong[yy * n + xx])) {
                near += d;
                nnear += 1.0;
            }
        }
    }
    if non < 1.0 || nnear < 1.0 {
        return 0.0;
    }
    (near / nnear) / (on / non)
}

fn look(img: &[[u8; 4]]) -> LookStats {
    let mut l: Vec<f64> = Vec::with_capacity(img.len());
    let (mut c, mut nc, mut wc, mut bc) = (0.0, 0.0, 0.0, 0.0);
    for p in img {
        let v = 0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64;
        l.push(v);
        let (hi, lo) = (p[0].max(p[1]).max(p[2]) as f64, p[0].min(p[1]).min(p[2]) as f64);
        if v > 20.0 && v < 235.0 {
            c += (hi - lo) / 255.0;
            nc += 1.0;
        }
        if hi >= 254.0 {
            wc += 1.0;
        }
        if hi <= 3.0 {
            bc += 1.0;
        }
    }
    if l.is_empty() {
        return LookStats::default();
    }
    l.sort_by(|a, b| a.total_cmp(b));
    let q = |x: f64| l[((l.len() - 1) as f64 * x) as usize];
    let n = l.len() as f64;
    LookStats {
        p02: q(0.02),
        p05: q(0.05),
        p50: q(0.5),
        p95: q(0.95),
        p99: q(0.99),
        chroma: if nc > 0.0 { c / nc } else { 0.0 },
        white_clip: wc / n,
        black_clip: bc / n,
    }
}

/// Global finish: a photo that ends up flat — whites that never reach white, blacks that
/// never reach black, washed colour — is given a full tonal range and real colour, the way
/// an editor finishes a photo after the basic corrections. Each slider is moved only as far
/// as its target, measured on renders, and never into new clipping. A photo already at its
/// targets (most finished edits) is not touched; night, low-key and black-and-white photos
/// keep their look.
fn finish_look(src: &Rgb32f, info: &SourceInfo, s: &mut DevelopSettings, portrait: bool, fp: &FinishProfile) -> FinishReport {
    const SIDE: usize = 256;
    let proxy = lightcraft_raster::resample::fit(src, SIDE, SIDE, lightcraft_raster::resample::Filter::Box);
    let req = crate::RenderRequest::fit(SIDE, SIDE);
    let measure = |t: &DevelopSettings| look(&crate::render(&proxy, info, t, &req).image.data);
    let before = look(&crate::render(&proxy, info, s, &req).image.data);
    let mut rep = FinishReport { before, after: before, ..Default::default() };
    let low_key = before.p50 < fp.low_key_median || before.p95 < fp.low_key_p95;
    let mono = before.chroma < 0.03;
    if low_key {
        rep.notes.push("night or low-key: look kept");
        return rep;
    }
    let base_clip_w = before.white_clip;
    let base_clip_b = before.black_clip;
    // Whites: the brightest real tones near white (p99 to ~238), no more than 0.4 % newly clipped.
    if before.p99 < fp.whites_trigger_p99 {
        let w0 = s.light.whites;
        let room = (fp.whites_cap - w0).max(0.0);
        let at = |k: f64| {
            let mut t = s.clone();
            t.light.whites = (w0 + room * k).round();
            t
        };
        let k = crate::mask_auto::smallest_reaching(|k| measure(&at(k)).p99 >= fp.whites_target_p99);
        let k = k * crate::mask_auto::largest_passing(|x| measure(&at(k * x)).white_clip <= base_clip_w + fp.whites_clip_allowance);
        let t = at(k);
        if t.light.whites != w0 {
            rep.whites = t.light.whites - w0;
            s.light.whites = t.light.whites;
            rep.notes.push("whites set to white");
        }
    }
    // Blacks: the darkest real tones near black (p02 to ~10), no more than 0.6 % newly crushed.
    let now = measure(s);
    // Not on a portrait: dark hair and clothes lose their detail long before they read as
    // "deep blacks".
    if (fp.blacks_on_portraits || !portrait) && now.p02 > fp.blacks_trigger_p02 && now.p05 < fp.blacks_need_p05 {
        let b0 = s.light.blacks;
        let room = (b0 - fp.blacks_cap).max(0.0);
        let at = |k: f64| {
            let mut t = s.clone();
            t.light.blacks = (b0 - room * k).round();
            t
        };
        let k = crate::mask_auto::smallest_reaching(|k| measure(&at(k)).p02 <= fp.blacks_target_p02);
        let k = k * crate::mask_auto::largest_passing(|x| measure(&at(k * x)).black_clip <= base_clip_b + fp.blacks_clip_allowance);
        let t = at(k);
        if t.light.blacks != b0 {
            rep.blacks = t.light.blacks - b0;
            s.light.blacks = t.light.blacks;
            rep.notes.push("blacks set to black");
        }
    }
    // Contrast: a midtone spread an edited photo has (p05..p95 at least 175 levels).
    let now = measure(s);
    if now.p95 - now.p05 < fp.contrast_spread {
        let c0 = s.light.contrast;
        let room = (fp.contrast_cap - c0).max(0.0);
        let at = |k: f64| {
            let mut t = s.clone();
            t.light.contrast = (c0 + room * k).round();
            t
        };
        let k = crate::mask_auto::smallest_reaching(|k| {
            let m = measure(&at(k));
            m.p95 - m.p05 >= fp.contrast_spread
        });
        let k = k * crate::mask_auto::largest_passing(|x| {
            let m = measure(&at(k * x));
            m.white_clip <= base_clip_w + 0.006 && m.black_clip <= base_clip_b + 0.008
        });
        let t = at(k);
        if t.light.contrast != c0 {
            rep.contrast = t.light.contrast - c0;
            s.light.contrast = t.light.contrast;
            rep.notes.push("contrast added");
        }
    }
    // Colour: vibrance (which spares skin and already-strong colours) toward a lively level.
    let now = measure(s);
    // About +10 % more colour (richer, still natural: a muted scene stays a muted scene), at
    // most +15 vibrance and 30 in all; an already colourful photo is left as it is.
    let goal = now.chroma * fp.colour_gain;
    if !mono && now.chroma < fp.colour_ceiling {
        let v0 = s.color.vibrance;
        // portraits: less (vibrance warms brown hair toward orange)
        let room = (fp.vibrance_cap - v0).clamp(0.0, if portrait { fp.vibrance_step_portrait } else { fp.vibrance_step });
        let at = |k: f64| {
            let mut t = s.clone();
            t.color.vibrance = (v0 + room * k).round();
            t
        };
        let k = crate::mask_auto::smallest_reaching(|k| measure(&at(k)).chroma >= goal);
        let t = at(k);
        if t.color.vibrance != v0 {
            rep.vibrance = t.color.vibrance - v0;
            s.color.vibrance = t.color.vibrance;
            rep.notes.push("colour brought up");
        }
    }
    rep.after = measure(s);
    rep
}

/// The sky, as Lightroom's adaptive sky presets treat it: a blue sky deeper and richer, a
/// grey or stormy one with its cloud detail brought out; sunset and night skies keep theirs.
fn sky_finish(mut a: LocalAdjustments, r: &crate::mask_auto::RegionStats, p: &SkyProfile) -> LocalAdjustments {
    if r.median < p.night_median {
        return LocalAdjustments::default(); // night or a dark storm: its mood (no mask)
    }
    let warm = r.blueness < -6.0 && r.chroma > 0.10;
    if warm {
        return a; // sunset / golden hour
    }
    let storm = r.median - r.p10 > p.storm_spread;
    if r.blueness > p.blue_blueness && !storm {
        // a pale or washed blue gets colour back; a deep blue sky only keeps its clouds
        a.highlights = a.highlights.min(p.blue_highlights);
        if r.chroma < p.pale_chroma {
            a.saturation = a.saturation.max(p.pale_saturation).min(p.pale_saturation_max);
        } else {
            a.saturation = a.saturation.min(0.0);
        }
        a.dehaze = a.dehaze.min(0.0);
    } else {
        a.highlights = a.highlights.min(p.grey_highlights);
        a.dehaze = a.dehaze.max(p.grey_dehaze);
        a.clarity = a.clarity.max(p.grey_clarity);
        if storm {
            a.saturation = a.saturation.min(0.0); // storm clouds keep their grey
        }
    }
    a
}

/// Share of selection `a` (probability-weighted) that lies where `b` is more likely than not.
fn share_inside(a: &SegMask, b: &SegMask) -> f64 {
    let (Some(la), Some(lb)) = (a.logits(), b.logits()) else { return 0.0 };
    let (na, nb) = (a.side as usize, b.side as usize);
    if na == 0 || nb == 0 || la.len() < na * na || lb.len() < nb * nb {
        return 0.0;
    }
    let (mut tot, mut inside) = (0.0, 0.0);
    for y in 0..na {
        for x in 0..na {
            let p = 1.0 / (1.0 + (-la[y * na + x] as f64).exp());
            let (bx, by) = ((x * nb / na).min(nb - 1), (y * nb / na).min(nb - 1));
            tot += p;
            if lb[by * nb + bx] > 0.0 {
                inside += p;
            }
        }
    }
    if tot > 0.0 { inside / tot } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lin(v: f32) -> f32 {
        let x = v / 255.0;
        if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
    }

    /// A 240x160 scene: sky (top 40 %) of `sky` sRGB, ground below of `ground`, and a subject
    /// block in the lower middle of `subj`, each with a little texture.
    fn scene(sky: [f32; 3], ground: [f32; 3], subj: [f32; 3]) -> Rgb32f {
        Rgb32f::from_fn(240, 160, |x, y| {
            let t = (((x * 7 + y * 13) % 11) as f32 - 5.0) * 1.5;
            let c = if y < 64 {
                sky
            } else if (90..150).contains(&x) && (80..150).contains(&y) {
                subj
            } else {
                ground
            };
            [lin((c[0] + t).clamp(0.0, 255.0)), lin((c[1] + t).clamp(0.0, 255.0)), lin((c[2] + t).clamp(0.0, 255.0))]
        })
    }

    fn grid(f: impl Fn(f64, f64) -> bool) -> SegMask {
        let n = 64;
        let l: Vec<f32> = (0..n * n)
            .map(|i| if f((i % n) as f64 / n as f64, (i / n) as f64 / n as f64) { 6.0 } else { -6.0 })
            .collect();
        SegMask::from_logits(n, &l)
    }

    fn subject_grid() -> SegMask {
        grid(|u, v| (0.375..0.625).contains(&u) && (0.5..0.94).contains(&v))
    }

    fn sky_grid() -> SegMask {
        grid(|_, v| v < 0.4)
    }

    fn run(src: &Rgb32f, subject: Option<Selection>, sky: Option<SegMask>) -> Plan {
        let info = SourceInfo::default();
        let d = DevelopSettings::default();
        plan(&Inputs {
            src,
            detail_src: None,
            info: &info,
            current: &d,
            scene: None,
            subject,
            sky,
            options: Options { repair: false, detail: false, ..Options::default() },
        })
    }

    fn region<'a>(p: &'a Plan, name: &str) -> Option<&'a RegionReport> {
        p.adaptive.as_ref()?.regions.iter().find(|r| r.name.ends_with(name))
    }

    #[test]
    fn a_dark_person_is_never_brightened_through_their_mask_but_a_dark_flower_is() {
        let src = scene([120.0, 170.0, 230.0], [110.0, 140.0, 80.0], [45.0, 35.0, 30.0]);
        let person = run(&src, Some(Selection { seg: subject_grid(), source: SubjectSource::Person }), Some(sky_grid()));
        if let Some(r) = region(&person, "Subject") {
            assert!(r.adjust.exposure <= 0.0 && r.adjust.shadows <= 0.0, "{:?}", r.adjust);
        }
        let flower = run(&src, Some(Selection { seg: subject_grid(), source: SubjectSource::Object }), Some(sky_grid()));
        let r = region(&flower, "Subject").expect("subject treated");
        assert!(r.adjust.exposure > 0.0 || r.adjust.shadows > 0.0, "{:?}", r.adjust);
        assert!(r.adjust.texture > 0.0 && r.adjust.clarity > 0.0, "presence");
    }

    #[test]
    fn scenery_a_speck_and_a_cloud_are_not_subjects() {
        let src = scene([120.0, 170.0, 230.0], [110.0, 140.0, 80.0], [200.0, 60.0, 80.0]);
        for (seg, source) in [
            (subject_grid(), SubjectSource::Scene),
            (grid(|u, v| (0.5..0.55).contains(&u) && (0.6..0.65).contains(&v)), SubjectSource::Object),
            (grid(|u, v| (0.3..0.6).contains(&u) && (0.1..0.3).contains(&v)), SubjectSource::Object),
        ] {
            let p = run(&src, Some(Selection { seg, source }), Some(sky_grid()));
            assert!(region(&p, "Subject").is_none());
            assert!(p.settings.masks.iter().all(|m| m.name != SUBJECT_NAME));
        }
    }

    #[test]
    fn the_background_leaves_out_the_sky_and_is_only_set_back_gently() {
        let bg = background(&subject_grid(), Some(&sky_grid())).unwrap();
        let l = bg.logits().unwrap();
        let n = bg.side as usize;
        assert!(l[5 * n + 5] < 0.0, "sky is not background");
        assert!(l[60 * n + 5] > 0.0, "ground is background");
        assert!(l[50 * n + 32] < 0.0, "subject is not background");
        // a background brighter than its subject
        let src = scene([120.0, 170.0, 230.0], [215.0, 215.0, 205.0], [120.0, 60.0, 70.0]);
        let p = run(&src, Some(Selection { seg: subject_grid(), source: SubjectSource::Object }), Some(sky_grid()));
        if let Some(r) = region(&p, "Background") {
            assert!(r.adjust.exposure >= -0.35 && r.adjust.exposure <= 0.0, "{:?}", r.adjust);
            assert!(r.adjust.saturation >= 0.0);
        }
    }

    #[test]
    fn a_pale_sky_gets_its_blue_back_a_deep_one_keeps_its_own_and_night_is_left_alone() {
        let pale = run(&scene([200.0, 210.0, 225.0], [110.0, 140.0, 80.0], [110.0, 140.0, 80.0]), None, Some(sky_grid()));
        let r = region(&pale, "Sky").expect("pale blue sky treated");
        assert!(r.adjust.saturation > 0.0 && r.adjust.highlights < 0.0, "{:?}", r.adjust);
        let deep = run(&scene([40.0, 110.0, 230.0], [110.0, 140.0, 80.0], [110.0, 140.0, 80.0]), None, Some(sky_grid()));
        if let Some(r) = region(&deep, "Sky") {
            assert!(r.adjust.saturation <= 0.0 && r.adjust.dehaze <= 0.0, "{:?}", r.adjust);
        }
        let night = run(&scene([10.0, 14.0, 40.0], [30.0, 30.0, 25.0], [30.0, 30.0, 25.0]), None, Some(sky_grid()));
        assert!(region(&night, "Sky").is_none());
    }

    #[test]
    fn a_flat_photo_is_finished_and_a_low_key_one_kept() {
        // flat: everything between 90 and 160
        let flat = Rgb32f::from_fn(200, 150, |x, y| {
            let v = 90.0 + 70.0 * (x as f32 / 199.0) * (0.6 + 0.4 * (y as f32 / 149.0));
            [lin(v * 1.05), lin(v), lin(v * 0.85)]
        });
        let p = run(&flat, None, None);
        let f = &p.finish;
        assert!(f.whites > 0.0 || f.blacks < 0.0 || f.contrast > 0.0, "{f:?}");
        assert!(f.after.p95 - f.after.p05 > f.before.p95 - f.before.p05, "{f:?}");
        assert!(f.after.white_clip <= f.before.white_clip + 0.01);
        let night = scene([8.0, 10.0, 30.0], [25.0, 22.0, 18.0], [60.0, 50.0, 40.0]);
        let p = run(&night, None, None);
        assert!(p.finish.notes.contains(&"night or low-key: look kept"), "{:?}", p.finish);
    }

    #[test]
    fn rerunning_replaces_smart_auto_masks_and_keeps_the_persons_own() {
        let src = scene([150.0, 190.0, 235.0], [110.0, 140.0, 80.0], [200.0, 60.0, 80.0]);
        let info = SourceInfo::default();
        let mut d = DevelopSettings::default();
        d.masks.push(Mask { id: 1, name: "Mine".into(), ..Mask::default() });
        for _ in 0..2 {
            let p = plan(&Inputs {
                src: &src,
                detail_src: None,
                info: &info,
                current: &d,
                scene: None,
                subject: Some(Selection { seg: subject_grid(), source: SubjectSource::Object }),
                sky: Some(sky_grid()),
                options: Options { detail: false, ..Options::default() },
            });
            p.apply(&mut d);
        }
        assert_eq!(d.masks.iter().filter(|m| m.name == "Mine").count(), 1);
        let ours = d.masks.iter().filter(|m| is_smart_auto_mask(m)).count();
        assert!(ours >= 1 && ours <= 3, "{ours}");
        let mut ids: Vec<u32> = d.masks.iter().map(|m| m.id).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n);
    }
}
