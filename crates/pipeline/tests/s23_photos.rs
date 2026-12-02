//! Auto Repair on Dennis's own S23 Ultra photos (tests/photos): the scenes where the sample
//! photos were misleading. Each test pins one decision a real photo taught us.
use std::path::Path;

use lightcraft_develop::{DevelopSettings, WbMode, WhiteBalance};
use lightcraft_pipeline::SourceInfo;
use lightcraft_pipeline::defect_repair::{DefectKind, SceneMap, auto_repair_with_scene};
use lightcraft_pipeline::smart_auto::{Inputs, Options, Plan, Selection, SubjectSource, plan};
use lightcraft_raster::Rgb32f;

fn decode_srgb(x: u8) -> f32 {
    let v = x as f32 / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn load(path: &Path) -> Result<Rgb32f, Box<dyn std::error::Error>> {
    let rgb = image::open(path)?.thumbnail(1600, 1600).to_rgb8();
    let (w, h) = rgb.dimensions();
    Ok(Rgb32f::from_fn(w as usize, h as usize, |x, y| {
        let p = rgb.get_pixel(x as u32, y as u32).0;
        let (r, g, b) = (decode_srgb(p[0]), decode_srgb(p[1]), decode_srgb(p[2]));
        [
            0.627404 * r + 0.329283 * g + 0.043313 * b,
            0.069097 * r + 0.919540 * g + 0.011362 * b,
            0.016391 * r + 0.088013 * g + 0.895595 * b,
        ]
    }))
}

fn smart_auto(src: &Rgb32f, info: &SourceInfo) -> DevelopSettings {
    let base = DevelopSettings::default();
    let wb = lightcraft_pipeline::auto::auto_wb_report_balanced(src, info);
    let wb = WhiteBalance {
        mode: WbMode::Auto,
        temp: wb.temp,
        tint: wb.tint,
    };
    let a = lightcraft_pipeline::auto::smart_auto_tone_report_balanced_with_wb(
        src,
        info,
        &base,
        Some(wb),
    )
    .final_tone;
    let mut s = base;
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
    s.wb = wb;
    let scene = lightcraft_pipeline::scene_auto::evaluate(src, info, &s);
    if s.effects.dehaze.abs() < 0.001 && scene.dehaze > 0.0 {
        s.effects.dehaze = scene.dehaze;
    }
    s
}

/// The repairs on one photo, with the scene model's labels (tests/photos/*.scene, made by
/// tools/scene_labels.py exactly as the app makes them) and without (the fallback when the model
/// is unavailable). Every test holds for both.
fn kinds_both(name: &str) -> [Vec<DefectKind>; 2] {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/photos");
    let src = load(&dir.join(name)).expect("test photo");
    let bytes = std::fs::read(dir.join(name).with_extension("scene")).expect("scene labels");
    let scene = SceneMap::new(128, bytes).expect("128x128 labels");
    let info = SourceInfo::default();
    let s = smart_auto(&src, &info);
    let run = |m: Option<&SceneMap>| {
        auto_repair_with_scene(&src, &info, &s, m)
            .report
            .defects
            .iter()
            .map(|d| d.kind)
            .collect()
    };
    [run(Some(&scene)), run(None)]
}

#[test]
fn storm_clouds_and_dark_roofs_keep_their_drama() {
    for p in ["s23_storm_clouds_roof.jpg", "s23_storm_cumulus_roof.jpg"] {
        for k in kinds_both(p) {
            assert!(!k.contains(&DefectKind::DarkAreas), "{p}: {k:?}");
        }
    }
}

#[test]
fn a_night_sky_is_neither_lifted_nor_warmed() {
    for k in kinds_both("s23_night_driveway.jpg") {
        assert!(!k.contains(&DefectKind::CoolCast), "{k:?}");
    }
}

#[test]
fn a_bird_in_a_dark_tree_is_not_warmed_as_shade() {
    for k in kinds_both("s23_lorikeet_shade.jpg") {
        assert!(!k.contains(&DefectKind::CoolCast), "{k:?}");
    }
}

#[test]
fn a_shaded_foreground_under_a_bright_overcast_sky_is_lifted() {
    for k in kinds_both("s23_overcast_driveway_backlit.jpg") {
        assert!(k.contains(&DefectKind::DarkAreas), "{k:?}");
    }
}

#[test]
fn clean_photos_get_no_repairs() {
    for p in [
        "s23_cumulus_antenna.jpg",
        "s23_cumulus_blue.jpg",
        "s23_dusk_park_pond.jpg",
        "s23_pink_gerbera.jpg",
    ] {
        for k in kinds_both(p) {
            assert!(k.is_empty(), "{p}: {k:?}");
        }
    }
}

#[test]
fn night_with_a_lit_foreground_keeps_its_dark_trees() {
    // flash-lit grass under black sky: the trees are dark because it is night
    for p in ["s23_night_scooter_lit_grass.jpg", "s23_night_park.jpg"] {
        for k in kinds_both(p) {
            assert!(!k.contains(&DefectKind::DarkAreas), "{p}: {k:?}");
        }
    }
}

#[test]
fn grass_and_fur_are_texture_not_noise() {
    for p in ["s23_park_sunset_grass.jpg", "s23_koala_fur.jpg"] {
        for k in kinds_both(p) {
            assert!(!k.contains(&DefectKind::NoisyShadows), "{p}: {k:?}");
        }
    }
}

#[test]
fn low_key_photos_keep_their_black() {
    for p in [
        "s23_duck_black_water.jpg",
        "s23_campfire.jpg",
        "s23_moon.jpg",
    ] {
        for k in kinds_both(p) {
            assert!(!k.contains(&DefectKind::DarkAreas), "{p}: {k:?}");
            assert!(!k.contains(&DefectKind::NoisyShadows), "{p}: {k:?}");
        }
    }
}

#[test]
fn blue_skies_and_sea_are_not_shade_or_haze() {
    for p in ["s23_flying_foxes_blue_sky.jpg", "s23_ship_sea_haze.jpg"] {
        for k in kinds_both(p) {
            assert!(!k.contains(&DefectKind::CoolCast), "{p}: {k:?}");
            assert!(!k.contains(&DefectKind::DarkAreas), "{p}: {k:?}");
        }
    }
    // the shaded hedge under the storm may be opened; the grey-violet sky is never warmed
    for k in kinds_both("s23_storm_field_dead_tree.jpg") {
        assert!(!k.contains(&DefectKind::CoolCast), "{k:?}");
    }
}

/// A probability grid (u8, side = sqrt(len)) from tools/subject_maps.py as the app's selection.
fn seg_from(path: &Path) -> Option<lightcraft_develop::SegMask> {
    let b = std::fs::read(path).ok()?;
    let side = (b.len() as f64).sqrt().round() as usize;
    let l: Vec<f32> = b
        .iter()
        .map(|&v| {
            let p = (v as f32 / 255.0).clamp(1e-4, 1.0 - 1e-4);
            (p / (1.0 - p)).ln()
        })
        .collect();
    Some(lightcraft_develop::SegMask::from_logits(side, &l))
}

/// Smart Auto on one photo with all of the app's model outputs (scene labels, Select Subject,
/// Select Sky), as the one-tap command runs it.
fn smart_auto_plan(name: &str) -> Plan {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/photos");
    let p = dir.join(name);
    let src = load(&p).expect("test photo");
    let scene = SceneMap::new(128, std::fs::read(p.with_extension("scene")).expect("scene labels"));
    let source = match std::fs::read_to_string(p.with_extension("subjectsrc")).unwrap_or_default().trim() {
        "person" => SubjectSource::Person,
        "object" => SubjectSource::Object,
        _ => SubjectSource::Scene,
    };
    let subject = seg_from(&p.with_extension("subject")).map(|seg| Selection { seg, source });
    let info = SourceInfo::default();
    let d = DevelopSettings::default();
    plan(&Inputs {
        src: &src,
        detail_src: None,
        info: &info,
        current: &d,
        scene: scene.as_ref(),
        subject,
        sky: seg_from(&p.with_extension("sky")),
        options: Options { detail: false, ..Options::default() },
    })
}

fn has_region(p: &Plan, name: &str) -> bool {
    p.adaptive.as_ref().is_some_and(|a| a.regions.iter().any(|r| r.name.ends_with(name)))
}

#[test]
fn smart_auto_never_takes_a_cloud_for_the_subject() {
    let p = smart_auto_plan("s23_cumulus_blue.jpg");
    assert!(!has_region(&p, "Subject"), "{:?}", p.adaptive);
}

#[test]
fn smart_auto_keeps_the_look_of_night_fire_and_the_moon() {
    for name in ["s23_campfire.jpg", "s23_moon.jpg", "s23_duck_black_water.jpg", "s23_night_park.jpg"] {
        let p = smart_auto_plan(name);
        let f = &p.finish;
        assert!(f.whites == 0.0 && f.blacks == 0.0 && f.contrast == 0.0 && f.vibrance == 0.0, "{name}: {f:?}");
        assert!(!has_region(&p, "Sky"), "{name}: a night sky is not treated");
    }
}

#[test]
fn smart_auto_lifts_a_bird_in_shade_and_sets_the_background_back_gently() {
    let p = smart_auto_plan("s23_lorikeet_shade.jpg");
    let a = p.adaptive.as_ref().unwrap();
    let subject = a.regions.iter().find(|r| r.name.ends_with("Subject")).expect("bird treated");
    assert!(subject.adjust.exposure > 0.0, "{:?}", subject.adjust);
    if let Some(bg) = a.regions.iter().find(|r| r.name.ends_with("Background")) {
        assert!((-0.35..=0.0).contains(&bg.adjust.exposure) && bg.adjust.saturation >= 0.0, "{:?}", bg.adjust);
    }
}

#[test]
fn smart_auto_finishes_a_flat_daylight_photo_visibly() {
    for name in ["s23_ship_sea_haze.jpg", "s23_koala_fur.jpg", "s23_storm_field_dead_tree.jpg"] {
        let f = smart_auto_plan(name).finish;
        assert!(f.after.p99 - f.after.p02 > f.before.p99 - f.before.p02 || f.after.chroma > f.before.chroma + 0.015, "{name}: {f:?}");
        assert!(f.after.white_clip <= f.before.white_clip + 0.01, "{name}: {f:?}");
    }
}
