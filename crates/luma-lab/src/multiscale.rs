//! Candidate F's experimental multiscale processing (lab-only, round 1).
//!
//! A Laplacian pyramid on OKLab lightness of the finished render. Each band's coefficients are
//! remapped edge-aware, in the spirit of local Laplacian filtering: small and medium amplitudes
//! (texture, tonal modelling) are lifted, large amplitudes (strong edges, where halos come from)
//! are not. The finest band is never boosted (no crunch, no noise lift). Bands are chosen by
//! spatial scale relative to the photograph's long edge, so a preview and a full-size render get
//! the same look. Chroma is kept; hue never changes.
use lightcraft_raster::Rgba8;
use serde::Serialize;

use crate::metrics::{from_oklab, oklab};

#[derive(Clone, Debug, Serialize)]
pub struct MultiscaleParams {
    pub id: &'static str,
    /// Overall strength (0 = off).
    pub strength: f32,
    /// Amplitude (OKLab L) above which a detail is a strong edge and is left as it is.
    pub sigma_r: f32,
    /// Band gains by scale, as fractions of the long edge: (scale, gain at strength 1).
    pub bands: [(f32, f32); 4],
}

impl Default for MultiscaleParams {
    fn default() -> Self {
        MultiscaleParams {
            id: "ms-v1",
            strength: 1.0,
            sigma_r: 0.045,
            // ~0.4 %, 0.8 %, 1.6 %, 3.2 % of the long edge: medium-scale tonal depth, not texture
            bands: [(0.004, 0.10), (0.008, 0.16), (0.016, 0.14), (0.032, 0.08)],
        }
    }
}

struct Lvl {
    w: usize,
    h: usize,
    v: Vec<f32>,
}

fn down(l: &Lvl) -> Lvl {
    let (w, h) = (l.w.div_ceil(2).max(1), l.h.div_ceil(2).max(1));
    let k = [1.0f32, 4.0, 6.0, 4.0, 1.0];
    let at = |x: i64, y: i64| l.v[(y.clamp(0, l.h as i64 - 1) as usize) * l.w + x.clamp(0, l.w as i64 - 1) as usize];
    let mut v = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let (cx, cy) = (2 * x as i64, 2 * y as i64);
            let mut a = 0.0;
            for (j, kj) in k.iter().enumerate() {
                for (i, ki) in k.iter().enumerate() {
                    a += kj * ki * at(cx + i as i64 - 2, cy + j as i64 - 2);
                }
            }
            v[y * w + x] = a / 256.0;
        }
    }
    Lvl { w, h, v }
}

fn up(l: &Lvl, w: usize, h: usize) -> Vec<f32> {
    let mut v = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let fx = ((x as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (l.w - 1) as f32);
            let fy = ((y as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (l.h - 1) as f32);
            let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
            let (x1, y1) = ((x0 + 1).min(l.w - 1), (y0 + 1).min(l.h - 1));
            let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
            let a = l.v[y0 * l.w + x0] * (1.0 - tx) + l.v[y0 * l.w + x1] * tx;
            let b = l.v[y1 * l.w + x0] * (1.0 - tx) + l.v[y1 * l.w + x1] * tx;
            v[y * w + x] = a * (1.0 - ty) + b * ty;
        }
    }
    v
}

/// Apply to a finished render; `long_edge` is the photograph's long edge in this render's pixels
/// (pass the render's own long edge for a whole frame; for a crop, the full frame's).
pub fn apply(img: &Rgba8, long_edge: usize, p: &MultiscaleParams) -> Rgba8 {
    if p.strength <= 0.0 || img.data.is_empty() {
        return img.clone();
    }
    let lab: Vec<[f32; 3]> = img.data.iter().map(|c| oklab(*c)).collect();
    let mut levels = vec![Lvl { w: img.width, h: img.height, v: lab.iter().map(|c| c[0]).collect() }];
    // pyramid level k has detail at ~2^k px; go deep enough for the coarsest band
    let coarsest = p.bands.iter().map(|b| b.0).fold(0.0f32, f32::max) * long_edge as f32;
    let depth = ((coarsest.max(2.0)).log2().ceil() as usize + 2).min(12);
    while levels.len() <= depth && levels.last().is_some_and(|l| l.w > 4 && l.h > 4) {
        let next = down(levels.last().unwrap());
        levels.push(next);
    }
    // gain of pyramid level k (detail at ~2^k px) from the bands (log-scale interpolation)
    let gain = |k: usize| -> f32 {
        if k == 0 {
            return 0.0; // finest band never boosted
        }
        let scale_px = (1u64 << k) as f32;
        let frac = scale_px / long_edge as f32;
        let mut g = 0.0;
        for (s, b) in p.bands {
            let d = (frac / s).log2();
            g += b * (-d * d / 0.9).exp();
        }
        g * p.strength
    };
    let mut out = levels.last().unwrap().v.clone();
    let (mut ow, mut oh) = (levels.last().unwrap().w, levels.last().unwrap().h);
    for k in (0..levels.len() - 1).rev() {
        let l = &levels[k];
        let upper = Lvl { w: levels[k + 1].w, h: levels[k + 1].h, v: levels[k + 1].v.clone() };
        let base = up(&upper, l.w, l.h);
        let cur = Lvl { w: ow, h: oh, v: out };
        let mut rec = up(&cur, l.w, l.h);
        let g = gain(k);
        for i in 0..l.w * l.h {
            let d = l.v[i] - base[i];
            // edge-aware: lift small/medium amplitudes, leave strong edges
            let lift = g * (-(d / p.sigma_r).powi(2)).exp();
            rec[i] += d * (1.0 + lift);
        }
        out = rec;
        ow = l.w;
        oh = l.h;
    }
    let data = lab
        .iter()
        .zip(&out)
        .map(|(c, &l)| {
            let l = l.clamp(0.0, 1.0);
            from_oklab([l, c[1], c[2]])
        })
        .collect();
    Rgba8 { width: img.width, height: img.height, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_is_identity_and_flat_stays_flat() {
        let img = Rgba8 { width: 40, height: 30, data: vec![[128, 120, 110, 255]; 1200] };
        let p = MultiscaleParams { strength: 0.0, ..Default::default() };
        assert_eq!(apply(&img, 40, &p).data, img.data);
        let q = apply(&img, 40, &MultiscaleParams::default());
        for (a, b) in img.data.iter().zip(&q.data) {
            for c in 0..3 {
                assert!((a[c] as i32 - b[c] as i32).abs() <= 1);
            }
        }
    }
}
