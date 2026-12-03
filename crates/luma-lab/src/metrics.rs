//! The quality inspector: what a candidate render did to the photograph, measured against the
//! original render (same size), in OKLab (perceptual lightness, chroma, hue). Hard technical
//! limits reject a candidate; softer ones warn. These are aids for reading the photographs, not a
//! substitute for looking at them.
use lightcraft_raster::Rgba8;
use serde::Serialize;

#[inline]
fn lin(v: u8) -> f32 {
    let x = v as f32 / 255.0;
    if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
}

#[inline]
fn enc(x: f32) -> u8 {
    let x = x.clamp(0.0, 1.0);
    let v = if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
    (v * 255.0 + 0.5) as u8
}

/// sRGB 8-bit → OKLab (L 0..1).
pub fn oklab(p: [u8; 4]) -> [f32; 3] {
    let (r, g, b) = (lin(p[0]), lin(p[1]), lin(p[2]));
    let l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b;
    let m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b;
    let s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b;
    let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
    [
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    ]
}

/// OKLab → sRGB 8-bit.
pub fn from_oklab(c: [f32; 3]) -> [u8; 4] {
    let l = c[0] + 0.3963377774 * c[1] + 0.2158037573 * c[2];
    let m = c[0] - 0.1055613458 * c[1] - 0.0638541728 * c[2];
    let s = c[0] - 0.0894841775 * c[1] - 1.2914855480 * c[2];
    let (l, m, s) = (l * l * l, m * m * m, s * s * s);
    [
        enc(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
        enc(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
        enc(-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s),
        255,
    ]
}

/// A plane of floats with a separable Gaussian blur.
pub struct Plane {
    pub w: usize,
    pub h: usize,
    pub v: Vec<f32>,
}

impl Plane {
    pub fn blur(&self, sigma: f32) -> Plane {
        if sigma <= 0.0 {
            return Plane { w: self.w, h: self.h, v: self.v.clone() };
        }
        let r = (sigma * 3.0).ceil() as i64;
        let k: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
        let sum: f32 = k.iter().sum();
        let k: Vec<f32> = k.iter().map(|x| x / sum).collect();
        let (w, h) = (self.w as i64, self.h as i64);
        let mut tmp = vec![0f32; self.v.len()];
        for y in 0..h {
            for x in 0..w {
                let mut a = 0.0;
                for (j, kk) in k.iter().enumerate() {
                    let xx = (x + j as i64 - r).clamp(0, w - 1);
                    a += kk * self.v[(y * w + xx) as usize];
                }
                tmp[(y * w + x) as usize] = a;
            }
        }
        let mut out = vec![0f32; self.v.len()];
        for y in 0..h {
            for x in 0..w {
                let mut a = 0.0;
                for (j, kk) in k.iter().enumerate() {
                    let yy = (y + j as i64 - r).clamp(0, h - 1);
                    a += kk * tmp[(yy * w + x) as usize];
                }
                out[(y * w + x) as usize] = a;
            }
        }
        Plane { w: self.w, h: self.h, v: out }
    }
}

pub fn lightness(img: &Rgba8) -> Plane {
    Plane { w: img.width, h: img.height, v: img.data.iter().map(|p| oklab(*p)[0]).collect() }
}

/// Immerkær's noise estimate (σ, in OKLab L units) over the flatter parts of a plane.
pub fn noise_sigma(p: &Plane) -> f32 {
    let (w, h) = (p.w, p.h);
    if w < 8 || h < 8 {
        return 0.0;
    }
    let at = |x: usize, y: usize| p.v[y * w + x];
    // gradient for flatness, Immerkær's Laplacian difference for noise
    let mut vals: Vec<(f32, f32)> = Vec::with_capacity((w - 2) * (h - 2));
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let n = at(x - 1, y - 1) - 2.0 * at(x, y - 1) + at(x + 1, y - 1) - 2.0 * at(x - 1, y) + 4.0 * at(x, y)
                - 2.0 * at(x + 1, y)
                + at(x - 1, y + 1)
                - 2.0 * at(x, y + 1)
                + at(x + 1, y + 1);
            let g = (at(x + 1, y) - at(x - 1, y)).abs() + (at(x, y + 1) - at(x, y - 1)).abs();
            vals.push((g, n.abs()));
        }
    }
    vals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let flat = &vals[..(vals.len() / 2).max(1)]; // the flatter half
    let mean: f32 = flat.iter().map(|v| v.1).sum::<f32>() / flat.len() as f32;
    mean * (std::f32::consts::PI / 2.0).sqrt() / 6.0
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Quality {
    /// Overall lightness change (OKLab L mean, new − original).
    pub lightness_shift: f32,
    pub p01_l: [f32; 2],
    pub p50_l: [f32; 2],
    pub p99_l: [f32; 2],
    /// Pixels newly at white / black (any channel ≥ 254 / ≤ 1), fraction of the frame.
    pub new_white_clip: f32,
    pub new_black_clip: f32,
    /// Chroma-weighted mean hue change (degrees) where both renders have colour.
    pub hue_shift_deg: f32,
    /// The same on the original's skin-coloured pixels (photos with people only: golden light on
    /// grass or sand reads as skin-coloured too).
    pub skin_hue_shift_deg: f32,
    /// Share of the frame read as skin-coloured (for context).
    pub skin_share: f32,
    /// Mean OKLab chroma, new / original.
    pub chroma_ratio: f32,
    /// Hasler–Süsstrunk colourfulness, original and new.
    pub colourfulness: [f32; 2],
    /// Lightness standard deviation, new / original (global contrast).
    pub contrast_ratio: f32,
    /// Fine detail energy (|L − blur 1px|), new / original — crunch, sharpening.
    pub fine_ratio: f32,
    /// Medium-scale energy (|blur 1 − blur 6|), new / original — clarity, local contrast.
    pub medium_ratio: f32,
    /// Medium-scale energy in the bands beside strong edges, new / original — halos.
    pub halo_ratio: f32,
    /// Noise (Immerkær σ on flat areas), new / original (native-resolution crops when given).
    pub noise_ratio: f32,
    pub rejects: Vec<String>,
    pub warnings: Vec<String>,
}

fn quantile(v: &mut [f32], q: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() - 1) as f32 * q) as usize]
}

fn mean_abs_diff(a: &Plane, b: &Plane) -> f32 {
    a.v.iter().zip(&b.v).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.v.len().max(1) as f32
}

fn colourfulness(img: &Rgba8) -> f32 {
    let (mut s_rg, mut s_yb, mut ss_rg, mut ss_yb) = (0f64, 0f64, 0f64, 0f64);
    for p in &img.data {
        let rg = p[0] as f64 - p[1] as f64;
        let yb = 0.5 * (p[0] as f64 + p[1] as f64) - p[2] as f64;
        s_rg += rg;
        s_yb += yb;
        ss_rg += rg * rg;
        ss_yb += yb * yb;
    }
    let n = img.data.len().max(1) as f64;
    let (m_rg, m_yb) = (s_rg / n, s_yb / n);
    let (sd_rg, sd_yb) = ((ss_rg / n - m_rg * m_rg).max(0.0).sqrt(), (ss_yb / n - m_yb * m_yb).max(0.0).sqrt());
    ((sd_rg * sd_rg + sd_yb * sd_yb).sqrt() + 0.3 * (m_rg * m_rg + m_yb * m_yb).sqrt()) as f32
}

fn skin_like(lab: [f32; 3]) -> bool {
    let c = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
    let h = lab[2].atan2(lab[1]).to_degrees();
    (0.30..0.92).contains(&lab[0]) && (0.025..0.16).contains(&c) && (25.0..85.0).contains(&h)
}

/// Compare a candidate with the original render. `crops` are native-resolution windows (original,
/// candidate) used for the noise measure; without them the full renders are used.
pub fn inspect(orig: &Rgba8, new: &Rgba8, crops: &[(Rgba8, Rgba8)], people: bool) -> Quality {
    let mut q = Quality::default();
    if orig.width != new.width || orig.height != new.height || orig.data.is_empty() {
        q.rejects.push("render sizes differ".into());
        return q;
    }
    let lo: Vec<[f32; 3]> = orig.data.iter().map(|p| oklab(*p)).collect();
    let ln: Vec<[f32; 3]> = new.data.iter().map(|p| oklab(*p)).collect();
    let n = lo.len() as f32;
    q.lightness_shift = lo.iter().zip(&ln).map(|(a, b)| b[0] - a[0]).sum::<f32>() / n;
    let mut l0: Vec<f32> = lo.iter().map(|c| c[0]).collect();
    let mut l1: Vec<f32> = ln.iter().map(|c| c[0]).collect();
    q.p01_l = [quantile(&mut l0, 0.01), quantile(&mut l1, 0.01)];
    q.p50_l = [quantile(&mut l0, 0.5), quantile(&mut l1, 0.5)];
    q.p99_l = [quantile(&mut l0, 0.99), quantile(&mut l1, 0.99)];
    let clip = |img: &Rgba8| {
        let w = img.data.iter().filter(|p| p[0].max(p[1]).max(p[2]) >= 254).count() as f32;
        let b = img.data.iter().filter(|p| p[0].min(p[1]).min(p[2]) <= 1 && p[0].max(p[1]).max(p[2]) <= 3).count() as f32;
        (w / img.data.len() as f32, b / img.data.len() as f32)
    };
    let (w0, b0) = clip(orig);
    let (w1, b1) = clip(new);
    q.new_white_clip = (w1 - w0).max(0.0);
    q.new_black_clip = (b1 - b0).max(0.0);
    let (mut hs, mut hw, mut ss, mut sw, mut skin, mut c0, mut c1) = (0f64, 0f64, 0f64, 0f64, 0usize, 0f64, 0f64);
    for (a, b) in lo.iter().zip(&ln) {
        let ca = (a[1] * a[1] + a[2] * a[2]).sqrt();
        let cb = (b[1] * b[1] + b[2] * b[2]).sqrt();
        c0 += ca as f64;
        c1 += cb as f64;
        if ca > 0.03 && cb > 0.03 {
            let mut d = (b[2].atan2(b[1]) - a[2].atan2(a[1])).to_degrees().abs();
            if d > 180.0 {
                d = 360.0 - d;
            }
            hs += d as f64 * ca as f64;
            hw += ca as f64;
            if people && skin_like(*a) {
                ss += d as f64;
                sw += 1.0;
            }
        }
        if people && skin_like(*a) {
            skin += 1;
        }
    }
    q.hue_shift_deg = if hw > 0.0 { (hs / hw) as f32 } else { 0.0 };
    q.skin_hue_shift_deg = if sw > 0.0 { (ss / sw) as f32 } else { 0.0 };
    q.skin_share = skin as f32 / n;
    q.chroma_ratio = if c0 > 1e-9 { (c1 / c0) as f32 } else { 1.0 };
    q.colourfulness = [colourfulness(orig), colourfulness(new)];
    let sd = |v: &[[f32; 3]]| {
        let m = v.iter().map(|c| c[0]).sum::<f32>() / v.len() as f32;
        (v.iter().map(|c| (c[0] - m).powi(2)).sum::<f32>() / v.len() as f32).sqrt()
    };
    q.contrast_ratio = sd(&ln) / sd(&lo).max(1e-6);
    let p0 = Plane { w: orig.width, h: orig.height, v: lo.iter().map(|c| c[0]).collect() };
    let p1 = Plane { w: new.width, h: new.height, v: ln.iter().map(|c| c[0]).collect() };
    let (b01, b11) = (p0.blur(1.0), p1.blur(1.0));
    let (b06, b16) = (p0.blur(6.0), p1.blur(6.0));
    q.fine_ratio = mean_abs_diff(&p1, &b11) / mean_abs_diff(&p0, &b01).max(1e-6);
    q.medium_ratio = mean_abs_diff(&b11, &b16) / mean_abs_diff(&b01, &b06).max(1e-6);
    // strong edges of the original (top 3 % gradient), and the band 2..6 px beside them
    let (w, h) = (orig.width, orig.height);
    let mut grad = vec![0f32; w * h];
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let i = y * w + x;
            grad[i] = (b01.v[i + 1] - b01.v[i - 1]).abs() + (b01.v[i + w] - b01.v[i - w]).abs();
        }
    }
    let mut gs = grad.clone();
    let thr = quantile(&mut gs, 0.97);
    let edge = Plane { w, h, v: grad.iter().map(|g| if *g >= thr && thr > 0.0 { 1.0 } else { 0.0 }).collect() };
    let near = edge.blur(3.0);
    let (mut e0, mut e1, mut ne) = (0f32, 0f32, 0usize);
    for i in 0..w * h {
        if edge.v[i] == 0.0 && near.v[i] > 0.02 {
            e0 += (b01.v[i] - b06.v[i]).abs();
            e1 += (b11.v[i] - b16.v[i]).abs();
            ne += 1;
        }
    }
    q.halo_ratio = if ne > 0 && e0 > 1e-6 { e1 / e0 } else { 1.0 };
    let (n0, n1) = if crops.is_empty() {
        (noise_sigma(&p0), noise_sigma(&p1))
    } else {
        let (mut a, mut b) = (0.0, 0.0);
        for (co, cn) in crops {
            a += noise_sigma(&lightness(co));
            b += noise_sigma(&lightness(cn));
        }
        (a, b)
    };
    q.noise_ratio = if n0 > 1e-6 { n1 / n0 } else { 1.0 };
    judge(&mut q);
    q
}

/// Hard technical rejections and softer warnings (round-1 limits; see docs/luma/RESEARCH_LAB.md).
fn judge(q: &mut Quality) {
    let mut reject = |c: bool, s: String| {
        if c {
            q.rejects.push(s)
        }
    };
    reject(q.new_white_clip > 0.006, format!("new white clipping {:.2} %", q.new_white_clip * 100.0));
    reject(q.new_black_clip > 0.012, format!("new black clipping {:.2} %", q.new_black_clip * 100.0));
    reject(q.skin_share > 0.01 && q.skin_hue_shift_deg > 5.0, format!("skin hue moved {:.1}°", q.skin_hue_shift_deg));
    reject(q.hue_shift_deg > 8.0, format!("hues moved {:.1}°", q.hue_shift_deg));
    reject(q.halo_ratio > 1.8, format!("edge halos x{:.2}", q.halo_ratio));
    reject(q.fine_ratio > 1.9, format!("fine detail energy x{:.2} (crunch)", q.fine_ratio));
    reject(q.noise_ratio > 1.6, format!("noise x{:.2}", q.noise_ratio));
    let mut warn = |c: bool, s: String| {
        if c {
            q.warnings.push(s)
        }
    };
    warn(q.new_white_clip > 0.002, format!("some new white clipping ({:.2} %)", q.new_white_clip * 100.0));
    warn(q.new_black_clip > 0.005, format!("some new black clipping ({:.2} %)", q.new_black_clip * 100.0));
    warn(q.chroma_ratio > 1.25, format!("colour +{:.0} %", (q.chroma_ratio - 1.0) * 100.0));
    warn(q.halo_ratio > 1.4, format!("edge halos x{:.2}", q.halo_ratio));
    warn(q.fine_ratio > 1.45, format!("fine detail x{:.2}", q.fine_ratio));
    warn(q.medium_ratio > 1.5, format!("local contrast x{:.2}", q.medium_ratio));
    warn(q.noise_ratio > 1.3, format!("noise x{:.2}", q.noise_ratio));
    warn(q.skin_share > 0.01 && q.skin_hue_shift_deg > 3.0, format!("skin hue moved {:.1}°", q.skin_hue_shift_deg));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(f: impl Fn(usize, usize) -> [u8; 4]) -> Rgba8 {
        let (w, h) = (64, 48);
        Rgba8 { width: w, height: h, data: (0..w * h).map(|i| f(i % w, i / w)).collect() }
    }

    #[test]
    fn oklab_round_trips() {
        for p in [[0u8, 0, 0, 255], [255, 255, 255, 255], [200, 60, 30, 255], [20, 120, 230, 255]] {
            let q = from_oklab(oklab(p));
            for c in 0..3 {
                assert!((p[c] as i32 - q[c] as i32).abs() <= 1, "{p:?} {q:?}");
            }
        }
    }

    #[test]
    fn identical_renders_pass_and_a_blown_out_one_is_rejected() {
        let a = img(|x, y| [(x * 3) as u8, (y * 4) as u8, 120, 255]);
        let q = inspect(&a, &a, &[], false);
        assert!(q.rejects.is_empty() && q.warnings.is_empty(), "{q:?}");
        assert!((q.chroma_ratio - 1.0).abs() < 1e-4 && (q.halo_ratio - 1.0).abs() < 1e-3);
        let b = img(|x, y| if x > 20 { [255, 255, 255, 255] } else { [(x * 3) as u8, (y * 4) as u8, 120, 255] });
        let q = inspect(&a, &b, &[], false);
        assert!(q.rejects.iter().any(|r| r.contains("white clipping")), "{q:?}");
    }

    #[test]
    fn noise_is_measured_on_flat_areas() {
        let flat = img(|_, _| [120, 120, 120, 255]);
        let noisy = img(|x, y| {
            let n = (((x * 7919 + y * 104729) % 23) as i32 - 11) as i32;
            let v = (120 + n) as u8;
            [v, v, v, 255]
        });
        assert!(noise_sigma(&lightness(&flat)) < 1e-4);
        assert!(noise_sigma(&lightness(&noisy)) > 0.005);
    }
}
