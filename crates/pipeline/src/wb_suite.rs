//! Independent white-balance estimators and their consensus — a confidence check on the planned
//! white balance (Luma research round 3: protected Gray World as evidence, not as a correction).
//!
//! Each estimator answers in the app's own Temp/Tint (the white that would make its estimate
//! neutral). Pixels that cannot be trusted as neutral evidence are left out: clipped, very dark,
//! and (for Gray World) strongly saturated ones.
use lightcraft_color::cct::{temp_tint_to_xy, xy_to_temp_tint};
use lightcraft_color::{REC2020, Xy, bradford, luminance_2020};
use lightcraft_raster::Rgb32f;
use lightcraft_raster::resample::{Filter, fit};
use serde::Serialize;

use crate::SourceInfo;

#[derive(Clone, Debug, Serialize)]
pub struct Estimate {
    pub method: &'static str,
    pub temp: f64,
    pub tint: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Suite {
    pub estimates: Vec<Estimate>,
    /// Median of the estimators, as mireds and tint relative to as-shot.
    pub consensus_mired: f64,
    pub consensus_tint: f64,
    /// 0..1: high when the estimators point the same way.
    pub agreement: f64,
}

fn temp_tint_of(avg: [f64; 3], info: &SourceInfo) -> (f64, f64) {
    let shot: Xy = temp_tint_to_xy(info.as_shot_temp, info.as_shot_tint);
    let seen = Xy::from_xyz(bradford(REC2020.white, shot).apply(REC2020.to_xyz().apply(avg)));
    let (t, tint) = xy_to_temp_tint(seen);
    (t.clamp(2000.0, 50000.0), tint.clamp(-150.0, 150.0))
}

fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { 0.5 * (v[n / 2 - 1] + v[n / 2]) }
}

pub fn estimate(src: &Rgb32f, info: &SourceInfo) -> Suite {
    let img = fit(src, 384, 384, Filter::Box);
    let usable = |c: &[f32; 3]| {
        let y = luminance_2020(*c);
        (0.005..=0.95).contains(&y) && c.iter().all(|v| *v < 0.98)
    };
    let neutralish = |c: &[f32; 3]| {
        let mx = c[0].max(c[1]).max(c[2]);
        let mn = c[0].min(c[1]).min(c[2]);
        mx > 1e-4 && (mx - mn) / mx < 0.25
    };
    let mut est = Vec::new();
    let mut push = |method, v: [f64; 3]| {
        if v.iter().all(|x| *x > 1e-9) {
            let (t, ti) = temp_tint_of(v, info);
            est.push(Estimate { method, temp: t, tint: ti });
        }
    };
    // protected Gray World
    let (mut s, mut n) = ([0f64; 3], 0f64);
    for c in img.data.iter().filter(|c| usable(c) && neutralish(c)) {
        for i in 0..3 {
            s[i] += c[i] as f64;
        }
        n += 1.0;
    }
    if n > img.data.len() as f64 * 0.02 {
        push("protected-gray-world", s.map(|v| v / n));
    }
    // Shades of Gray (p = 6) and White Patch (99th percentile) over usable pixels
    let use_px: Vec<&[f32; 3]> = img.data.iter().filter(|c| usable(c)).collect();
    if !use_px.is_empty() {
        let p = 6.0;
        let mut m = [0f64; 3];
        for c in &use_px {
            for i in 0..3 {
                m[i] += (c[i] as f64).powf(p);
            }
        }
        let k = use_px.len() as f64;
        push("shades-of-gray-p6", m.map(|x| (x / k).powf(1.0 / p)));
        let mut wp = [0f64; 3];
        for i in 0..3 {
            let mut ch: Vec<f32> = use_px.iter().map(|c| c[i]).collect();
            ch.sort_by(|a, b| a.total_cmp(b));
            wp[i] = ch[((ch.len() - 1) as f64 * 0.99) as usize] as f64;
        }
        push("white-patch-p99", wp);
    }
    // Gray Edge (first order)
    let (w, h) = (img.width, img.height);
    let (mut g, mut ng) = ([0f64; 3], 0f64);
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
    if ng > 0.0 {
        push("gray-edge", g.map(|v| v / ng));
    }
    let shot_m = 1e6 / info.as_shot_temp;
    let dm: Vec<f64> = est.iter().map(|e| 1e6 / e.temp - shot_m).collect();
    let dt: Vec<f64> = est.iter().map(|e| e.tint - info.as_shot_tint).collect();
    let sd = |v: &[f64]| {
        if v.len() < 2 {
            return 0.0;
        }
        let m = v.iter().sum::<f64>() / v.len() as f64;
        (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
    };
    let agreement = 1.0 / (1.0 + (sd(&dm) / 10.0).powi(2) + (sd(&dt) / 8.0).powi(2));
    Suite { consensus_mired: median(dm), consensus_tint: median(dt), estimates: est, agreement }
}

/// Gate a planned white balance by the suite: an axis that moves against the consensus is not
/// moved; one that moves much further than the consensus is limited to it; and when the
/// estimators disagree (mixed light, dusk, night) the whole move is scaled down. Returns the gated
/// Temp/Tint and what was done.
pub fn gate(temp: f64, tint: f64, info: &SourceInfo, s: &Suite, full_agreement: f64, min_scale: f64) -> (f64, f64, Vec<String>) {
    let shot_m = 1e6 / info.as_shot_temp;
    let mut dm = 1e6 / temp - shot_m;
    let mut dt = tint - info.as_shot_tint;
    let mut notes = Vec::new();
    let axis = |d: &mut f64, c: f64, small: f64, name: &str, notes: &mut Vec<String>| {
        if d.abs() <= small {
            return;
        }
        if c.abs() > small && d.signum() != c.signum() {
            notes.push(format!("{name}: planned move against the estimators' consensus — not moved"));
            *d = 0.0;
        } else if c.abs() <= small {
            notes.push(format!("{name}: estimators see no cast — move halved"));
            *d *= 0.5;
        } else if d.abs() > c.abs() * 1.5 {
            notes.push(format!("{name}: limited to the consensus"));
            *d = c;
        }
    };
    axis(&mut dm, s.consensus_mired, 3.0, "temperature", &mut notes);
    axis(&mut dt, s.consensus_tint, 3.0, "tint", &mut notes);
    let k = (s.agreement / full_agreement).clamp(min_scale, 1.0);
    if k < 1.0 && (dm != 0.0 || dt != 0.0) {
        notes.push(format!("estimators disagree (agreement {:.2}): move × {:.2}", s.agreement, k));
        dm *= k;
        dt *= k;
    }
    let t = (1e6 / (shot_m + dm)).clamp(2000.0, 50000.0).round();
    (t, (info.as_shot_tint + dt).round(), notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> SourceInfo {
        SourceInfo { as_shot_temp: 6500.0, as_shot_tint: 0.0, ..SourceInfo::default() }
    }
    fn suite(m: f64, t: f64, agreement: f64) -> Suite {
        Suite { estimates: Vec::new(), consensus_mired: m, consensus_tint: t, agreement }
    }

    #[test]
    fn a_move_against_the_consensus_is_dropped() {
        // planned tint +11 (magenta) while the estimators all say green: not moved (h02)
        let (t, ti, notes) = gate(6500.0, 11.0, &info(), &suite(0.0, -12.0, 0.5), 0.3, 0.35);
        assert_eq!((t, ti), (6500.0, 0.0));
        assert!(notes.iter().any(|n| n.contains("against")));
    }

    #[test]
    fn agreeing_moves_are_kept_and_disagreement_scales_them() {
        let (t, ti, _) = gate(7385.0, 0.0, &info(), &suite(-30.0, 0.0, 0.62), 0.3, 0.35);
        assert_eq!((t, ti), (7385.0, 0.0));
        let (_, ti, _) = gate(6500.0, -19.0, &info(), &suite(0.0, -17.0, 0.05), 0.3, 0.35);
        assert!(ti > -8.0 && ti < 0.0, "{ti}");
    }
}
