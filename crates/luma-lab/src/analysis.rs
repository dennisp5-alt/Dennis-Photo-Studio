//! Shared photographic analysis for the lab (round 1: measured and reported, not yet driving
//! decisions). White balance from several independent estimators with their agreement, exposure
//! key, noise and existing sharpening — the evidence round 2 builds on.
use lightcraft_color::cct::{temp_tint_to_xy, xy_to_temp_tint};
use lightcraft_color::{REC2020, Xy, bradford, luminance_2020};
use lightcraft_pipeline::SourceInfo;
use lightcraft_raster::Rgb32f;
use lightcraft_raster::resample::{Filter, fit};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct WbEstimate {
    pub method: &'static str,
    pub temp: f64,
    pub tint: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct WbAnalysis {
    pub estimates: Vec<WbEstimate>,
    /// Spread of the classical estimators (mireds; tint units): small = they agree.
    pub temp_spread_mired: f64,
    pub tint_spread: f64,
    /// 0..1, from agreement: high when independent estimators point the same way.
    pub agreement: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Analysis {
    pub width: usize,
    pub height: usize,
    pub wb: WbAnalysis,
    /// log2 of the median scene luminance relative to 0.18 (EV) and of the 99.5th percentile.
    pub median_ev: f64,
    pub p995_ev: f64,
    pub dark_fraction: f64,
    pub bright_fraction: f64,
    /// "low-key", "high-key" or "normal".
    pub key: &'static str,
    /// LumaWorks' noise estimate (luma σ in 8-bit levels) on the full source, and with foliage
    /// left out when the scene map is known.
    pub noise_luma: f64,
    pub noise_luma_no_foliage: Option<f64>,
    /// Mean fine-detail energy at strong edges relative to the edge contrast: high values mean the
    /// camera already sharpened hard (halos to protect, not to add to).
    pub sharpening_index: f64,
}

/// The white that makes linear Rec.2020 `avg` neutral, as Temp/Tint (the app's own model).
fn temp_tint_of(avg: [f32; 3], info: &SourceInfo) -> (f64, f64) {
    let avg = avg.map(|v| v as f64);
    let shot: Xy = temp_tint_to_xy(info.as_shot_temp, info.as_shot_tint);
    let seen = Xy::from_xyz(bradford(REC2020.white, shot).apply(REC2020.to_xyz().apply(avg)));
    let (t, tint) = xy_to_temp_tint(seen);
    (t.clamp(2000.0, 50000.0).round(), tint.clamp(-150.0, 150.0).round())
}

fn wb(src: &Rgb32f, info: &SourceInfo) -> WbAnalysis {
    let img = fit(src, 384, 384, Filter::Box);
    let usable = |c: &[f32; 3]| {
        let y = luminance_2020(*c);
        (0.005..=0.95).contains(&y) && c.iter().all(|v| *v < 0.98)
    };
    let mut est = Vec::new();
    // Gray World
    let (mut s, mut n) = ([0f64; 3], 0f64);
    for c in img.data.iter().filter(|c| usable(c)) {
        for i in 0..3 {
            s[i] += c[i] as f64;
        }
        n += 1.0;
    }
    if n > 0.0 {
        let (t, ti) = temp_tint_of([(s[0] / n) as f32, (s[1] / n) as f32, (s[2] / n) as f32], info);
        est.push(WbEstimate { method: "gray-world", temp: t, tint: ti });
    }
    // Shades of Gray (Minkowski p = 6)
    let p = 6.0;
    let mut m = [0f64; 3];
    for c in img.data.iter().filter(|c| usable(c)) {
        for i in 0..3 {
            m[i] += (c[i] as f64).powf(p);
        }
    }
    if n > 0.0 {
        let v = m.map(|x| (x / n).powf(1.0 / p) as f32);
        let (t, ti) = temp_tint_of(v, info);
        est.push(WbEstimate { method: "shades-of-gray-p6", temp: t, tint: ti });
    }
    // Gray Edge (first order, p = 1): mean gradient magnitude per channel
    let (w, h) = (img.width, img.height);
    let mut g = [0f64; 3];
    let mut ng = 0f64;
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let c = &img.data[y * w + x];
            if !usable(c) {
                continue;
            }
            for i in 0..3 {
                let gx = img.data[y * w + x + 1][i] - img.data[y * w + x - 1][i];
                let gy = img.data[(y + 1) * w + x][i] - img.data[(y - 1) * w + x][i];
                g[i] += ((gx * gx + gy * gy) as f64).sqrt();
            }
            ng += 1.0;
        }
    }
    if ng > 0.0 && g.iter().all(|v| *v > 1e-9) {
        let (t, ti) = temp_tint_of([(g[0] / ng) as f32, (g[1] / ng) as f32, (g[2] / ng) as f32], info);
        est.push(WbEstimate { method: "gray-edge", temp: t, tint: ti });
    }
    // White Patch (robust: 99th percentile per channel among unclipped pixels)
    let mut ch: [Vec<f32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for c in img.data.iter().filter(|c| usable(c)) {
        for i in 0..3 {
            ch[i].push(c[i]);
        }
    }
    if !ch[0].is_empty() {
        let q = |v: &mut Vec<f32>| {
            v.sort_by(|a, b| a.total_cmp(b));
            v[((v.len() - 1) as f64 * 0.99) as usize]
        };
        let v = [q(&mut ch[0]), q(&mut ch[1]), q(&mut ch[2])];
        if v.iter().all(|x| *x > 1e-6) {
            let (t, ti) = temp_tint_of(v, info);
            est.push(WbEstimate { method: "white-patch-p99", temp: t, tint: ti });
        }
    }
    let classical: Vec<&WbEstimate> = est.iter().collect();
    let mireds: Vec<f64> = classical.iter().map(|e| 1e6 / e.temp).collect();
    let tints: Vec<f64> = classical.iter().map(|e| e.tint).collect();
    let sd = |v: &[f64]| {
        if v.len() < 2 {
            return 0.0;
        }
        let m = v.iter().sum::<f64>() / v.len() as f64;
        (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
    };
    let (tm, tt) = (sd(&mireds), sd(&tints));
    // ~10 mired / ~8 tint of disagreement halves the confidence
    let agreement = 1.0 / (1.0 + (tm / 10.0).powi(2) + (tt / 8.0).powi(2));
    // the production estimator, for comparison
    let r = lightcraft_pipeline::auto::auto_wb_report_balanced(src, info);
    est.push(WbEstimate { method: "lumaworks-balanced", temp: r.temp, tint: r.tint });
    est.push(WbEstimate { method: "as-shot", temp: info.as_shot_temp, tint: info.as_shot_tint });
    WbAnalysis { estimates: est, temp_spread_mired: tm, tint_spread: tt, agreement }
}

fn sharpening_index(src: &Rgb32f) -> f64 {
    // display-like lightness at full resolution (centre 1024 px window keeps it fast)
    let (w, h) = (src.width, src.height);
    let (cw, ch) = (w.min(1024), h.min(1024));
    let (x0, y0) = ((w - cw) / 2, (h - ch) / 2);
    let l: Vec<f32> = (0..cw * ch)
        .map(|i| {
            let c = src.data[(y0 + i / cw) * w + x0 + i % cw];
            luminance_2020(c).max(0.0).powf(1.0 / 2.4)
        })
        .collect();
    let at = |x: usize, y: usize| l[y * cw + x];
    let (mut fine, mut edge, mut n) = (0f64, 0f64, 0usize);
    for y in 2..ch.saturating_sub(2) {
        for x in 2..cw.saturating_sub(2) {
            let g = (at(x + 2, y) - at(x - 2, y)).abs().max((at(x, y + 2) - at(x, y - 2)).abs());
            if g > 0.18 {
                let lap = (4.0 * at(x, y) - at(x + 1, y) - at(x - 1, y) - at(x, y + 1) - at(x, y - 1)).abs();
                fine += lap as f64;
                edge += g as f64;
                n += 1;
            }
        }
    }
    if n < 50 || edge <= 0.0 { 0.0 } else { fine / edge }
}

pub fn analyse(preview: &Rgb32f, full: &Rgb32f, info: &SourceInfo, scene: Option<&lightcraft_pipeline::defect_repair::SceneMap>) -> Analysis {
    let proxy = fit(preview, 256, 256, Filter::Box);
    let mut ys: Vec<f32> = proxy.data.iter().map(|c| luminance_2020(*c).max(1e-6)).collect();
    ys.sort_by(|a, b| a.total_cmp(b));
    let q = |p: f64| ys[((ys.len() - 1) as f64 * p) as usize] as f64;
    let median_ev = (q(0.5) / 0.18).log2();
    let p995_ev = (q(0.995) / 0.18).log2();
    let n = ys.len() as f64;
    let dark_fraction = ys.iter().filter(|y| **y < 0.18 / 8.0).count() as f64 / n;
    let bright_fraction = ys.iter().filter(|y| **y > 0.18 * 4.0).count() as f64 / n;
    let key = if median_ev < -1.7 && dark_fraction > 0.55 {
        "low-key"
    } else if median_ev > 0.7 && bright_fraction > 0.2 {
        "high-key"
    } else {
        "normal"
    };
    let noise = lightcraft_pipeline::defect_repair::estimate_noise(full);
    // load_bytes' sources are already EXIF-oriented and the lab applies no user rotation, so the
    // source's normalized coordinates are the scene map's
    let noise_no_foliage = scene.map(|map| {
        lightcraft_pipeline::defect_repair::estimate_noise_where(full, &|u, v| {
            map.at(u, v) != lightcraft_pipeline::defect_repair::Group::Vegetation
        })
        .luma
    });
    Analysis {
        width: full.width,
        height: full.height,
        wb: wb(preview, info),
        median_ev,
        p995_ev,
        dark_fraction,
        bright_fraction,
        key,
        noise_luma: noise.luma,
        noise_luma_no_foliage: noise_no_foliage,
        sharpening_index: sharpening_index(full),
    }
}
