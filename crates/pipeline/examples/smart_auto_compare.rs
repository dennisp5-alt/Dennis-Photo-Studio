//! Smart Auto A/B (LumaWorks v0.6.33-beta.8): for each photograph, side by side — the
//! original, Smart Auto as beta.7 applied it (global + Auto Repair), Smart Auto with the
//! adaptive Subject / Background / Sky masks, and the region map (red subject, dark grey
//! background, blue sky, white: Auto Repair masks).
//!
//! usage: smart_auto_compare <input dir> <output dir>
//! Beside each photo: `<stem>.scene` (tools/scene_labels.py), `<stem>.subject`, `<stem>.sky`
//! and `<stem>.subjectsrc` (tools/subject_maps.py) — the app's model outputs.
use std::{env, error::Error, fs, path::Path};

use lightcraft_develop::{DevelopSettings, SegMask};
use lightcraft_pipeline::defect_repair::{SceneMap, is_auto_repair};
use lightcraft_pipeline::smart_auto::{Inputs, Options, Selection, SubjectSource, plan};
use lightcraft_pipeline::{MaskView, Overlay, RenderRequest, SourceInfo};
use lightcraft_raster::{Rgb32f, Rgba8};

const EDGE: usize = 520;

fn decode_srgb(x: u8) -> f32 {
    let v = x as f32 / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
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

/// A probability grid (u8, side = sqrt(len)) as the app's stored selection.
fn seg_from(path: &Path) -> Option<SegMask> {
    let b = fs::read(path).ok()?;
    let side = (b.len() as f64).sqrt().round() as usize;
    if side * side != b.len() || side < 8 {
        return None;
    }
    let l: Vec<f32> = b
        .iter()
        .map(|&v| {
            let p = (v as f32 / 255.0).clamp(1e-4, 1.0 - 1e-4);
            (p / (1.0 - p)).ln()
        })
        .collect();
    Some(SegMask::from_logits(side, &l))
}

fn side_by_side(panels: &[Rgba8]) -> image::RgbImage {
    let gap = 6u32;
    let h = panels.iter().map(|p| p.height as u32).max().unwrap_or(1);
    let w: u32 = panels.iter().map(|p| p.width as u32).sum::<u32>() + gap * (panels.len() as u32 - 1);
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
        return Err("usage: smart_auto_compare <input dir> <output dir> [name...]".into());
    }
    let only: Vec<&String> = args[3..].iter().collect();
    let out = Path::new(&args[2]);
    fs::create_dir_all(out)?;
    let mut names: Vec<_> = fs::read_dir(&args[1])?.filter_map(|e| e.ok().map(|e| e.path())).collect();
    names.sort();
    let info = SourceInfo::default();
    let req = RenderRequest::fit(EDGE, EDGE);
    for p in names {
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if !["jpg", "jpeg", "png"].contains(&ext.as_str()) {
            continue;
        }
        let name = p.file_stem().and_then(|s| s.to_str()).unwrap_or("photo").to_string();
        if !only.is_empty() && !only.iter().any(|o| **o == name) {
            continue;
        }
        let src = load(&p)?;
        let scene = fs::read(p.with_extension("scene")).ok().and_then(|b| {
            let side = (b.len() as f64).sqrt() as usize;
            SceneMap::new(side, b)
        });
        let source = match fs::read_to_string(p.with_extension("subjectsrc")).unwrap_or_default().trim() {
            "person" => SubjectSource::Person,
            "object" => SubjectSource::Object,
            _ => SubjectSource::Scene,
        };
        let subject = seg_from(&p.with_extension("subject")).map(|seg| Selection { seg, source });
        let sky = seg_from(&p.with_extension("sky"));
        let base = DevelopSettings::default();
        let t0 = std::time::Instant::now();
        let old = plan(&Inputs {
            src: &src,
            detail_src: None,
            info: &info,
            current: &base,
            scene: scene.as_ref(),
            subject: None,
            sky: None,
            options: Options { adaptive: false, ..Options::default() },
        });
        let t1 = std::time::Instant::now();
        let new = plan(&Inputs {
            src: &src,
            detail_src: None,
            info: &info,
            current: &base,
            scene: scene.as_ref(),
            subject: subject.clone(),
            sky: sky.clone(),
            options: Options::default(),
        });
        let ms = t1.elapsed().as_millis();
        let _ = t0;
        let r0 = lightcraft_pipeline::render(&src, &info, &base, &req).image;
        let r1 = lightcraft_pipeline::render(&src, &info, &old.settings, &req).image;
        let r2 = lightcraft_pipeline::render(&src, &info, &new.settings, &req).image;
        let mut map = r2.clone();
        for p in map.data.iter_mut() {
            let g = (0.3 * p[0] as f32 + 0.59 * p[1] as f32 + 0.11 * p[2] as f32) * 0.6;
            *p = [g as u8, g as u8, g as u8, 255];
        }
        for m in &new.settings.masks {
            let colour = if is_auto_repair(m) {
                [255.0, 255.0, 255.0]
            } else if m.name.ends_with("Subject") {
                [255.0, 50.0, 40.0]
            } else if m.name.ends_with("Sky") {
                [60.0, 140.0, 255.0]
            } else {
                [20.0, 20.0, 20.0]
            };
            let mut areq = req;
            areq.overlay = Overlay::Mask { id: m.id as u16, view: MaskView::WhiteOnBlack, color: [255, 255, 255], opacity: 100 };
            let a = lightcraft_pipeline::render(&src, &info, &new.settings, &areq).image;
            let k0 = if is_auto_repair(m) { 0.35 } else { 0.6 };
            for (p, q) in map.data.iter_mut().zip(&a.data) {
                let k = q[0] as f32 / 255.0 * k0;
                for c in 0..3 {
                    p[c] = (p[c] as f32 * (1.0 - k) + colour[c] * k) as u8;
                }
            }
        }
        side_by_side(&[r0, r1, r2, map]).save(out.join(format!("{name}.jpg")))?;
        if env::var("SA_FULL").is_ok() {
            // full size, to judge sharpening, texture and halos as the phone shows them
            let full = RenderRequest::fit(1600, 1600);
            for (tag, st) in [("orig", &base), ("new", &new.settings)] {
                let r = lightcraft_pipeline::render(&src, &info, st, &full).image;
                side_by_side(&[r]).save(out.join(format!("{name}_full_{tag}.jpg")))?;
            }
        }
        let g = &new.settings;
        let mut line = format!(
            "{name} ({ms} ms): global exp {:+.2} con {:.0} hi {:.0} sh {:.0} wh {:.0} bl {:.0} vib {:.0} sat {:.0} tex {:.0} cla {:.0} dh {:.0}",
            g.light.exposure, g.light.contrast, g.light.highlights, g.light.shadows, g.light.whites, g.light.blacks,
            g.color.vibrance, g.color.saturation, g.effects.texture, g.effects.clarity, g.effects.dehaze
        );
        let f = &new.finish;
        line += &format!(" | finish wh {:+.0} bl {:+.0} con {:+.0} vib {:+.0} (p02 {:.0}->{:.0} p99 {:.0}->{:.0} chroma {:.2}->{:.2})", f.whites, f.blacks, f.contrast, f.vibrance, f.before.p02, f.after.p02, f.before.p99, f.after.p99, f.before.chroma, f.after.chroma);
        if let Some(r) = &new.repair {
            for d in &r.defects {
                line += &format!(" | {}", d.kind.label());
            }
        }
        if let Some(a) = &new.adaptive {
            for r in &a.regions {
                let x = &r.adjust;
                line += &format!(
                    " | {} {:.0}%: exp {:+.2} hi {:.0} sh {:.0} wh {:.0} bl {:.0} sat {:.0} tex {:.0} cla {:.0} dh {:.0}",
                    r.name.trim_start_matches("Smart Auto · "), r.coverage * 100.0, x.exposure, x.highlights, x.shadows, x.whites, x.blacks, x.saturation, x.texture, x.clarity, x.dehaze
                );
            }
            if !a.kept.is_empty() {
                line += &format!(" | kept {:?}", a.kept);
            }
        }
        println!("{line}");
    }
    Ok(())
}
