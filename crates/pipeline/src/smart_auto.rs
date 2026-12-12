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
use crate::auto::{AutoDetail, AutoEffects, AutoToneAuditReport, AutoWbReport};
use crate::defect_repair::{AutoRepairReport, SceneMap, auto_repair_with_scene, is_auto_repair};
use crate::mask_auto::{MaskAutoReport, mask_auto};
use crate::light_level::{Light, LightLevel};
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
}

impl Default for Options {
    fn default() -> Self {
        Options { repair: true, effects: true, detail: true, adaptive: true }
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
    /// The light of the photograph as shot, which every step goes by (v0.6.34).
    pub light: LightLevel,
    /// The final check on the whole edit's colour (v0.6.34).
    pub colour: ColourCheck,
}

impl Plan {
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
        if d.effects.dehaze.abs() < 0.001 && p.effects.dehaze > 0.0 {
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

fn negated(seg: &SegMask) -> Option<SegMask> {
    let l = seg.logits()?;
    let n: Vec<f32> = l.iter().map(|x| -x).collect();
    Some(SegMask { rect: seg.rect, ..SegMask::from_logits(seg.side as usize, &n) })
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
fn usable_subject(sel: &Selection) -> Result<f64, &'static str> {
    if sel.source == SubjectSource::Scene {
        return Err("no subject, only scenery: no subject mask");
    }
    let c = coverage(&sel.seg);
    if c < 0.06 {
        return Err("subject too small to treat on its own");
    }
    if c > 0.85 {
        return Err("subject fills the frame: global edit only");
    }
    Ok(c)
}

/// The edit Smart Auto analyses: the current one with everything Smart Auto sets itself put
/// back to neutral (its sliders, its own masks; Effects and Detail when it sets them), so a
/// second tap reads the photograph, not the first tap's result, and comes out the same.
/// Everything it does not own (crop, white balance mode, the person's masks, Dehaze the
/// person set, the profile) stays.
fn analysis_base(d: &DevelopSettings, o: &Options) -> DevelopSettings {
    let n = DevelopSettings::default();
    let mut b = d.clone();
    b.light.exposure = n.light.exposure;
    b.light.contrast = n.light.contrast;
    b.light.highlights = n.light.highlights;
    b.light.shadows = n.light.shadows;
    b.light.whites = n.light.whites;
    b.light.blacks = n.light.blacks;
    b.color.vibrance = n.color.vibrance;
    b.color.saturation = n.color.saturation;
    b.curve.shadows = n.curve.shadows;
    b.curve.darks = n.curve.darks;
    b.curve.lights = n.curve.lights;
    b.curve.highlights = n.curve.highlights;
    if o.effects {
        b.effects.texture = n.effects.texture;
        b.effects.clarity = n.effects.clarity;
    }
    if o.detail {
        b.detail = n.detail.clone();
    }
    if o.repair {
        b.masks.retain(|m| !is_auto_repair(m));
    }
    if o.adaptive {
        b.masks.retain(|m| !is_smart_auto_mask(m));
    }
    b
}

/// Night, low-key and dim photographs: how far the global tone may go (v0.6.34). The tone
/// analysis looks for a well-exposed daylight photo in every frame, so the moon got +1.3 EV
/// (its black sky turned blotchy blue-grey) and a twilight pond +1.75 EV.
fn hold_the_light(s: &mut DevelopSettings, light: Light) {
    let (max_ev, max_shadows, max_curve, max_vib, max_sat) = match light {
        Light::Day => return,
        Light::Dim => (0.7, 25.0, 15.0, 15.0, 4.0),
        Light::Night => (0.3, 10.0, 8.0, 8.0, 2.0),
    };
    let ev = s.light.exposure;
    if ev > max_ev {
        // highlights pulled to balance a big lift are eased with it
        let k = max_ev / ev;
        if s.light.highlights < 0.0 {
            s.light.highlights = (s.light.highlights * k).round();
        }
        if s.light.whites < 0.0 {
            s.light.whites = (s.light.whites * k).round();
        }
        s.light.exposure = max_ev;
    }
    s.light.shadows = s.light.shadows.min(max_shadows);
    s.curve.shadows = s.curve.shadows.min(max_curve);
    s.curve.darks = s.curve.darks.min(max_curve);
    s.color.vibrance = s.color.vibrance.min(max_vib);
    s.color.saturation = s.color.saturation.min(max_sat);
}

pub fn plan(inp: &Inputs) -> Plan {
    let (src, info) = (inp.src, inp.info);
    let base = analysis_base(inp.current, &inp.options);
    let d = &base;
    // 0. The light the photo was taken in, read once on the unedited photo.
    let light = crate::light_level::classify(src, info, d);
    // 1. Global: white balance (a Custom/eyedropper one or a preset's is kept) and tone.
    let manual_wb = !matches!(d.wb.mode, WbMode::AsShot | WbMode::Auto);
    let wb = (!manual_wb).then(|| crate::auto::auto_wb_report_balanced(src, info));
    let planned_wb = wb.as_ref().map(|r| {
        let mut w = d.wb;
        w.mode = WbMode::Auto;
        w.temp = r.temp;
        w.tint = r.tint;
        w
    });
    let tone_audit = crate::auto::smart_auto_tone_report_balanced_with_wb(src, info, d, planned_wb);
    let a = tone_audit.final_tone.clone();
    let mut s = d.clone();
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
    let scene = crate::scene_auto::evaluate(src, info, &s);
    if s.effects.dehaze.abs() < 0.001 && scene.dehaze > 0.0 {
        s.effects.dehaze = scene.dehaze;
    }
    hold_the_light(&mut s, light.light);
    let portrait = inp.subject.as_ref().is_some_and(|x| x.source == SubjectSource::Person && coverage(&x.seg) > 0.25);
    let finish = if light.night() {
        FinishReport { notes: vec!["night or low-key: look kept"], ..Default::default() }
    } else {
        finish_look(src, info, &mut s, portrait)
    };
    // 2. Auto Effects and Auto Detail.
    let mut effects = inp.options.effects.then(|| crate::auto::auto_effects(src, info));
    if let Some(e) = effects.as_mut() {
        if light.night() {
            // clarity and texture dig blotches out of a dark sky; a little crispness only
            e.texture = e.texture.min(10.0);
            e.clarity = e.clarity.min(6.0);
        }
        s.effects.texture = e.texture;
        s.effects.clarity = e.clarity;
    }
    let detail = inp.options.detail.then(|| crate::auto::auto_detail(inp.detail_src.unwrap_or(src), info));
    if let Some(a) = &detail {
        s.detail.nr_luminance = a.nr_luminance;
        s.detail.nr_color = a.nr_color;
        s.detail.nr_detail = a.nr_detail;
        s.detail.nr_color_detail = a.nr_color_detail;
        s.detail.nr_color_smoothness = a.nr_color_smoothness;
        s.detail.sharpen_amount = a.sharpen_amount;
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
    if let (Some(rep), Some(sel)) = (adaptive.as_mut(), inp.subject.as_ref()) {
        match usable_subject(sel).and_then(|c| match inp.sky.as_ref() {
            Some(k) if share_inside(&sel.seg, k) > 0.5 => Err("the salient thing is part of the sky (a cloud): no subject mask"),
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
    // 5. Subject, background, sky: each tuned by the per-mask Auto, in that order, on the
    //    photo with everything before it applied.
    if let Some(rep) = adaptive.as_mut() {
        if let Some(id) = subject_id {
            let person = inp.subject.as_ref().is_some_and(|x| x.source == SubjectSource::Person);
            let (gt, gc) = (s.effects.texture, s.effects.clarity);
            tune(src, info, &mut s, id, rep, |a, r| subject_finish(a, r, person, gt, gc));
            // The background: only when the subject is a part of the picture, not most of it.
            if subject_cov <= 0.70
                && let Some(bg) = inp.subject.as_ref().and_then(|x| background(&x.seg, inp.sky.as_ref()))
            {
                let id = s.next_mask_id();
                s.masks.push(region_mask(id, BACKGROUND_NAME, bg));
                // A background set back a little, never greyed or emptied of its colour.
                tune(src, info, &mut s, id, rep, |mut a, _| {
                    a.exposure = a.exposure.max(-0.35);
                    a.saturation = a.saturation.max(0.0);
                    a
                });
            }
        }
        if let Some(sky) = inp.sky.as_ref() {
            let c = coverage(sky);
            if c >= 0.05 {
                let id = s.next_mask_id();
                s.masks.push(region_mask(id, SKY_NAME, sky.clone()));
                tune(src, info, &mut s, id, rep, sky_finish);
            } else {
                rep.kept.push("sky too small to treat on its own");
            }
        }
    }
    // 6. The whole edit's colour, checked once at the end, after every mask.
    let colour = colour_check(src, info, d, &mut s, light.light);
    Plan { settings: s, tone: a, tone_audit, scene, wb, repair, effects, detail, adaptive, finish, manual_wb, light, colour }
}

/// The final colour check (v0.6.34).
#[derive(Clone, Debug, Default, Serialize)]
pub struct ColourCheck {
    /// Strong colour (95th percentile of midtone chroma) as shot and after the edit.
    pub before: f64,
    pub after: f64,
    /// The most the edit may raise it, as a ratio.
    pub limit: f64,
    /// Share (0..1) of Smart Auto's added vibrance and saturation that was kept.
    pub kept: f64,
    pub note: Option<&'static str>,
}

/// 95th percentile of chroma (max − min channel, 0..1) over midtone pixels.
fn chroma95(img: &[[u8; 4]]) -> f64 {
    let mut c: Vec<f64> = img
        .iter()
        .filter_map(|p| {
            let l = 0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64;
            (l > 12.0 && l < 245.0).then(|| (p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2])) as f64 / 255.0)
        })
        .collect();
    if c.len() < 16 {
        return 0.0;
    }
    c.sort_by(|a, b| a.total_cmp(b));
    c[((c.len() - 1) as f64 * 0.95) as usize]
}

/// The steps each mind their own colour; together (vibrance, the sky's saturation, the
/// subject's, a brighter exposure) they could push strong colours a long way — beta.8's
/// "electric" skies. The strongest colours of the finished edit may rise at most 25 % over
/// the photo as shot (20 % dim, 10 % night); past that, the vibrance and saturation Smart
/// Auto added (globally and in its own masks) are scaled back together.
fn colour_check(src: &Rgb32f, info: &SourceInfo, d: &DevelopSettings, s: &mut DevelopSettings, light: Light) -> ColourCheck {
    const SIDE: usize = 256;
    let limit = match light {
        Light::Day => 1.25,
        Light::Dim => 1.20,
        Light::Night => 1.10,
    };
    let proxy = lightcraft_raster::resample::fit(src, SIDE, SIDE, lightcraft_raster::resample::Filter::Box);
    let req = crate::RenderRequest::fit(SIDE, SIDE);
    let mut shot = DevelopSettings::default();
    shot.orientation = d.orientation;
    let before = chroma95(&crate::render(&proxy, info, &shot, &req).image.data);
    let measure = |t: &DevelopSettings| chroma95(&crate::render(&proxy, info, t, &req).image.data);
    let after = measure(s);
    let mut rep = ColourCheck { before, after, limit, kept: 1.0, note: None };
    if before < 0.02 || after <= before * limit {
        return rep;
    }
    let (v0, s0) = (s.color.vibrance, s.color.saturation);
    let mine: Vec<(usize, f64)> = s
        .masks
        .iter()
        .enumerate()
        .filter(|(_, m)| is_smart_auto_mask(m) && m.adjust.saturation > 0.0)
        .map(|(i, m)| (i, m.adjust.saturation))
        .collect();
    let at = |k: f64| {
        let mut t = s.clone();
        if v0 > 0.0 {
            t.color.vibrance = (v0 * k).round();
        }
        if s0 > 0.0 {
            t.color.saturation = (s0 * k).round();
        }
        for &(i, sat) in &mine {
            t.masks[i].adjust.saturation = (sat * k).round();
        }
        t
    };
    let k = crate::mask_auto::largest_passing(|k| measure(&at(k)) <= before * limit);
    if k <= 0.0 && measure(&at(0.0)) > before * limit {
        // the colour comes from the exposure or the white balance, not from added colour
        let t = at(0.0);
        rep.after = measure(&t);
        *s = t;
        rep.kept = 0.0;
        rep.note = Some("added colour removed; the rest comes with the light");
        return rep;
    }
    let t = at(k);
    rep.after = measure(&t);
    rep.kept = k;
    rep.note = Some("strong colours eased back");
    *s = t;
    rep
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
) -> LocalAdjustments {
    if r.chroma < 0.12 {
        a.saturation = a.saturation.min(0.0); // a white bird, a grey koala: no colour to add
    }
    if person {
        a.exposure = a.exposure.min(0.0);
        a.shadows = a.shadows.min(0.0);
        // presence without grit: up to clarity 10 in all with the global Auto Effects
        a.clarity = a.clarity.max((10.0 - global_clarity).clamp(0.0, 6.0));
        a.saturation = a.saturation.min(4.0);
    } else {
        a.exposure = a.exposure.clamp(-0.4, 0.8);
        // texture / clarity topped up to ~18 in all with Auto Effects, never stacked past it
        a.texture = a.texture.max((18.0 - global_texture).clamp(0.0, 12.0));
        a.clarity = a.clarity.max((18.0 - global_clarity).clamp(0.0, 10.0));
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
fn finish_look(src: &Rgb32f, info: &SourceInfo, s: &mut DevelopSettings, portrait: bool) -> FinishReport {
    const SIDE: usize = 256;
    let proxy = lightcraft_raster::resample::fit(src, SIDE, SIDE, lightcraft_raster::resample::Filter::Box);
    let req = crate::RenderRequest::fit(SIDE, SIDE);
    let measure = |t: &DevelopSettings| look(&crate::render(&proxy, info, t, &req).image.data);
    let before = look(&crate::render(&proxy, info, s, &req).image.data);
    let mut rep = FinishReport { before, after: before, ..Default::default() };
    let low_key = before.p50 < 60.0 || before.p95 < 120.0;
    let mono = before.chroma < 0.03;
    if low_key {
        rep.notes.push("night or low-key: look kept");
        return rep;
    }
    let base_clip_w = before.white_clip;
    let base_clip_b = before.black_clip;
    // Whites: the brightest real tones near white (p99 to ~238), no more than 0.4 % newly clipped.
    if before.p99 < 226.0 {
        let w0 = s.light.whites;
        let room = (40.0 - w0).max(0.0);
        let at = |k: f64| {
            let mut t = s.clone();
            t.light.whites = (w0 + room * k).round();
            t
        };
        let k = crate::mask_auto::smallest_reaching(|k| measure(&at(k)).p99 >= 232.0);
        let k = k * crate::mask_auto::largest_passing(|x| measure(&at(k * x)).white_clip <= base_clip_w + 0.004);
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
    if !portrait && now.p02 > 24.0 && now.p05 < 70.0 {
        let b0 = s.light.blacks;
        let room = (b0 + 35.0).max(0.0);
        let at = |k: f64| {
            let mut t = s.clone();
            t.light.blacks = (b0 - room * k).round();
            t
        };
        let k = crate::mask_auto::smallest_reaching(|k| measure(&at(k)).p02 <= 16.0);
        let k = k * crate::mask_auto::largest_passing(|x| measure(&at(k * x)).black_clip <= base_clip_b + 0.006);
        let t = at(k);
        if t.light.blacks != b0 {
            rep.blacks = t.light.blacks - b0;
            s.light.blacks = t.light.blacks;
            rep.notes.push("blacks set to black");
        }
    }
    // Contrast: a midtone spread an edited photo has (p05..p95 at least 175 levels).
    let now = measure(s);
    if now.p95 - now.p05 < 165.0 {
        let c0 = s.light.contrast;
        let room = (15.0 - c0).max(0.0);
        let at = |k: f64| {
            let mut t = s.clone();
            t.light.contrast = (c0 + room * k).round();
            t
        };
        let k = crate::mask_auto::smallest_reaching(|k| {
            let m = measure(&at(k));
            m.p95 - m.p05 >= 165.0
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
    let goal = now.chroma * 1.10;
    if !mono && now.chroma < 0.24 {
        let v0 = s.color.vibrance;
        // portraits: less (vibrance warms brown hair toward orange)
        let room = (30.0 - v0).clamp(0.0, if portrait { 8.0 } else { 15.0 });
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
fn sky_finish(mut a: LocalAdjustments, r: &crate::mask_auto::RegionStats) -> LocalAdjustments {
    if r.median < 70.0 {
        return LocalAdjustments::default(); // night or a dark storm: its mood (no mask)
    }
    let warm = r.blueness < -6.0 && r.chroma > 0.10;
    if warm {
        return a; // sunset / golden hour
    }
    if r.blueness > 8.0 {
        // a pale or washed blue gets colour back; a deep blue sky only keeps its clouds
        a.highlights = a.highlights.min(-15.0);
        if r.chroma < 0.22 {
            // exactly the touch of colour a washed blue needs (the per-mask Auto asked +23)
            a.saturation = 10.0;
        } else {
            a.saturation = a.saturation.min(0.0);
        }
        a.dehaze = a.dehaze.min(0.0);
    } else {
        a.highlights = a.highlights.min(-25.0);
        a.dehaze = a.dehaze.max(10.0);
        a.clarity = a.clarity.max(8.0);
        // grey cloud has no colour to bring out: added saturation only tinted it teal
        a.saturation = a.saturation.min(0.0);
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
