//! Auto Repair A/B (LumaWorks v0.6.33): for each photograph, side by side —
//! the original, Smart Auto as the one-tap command applies it, Smart Auto plus
//! Auto Repair, and the defect map (red: blown highlights, blue: dark areas,
//! green: noisy shadows, yellow: blue shade, purple: haze) over a grey copy.
//!
//! usage: auto_repair_compare <input dir> <output dir> [--defects]
//! `--defects` also makes three damaged copies of every input — backlit
//! (foreground −2 EV under a +1 EV sky), blown (+1.6 EV) and dark and noisy
//! (−1.8 EV with sensor-like noise) — so each repair is exercised on real scenes.
use std::{env, error::Error, fs, path::Path};

use lightcraft_develop::{DevelopSettings, WbMode, WhiteBalance};
use lightcraft_pipeline::defect_repair::{DefectKind, SceneMap, auto_repair_with_scene};
use lightcraft_pipeline::{MaskView, Overlay, RenderRequest, SourceInfo};
use lightcraft_raster::{Rgb32f, Rgba8};
use serde_json::json;

const EDGE: usize = 480;

fn decode_srgb(x: u8) -> f32 {
    let v = x as f32 / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn load(path: &Path) -> Result<Rgb32f, Box<dyn Error>> {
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

/// A camera JPEG's clipping: every channel limited to 1.0 after a gain.
fn gain(src: &Rgb32f, f: impl Fn(usize, usize) -> f32) -> Rgb32f {
    Rgb32f::from_fn(src.width, src.height, |x, y| {
        let k = f(x, y);
        src.data[y * src.width + x].map(|v| (v * k).min(1.0))
    })
}

fn hash(x: usize, y: usize, c: usize) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B9)
        ^ (y as u32).wrapping_mul(0x85EB_CA6B)
        ^ (c as u32).wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h % 10_000) as f32 / 10_000.0 - 0.5
}

fn damaged(name: &str, src: &Rgb32f) -> Vec<(String, Rgb32f)> {
    let h = src.height as f32;
    let backlit = gain(src, |_, y| {
        let t = ((y as f32 / h - 0.35) / 0.15).clamp(0.0, 1.0);
        2f32.powf(1.0 * (1.0 - t) - 2.0 * t)
    });
    let blown = gain(src, |_, _| 2f32.powf(1.6));
    let dark = gain(src, |_, _| 2f32.powf(-1.8));
    // shot noise and read noise, then 8-bit-like floor
    let noisy = Rgb32f::from_fn(src.width, src.height, |x, y| {
        let p = dark.data[y * src.width + x];
        let mut o = [0f32; 3];
        for c in 0..3 {
            let sigma = (0.0004 + 0.02 * p[c]).sqrt() * 0.18;
            o[c] = (p[c] + sigma * 3.4 * hash(x, y, c)).max(0.0);
        }
        o
    });
    // open shade over the left 40 %: a stop darker and bluer
    let w = src.width as f32;
    let shade = Rgb32f::from_fn(src.width, src.height, |x, y| {
        let t = 1.0 - ((x as f32 / w - 0.35) / 0.1).clamp(0.0, 1.0);
        let p = src.data[y * src.width + x];
        let k = 2f32.powf(-1.0 * t);
        [
            p[0] * k * (1.0 - 0.18 * t),
            p[1] * k,
            (p[2] * k * (1.0 + 0.25 * t)).min(1.0),
        ]
    });
    // a veil over the top 45 % (distance), fading out toward the foreground
    let haze = Rgb32f::from_fn(src.width, src.height, |x, y| {
        let t = 1.0 - ((y as f32 / h - 0.35) / 0.15).clamp(0.0, 1.0);
        let p = src.data[y * src.width + x];
        let air = [0.50, 0.55, 0.64];
        let m = 0.5 * t;
        [
            p[0] * (1.0 - m) + air[0] * m,
            p[1] * (1.0 - m) + air[1] * m,
            p[2] * (1.0 - m) + air[2] * m,
        ]
    });
    vec![
        (format!("{name}_backlit"), backlit),
        (format!("{name}_blown"), blown),
        (format!("{name}_darknoisy"), noisy),
        (format!("{name}_shade"), shade),
        (format!("{name}_haze"), haze),
    ]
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

fn side_by_side(panels: &[Rgba8]) -> image::RgbImage {
    let gap = 6u32;
    let h = panels.iter().map(|p| p.height as u32).max().unwrap_or(1);
    let w: u32 =
        panels.iter().map(|p| p.width as u32).sum::<u32>() + gap * (panels.len() as u32 - 1);
    let mut out = image::RgbImage::from_pixel(w, h, image::Rgb([24, 24, 24]));
    let mut x0 = 0u32;
    for p in panels {
        for y in 0..p.height {
            for x in 0..p.width {
                let c = p.data[y * p.width + x];
                out.put_pixel(x0 + x as u32, y as u32, image::Rgb([c[0], c[1], c[2]]));
            }
        }
        x0 += p.width as u32 + gap;
    }
    out
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        return Err("usage: auto_repair_compare <input dir> <output dir> [--defects]".into());
    }
    let make_defects = args.iter().any(|a| a == "--defects");
    let out = Path::new(&args[2]);
    fs::create_dir_all(out)?;
    let mut names: Vec<_> = fs::read_dir(&args[1])?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    names.sort();
    let mut cases: Vec<(String, Rgb32f, Option<SceneMap>)> = Vec::new();
    for p in names {
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !["jpg", "jpeg", "png"].contains(&ext.as_str()) {
            continue;
        }
        let name = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("photo")
            .to_string();
        // the scene model's labels for this photo, if made (tools/scene_labels.py): <stem>.scene
        let scene = fs::read(p.with_extension("scene")).ok().and_then(|b| {
            let side = (b.len() as f64).sqrt() as usize;
            SceneMap::new(side, b)
        });
        match load(&p) {
            Ok(img) => {
                if make_defects {
                    // damage changes the light, not what is in the photo
                    cases.extend(
                        damaged(&name, &img)
                            .into_iter()
                            .map(|(n, i)| (n, i, scene.clone())),
                    );
                }
                cases.push((name, img, scene));
            }
            Err(e) => eprintln!("skip {}: {e}", p.display()),
        }
    }
    let info = SourceInfo::default();
    let req = RenderRequest::fit(EDGE, EDGE);
    let mut rows = Vec::new();
    let mut summary = String::new();
    for (name, src, scene) in &cases {
        let t0 = std::time::Instant::now();
        let auto = smart_auto(src, &info);
        let repair = auto_repair_with_scene(src, &info, &auto, scene.as_ref());
        let ms = t0.elapsed().as_millis();
        let mut fixed = auto.clone();
        fixed.masks.extend(repair.masks.iter().cloned());
        let r0 = lightcraft_pipeline::render(src, &info, &DevelopSettings::default(), &req).image;
        let r1 = lightcraft_pipeline::render(src, &info, &auto, &req).image;
        let r2 = lightcraft_pipeline::render(src, &info, &fixed, &req).image;
        // defect map over a grey copy of the result
        let mut map = r2.clone();
        for p in map.data.iter_mut() {
            let g = (0.3 * p[0] as f32 + 0.59 * p[1] as f32 + 0.11 * p[2] as f32) * 0.6;
            *p = [g as u8, g as u8, g as u8, 255];
        }
        for m in &repair.masks {
            let colour = match repair
                .report
                .defects
                .iter()
                .find(|d| d.name == m.name)
                .map(|d| d.kind)
            {
                Some(DefectKind::BlownHighlights) => [255.0, 60.0, 40.0],
                Some(DefectKind::DarkAreas) => [60.0, 140.0, 255.0],
                Some(DefectKind::CoolCast) => [240.0, 200.0, 40.0],
                Some(DefectKind::Haze) => [200.0, 90.0, 255.0],
                Some(DefectKind::BacklitPeople) => [255.0, 150.0, 30.0],
                _ => [60.0, 230.0, 90.0],
            };
            let mut areq = req;
            areq.overlay = Overlay::Mask {
                id: m.id as u16,
                view: MaskView::WhiteOnBlack,
                color: [255, 255, 255],
                opacity: 100,
            };
            let a = lightcraft_pipeline::render(src, &info, &fixed, &areq).image;
            for (p, q) in map.data.iter_mut().zip(&a.data) {
                let k = q[0] as f32 / 255.0 * 0.75;
                for c in 0..3 {
                    p[c] = (p[c] as f32 * (1.0 - k) + colour[c] * k) as u8;
                }
            }
        }
        side_by_side(&[r0, r1, r2, map]).save(out.join(format!("{name}.jpg")))?;
        let line = format!(
            "{name}: {} in {ms} ms; scene {}; noise {:.2}; kept {:?}; {}",
            if repair.masks.is_empty() { "no repairs".to_string() } else { format!("{} repair(s)", repair.masks.len()) },
            if repair.report.scene { "yes" } else { "no" },
            repair.report.noise.score,
            repair.report.kept,
            repair
                .report
                .defects
                .iter()
                .map(|d| format!(
                    "[{} cov {:.2}: exp {:+.2} hi {} sh {} wh {} nr {} t {} ti {} dh {} amt {} | median {:.0}->{:.0} clip {:.3}->{:.3}]",
                    d.kind.label(), d.coverage, d.adjust.exposure, d.adjust.highlights, d.adjust.shadows, d.adjust.whites, d.adjust.noise, d.adjust.temp, d.adjust.tint, d.adjust.dehaze, d.adjust.amount,
                    d.before.median, d.after.median, d.before.white_clip, d.after.white_clip
                ))
                .collect::<Vec<_>>()
                .join(" ")
        );
        println!("{line}");
        summary.push_str(&line);
        summary.push('\n');
        rows.push(json!({"name": name, "ms": ms, "report": repair.report}));
    }
    fs::write(out.join("results.json"), serde_json::to_vec_pretty(&rows)?)?;
    fs::write(out.join("summary.txt"), summary)?;
    Ok(())
}
