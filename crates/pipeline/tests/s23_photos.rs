//! Auto Repair on Dennis's own S23 Ultra photos (tests/photos): the scenes where the sample
//! photos were misleading. Each test pins one decision a real photo taught us.
use std::path::Path;

use lightcraft_develop::{DevelopSettings, WbMode, WhiteBalance};
use lightcraft_pipeline::SourceInfo;
use lightcraft_pipeline::defect_repair::{DefectKind, auto_repair};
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

fn kinds(name: &str) -> Vec<DefectKind> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/photos")
        .join(name);
    let src = load(&path).expect("test photo");
    let info = SourceInfo::default();
    let s = smart_auto(&src, &info);
    auto_repair(&src, &info, &s)
        .report
        .defects
        .iter()
        .map(|d| d.kind)
        .collect()
}

#[test]
fn storm_clouds_and_dark_roofs_keep_their_drama() {
    for p in ["s23_storm_clouds_roof.jpg", "s23_storm_cumulus_roof.jpg"] {
        let k = kinds(p);
        assert!(!k.contains(&DefectKind::DarkAreas), "{p}: {k:?}");
    }
}

#[test]
fn a_night_sky_is_neither_lifted_nor_warmed() {
    let k = kinds("s23_night_driveway.jpg");
    assert!(!k.contains(&DefectKind::CoolCast), "{k:?}");
}

#[test]
fn a_bird_in_a_dark_tree_is_not_warmed_as_shade() {
    let k = kinds("s23_lorikeet_shade.jpg");
    assert!(!k.contains(&DefectKind::CoolCast), "{k:?}");
}

#[test]
fn a_shaded_foreground_under_a_bright_overcast_sky_is_lifted() {
    let k = kinds("s23_overcast_driveway_backlit.jpg");
    assert!(k.contains(&DefectKind::DarkAreas), "{k:?}");
}

#[test]
fn clean_photos_get_no_repairs() {
    for p in [
        "s23_cumulus_antenna.jpg",
        "s23_cumulus_blue.jpg",
        "s23_dusk_park_pond.jpg",
        "s23_pink_gerbera.jpg",
    ] {
        let k = kinds(p);
        assert!(k.is_empty(), "{p}: {k:?}");
    }
}
