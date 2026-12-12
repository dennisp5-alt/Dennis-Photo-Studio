//! Luma Photography's Smart Auto (the g2-balanced profile the app ships) on Dennis's own S23 Ultra
//! photos (tests/photos). `s23_photos.rs` pins LumaWorks' baseline profile; this file pins the
//! Generation 2 decisions: the same edit on every tap, Auto strength inside the final inspection's
//! limits, and night or low-key photos kept dark (round 6).
use std::path::{Path, PathBuf};

use lightcraft_develop::{DevelopSettings, SegMask};
use lightcraft_pipeline::SourceInfo;
use lightcraft_pipeline::auto_profile::AutoProfile;
use lightcraft_pipeline::defect_repair::SceneMap;
use lightcraft_pipeline::smart_auto::{Inputs, Options, Plan, Selection, SubjectSource, plan};
use lightcraft_raster::Rgb32f;

fn decode_srgb(x: u8) -> f32 {
    let v = x as f32 / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// Decoded as the other photo tests do (sRGB → linear Rec.2020, 1600 px).
fn load(path: &Path) -> Rgb32f {
    let rgb = image::open(path).expect("test photo").thumbnail(1600, 1600).to_rgb8();
    let (w, h) = rgb.dimensions();
    Rgb32f::from_fn(w as usize, h as usize, |x, y| {
        let p = rgb.get_pixel(x as u32, y as u32).0;
        let (r, g, b) = (decode_srgb(p[0]), decode_srgb(p[1]), decode_srgb(p[2]));
        [
            0.627404 * r + 0.329283 * g + 0.043313 * b,
            0.069097 * r + 0.919540 * g + 0.011362 * b,
            0.016391 * r + 0.088013 * g + 0.895595 * b,
        ]
    })
}

fn seg_from(path: &Path) -> Option<SegMask> {
    let b = std::fs::read(path).ok()?;
    let side = (b.len() as f64).sqrt().round() as usize;
    let l: Vec<f32> = b
        .iter()
        .map(|&v| {
            let p = (v as f32 / 255.0).clamp(1e-4, 1.0 - 1e-4);
            (p / (1.0 - p)).ln()
        })
        .collect();
    Some(SegMask::from_logits(side, &l))
}

fn photos() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/photos");
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("tests/photos")
        .filter_map(|e| {
            let p = e.ok()?.path();
            (p.extension()? == "jpg").then_some(p)
        })
        .collect();
    v.sort();
    v
}

/// One photo with all of the app's model outputs, ready for Smart Auto at any strength from any
/// starting edit.
struct Photo {
    name: String,
    src: Rgb32f,
    scene: Option<SceneMap>,
    subject: Option<Selection>,
    sky: Option<SegMask>,
}

impl Photo {
    fn open(p: &Path) -> Photo {
        let source = match std::fs::read_to_string(p.with_extension("subjectsrc")).unwrap_or_default().trim() {
            "person" => SubjectSource::Person,
            "object" => SubjectSource::Object,
            _ => SubjectSource::Scene,
        };
        Photo {
            name: p.file_name().unwrap().to_string_lossy().into_owned(),
            src: load(p),
            scene: SceneMap::new(128, std::fs::read(p.with_extension("scene")).expect("scene labels")),
            subject: seg_from(&p.with_extension("subject")).map(|seg| Selection { seg, source }),
            sky: seg_from(&p.with_extension("sky")),
        }
    }

    fn named(name: &str) -> Photo {
        Photo::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/photos").join(name))
    }

    fn auto(&self, current: &DevelopSettings, strength: f64) -> Plan {
        plan(&Inputs {
            src: &self.src,
            detail_src: None,
            info: &SourceInfo::default(),
            current,
            scene: self.scene.as_ref(),
            subject: self.subject.clone(),
            sky: self.sky.clone(),
            options: Options { detail: false, profile: AutoProfile::g2_balanced(), strength, ..Options::default() },
        })
    }

    /// One tap from `current`, as the app applies it.
    fn tap(&self, current: &DevelopSettings, strength: f64) -> DevelopSettings {
        let mut d = current.clone();
        self.auto(current, strength).apply(&mut d);
        d
    }
}

/// What the final inspection measures, on the same 320 px render.
struct Look {
    c_p95: f64,
    c_mean: f64,
    white_clip: f64,
}

fn look(ph: &Photo, s: &DevelopSettings) -> Look {
    let info = SourceInfo::default();
    let proxy = lightcraft_raster::resample::fit(&ph.src, 320, 320, lightcraft_raster::resample::Filter::Box);
    let img = lightcraft_pipeline::render(&proxy, &info, s, &lightcraft_pipeline::RenderRequest::fit(320, 320)).image.data;
    let lin = |v: u8| {
        let x = v as f64 / 255.0;
        if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
    };
    let mut cs = Vec::with_capacity(img.len());
    let mut wc = 0.0;
    for p in &img {
        let (r, g, b) = (lin(p[0]), lin(p[1]), lin(p[2]));
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        let a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s;
        let bb = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s;
        cs.push((a * a + bb * bb).sqrt());
        if p[0].max(p[1]).max(p[2]) >= 254 {
            wc += 1.0;
        }
    }
    let n = cs.len() as f64;
    let c_mean = cs.iter().sum::<f64>() / n;
    cs.sort_by(|a, b| a.total_cmp(b));
    Look { c_p95: cs[((cs.len() - 1) as f64 * 0.95) as usize], c_mean, white_clip: wc / n }
}

#[test]
fn luma_tapping_auto_again_gives_the_same_edit() {
    // the hazy driveway and the ship were the photos whose second tap changed (alpha.3)
    for p in photos() {
        let ph = Photo::open(&p);
        let none = DevelopSettings::default();
        let once = ph.tap(&none, 1.0);
        let twice = ph.tap(&once, 1.0);
        assert_eq!(once.light, twice.light, "{}", ph.name);
        assert_eq!(once.color, twice.color, "{}", ph.name);
        assert_eq!(once.effects, twice.effects, "{}", ph.name);
        assert_eq!((once.wb.temp, once.wb.tint), (twice.wb.temp, twice.wb.tint), "{}", ph.name);
        let adj = |d: &DevelopSettings| d.masks.iter().map(|m| (m.name.clone(), m.adjust)).collect::<Vec<_>>();
        assert_eq!(adj(&once), adj(&twice), "{}", ph.name);
    }
}

#[test]
fn luma_auto_strength_scales_smart_autos_own_dehaze() {
    let ph = Photo::named("s23_ship_sea_haze.jpg");
    let none = DevelopSettings::default();
    let normal = ph.tap(&none, 1.0);
    assert!(normal.effects.dehaze > 0.0, "the haze is treated: {:?}", normal.effects);
    // Gentle after Normal (the app's strength button re-runs Auto on the edit as it is)
    let gentle = ph.tap(&normal, 0.6);
    assert!(gentle.effects.dehaze < normal.effects.dehaze, "{:?} vs {:?}", gentle.effects, normal.effects);
    // and back to Normal gives Normal's edit again
    let back = ph.tap(&gentle, 1.0);
    assert_eq!(back.effects, normal.effects);
    assert_eq!(back.light, normal.light);
    // a Dehaze the person set is theirs and stays
    let mut mine = DevelopSettings::default();
    mine.effects.dehaze = 33.0;
    assert_eq!(ph.tap(&mine, 1.0).effects.dehaze, 33.0);
    assert_eq!(ph.tap(&mine, 0.6).effects.dehaze, 33.0);
}

#[test]
fn luma_strong_stays_inside_the_final_inspections_limits() {
    let g = AutoProfile::g2_balanced().guard;
    for p in photos() {
        let ph = Photo::open(&p);
        let none = DevelopSettings::default();
        let orig = look(&ph, &none);
        let normal = look(&ph, &ph.tap(&none, 1.0));
        let strong = look(&ph, &ph.tap(&none, 1.3));
        // new white clipping within the allowance (or no worse than Normal's)
        let wl = (orig.white_clip + g.white_clip).max(normal.white_clip) + 0.0005;
        assert!(strong.white_clip <= wl, "{}: white clip {:.4} > {:.4}", ph.name, strong.white_clip, wl);
        // the colour limit (where Normal meets it; where the brightening itself adds colour, no
        // more than Normal's)
        let p95 = (orig.c_p95 * g.chroma_p95_gain).max(normal.c_p95).max(0.10) * 1.01;
        let mean = (orig.c_mean * g.chroma_mean_gain).max(normal.c_mean) * 1.01;
        assert!(strong.c_p95 <= p95, "{}: vivid-end chroma {:.4} > {:.4}", ph.name, strong.c_p95, p95);
        assert!(strong.c_mean <= mean, "{}: mean chroma {:.4} > {:.4}", ph.name, strong.c_mean, mean);
    }
}

#[test]
fn luma_night_and_low_key_photos_keep_their_darkness() {
    let n = AutoProfile::g2_balanced().night;
    for name in [
        "s23_moon.jpg",
        "s23_campfire.jpg",
        "s23_duck_black_water.jpg",
        "s23_night_driveway.jpg",
        "s23_night_park.jpg",
    ] {
        let ph = Photo::named(name);
        for k in [1.0, 1.3] {
            let p = ph.auto(&DevelopSettings::default(), k);
            assert!(p.night.is_some(), "{name}: not seen as night or low-key");
            let s = &p.settings;
            assert!(s.light.exposure <= n.max_exposure + 1e-9, "{name} at {k}: exposure {:+.2}", s.light.exposure);
            for m in &s.masks {
                if m.name.starts_with("Auto Repair · Dark") {
                    assert!(m.adjust.exposure <= n.dark_repair_max + 1e-9, "{name}: {} {:+.2}", m.name, m.adjust.exposure);
                }
            }
        }
    }
    // daylight, dusk, backlit and shade are not night
    for name in [
        "s23_lorikeet_shade.jpg",
        "s23_overcast_driveway_backlit.jpg",
        "s23_dusk_park_pond.jpg",
        "s23_park_sunset_grass.jpg",
        "s23_koala_fur.jpg",
        "s23_storm_clouds_roof.jpg",
    ] {
        let p = Photo::named(name).auto(&DevelopSettings::default(), 1.0);
        assert!(p.night.is_none(), "{name}: {:?}", p.night);
    }
}

#[test]
fn luma_keeps_the_round_one_to_five_decisions() {
    // the cloud is not a subject; night fire and the moon get no finish; flat daylight is finished
    let p = Photo::named("s23_cumulus_blue.jpg").auto(&DevelopSettings::default(), 1.0);
    assert!(!p.adaptive.as_ref().is_some_and(|a| a.regions.iter().any(|r| r.name.ends_with("Subject"))), "{:?}", p.adaptive);
    for name in ["s23_campfire.jpg", "s23_moon.jpg", "s23_night_park.jpg"] {
        let f = Photo::named(name).auto(&DevelopSettings::default(), 1.0).finish;
        assert!(f.whites == 0.0 && f.blacks == 0.0 && f.contrast == 0.0 && f.vibrance == 0.0, "{name}: {f:?}");
    }
    for name in ["s23_ship_sea_haze.jpg", "s23_koala_fur.jpg", "s23_storm_field_dead_tree.jpg"] {
        let f = Photo::named(name).auto(&DevelopSettings::default(), 1.0).finish;
        assert!(f.after.p99 - f.after.p02 > f.before.p99 - f.before.p02 || f.after.chroma > f.before.chroma + 0.015, "{name}: {f:?}");
    }
}
