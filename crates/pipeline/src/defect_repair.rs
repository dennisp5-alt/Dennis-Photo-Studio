//! Auto Repair (LumaWorks v0.6.33): find the defective parts of a photograph and
//! repair each one with its own local mask.
//!
//! Smart Auto sets the whole photograph. Some problems are local: a sky or a white
//! shirt that clips while the rest is right, a backlit subject left in shadow, or
//! shadows whose noise shows once they have been lifted. Auto Repair scans a small
//! render of the photograph exactly as it will look, builds a soft defect map for
//! each problem it finds, stores that map as an ordinary mask named
//! "Auto Repair · …" (an Object segmentation the renderer samples directly, like
//! Select Subject's), and tunes that mask's local sliders on small renders, only as
//! far as the problem needs. Every repair stays visible and editable in the Masking
//! panel; running Auto Repair again replaces the previous repairs.
//!
//! Defects found:
//! - **Blown highlights**: large clipped areas that sit in a lit scene (a small
//!   specular glint, a lamp, the Moon or a fire in the dark is left alone).
//!   Repaired with local Highlights (and Whites when needed) so the area rolls off
//!   instead of clipping, without turning it grey.
//! - **Dark areas**: large, textured regions in shadow, far darker than a photograph
//!   that has real highlights (a dark foreground under a bright sky, a shaded building,
//!   trees against the light). Repaired with local Exposure and Shadows, highlights
//!   inside the area kept. Silhouettes, night and low-key photographs, dark things in
//!   good light (their own colour) and areas with people or skin tones are left as they
//!   are. A Select Subject mask, when there is one, gets the full repair; the rest of a
//!   dark area a lighter one.
//! - **Noisy shadows**: shadow noise measured on the full preview. It limits how far
//!   a dark area is lifted, adds local Noise reduction to the lifted area, and, when
//!   Smart Auto itself lifted noisy shadows, gets a mask of its own.

use lightcraft_develop::{
    DevelopSettings, LocalAdjustments, Mask, MaskComponent, MaskOp, MaskShape, SegMask,
};
use lightcraft_geom::Point;
use lightcraft_raster::{Plane, Rgb32f};
use serde::Serialize;

use crate::geometry::Frame;
use crate::mask_auto::{
    RegionKind, RegionStats, largest_passing, newly_clipped, region_kind, region_stats,
    smallest_reaching, srgb_to_linear,
};
use crate::{MaskView, Overlay, RenderRequest, SourceInfo};

/// Every Auto Repair mask's name starts with this.
pub const NAME_PREFIX: &str = "Auto Repair";
/// Long edge of the analysis renders.
const EDGE: usize = 224;
/// Side of the stored defect segmentations.
const SEG_SIDE: usize = 128;
/// New white or black clipping (share of the frame) all repairs together may add.
const FRAME_CLIP_LIMIT: f64 = 0.006;

/// Whether `m` is a repair Auto Repair made (and may replace).
pub fn is_auto_repair(m: &Mask) -> bool {
    m.name.starts_with(NAME_PREFIX)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DefectKind {
    BlownHighlights,
    DarkAreas,
    NoisyShadows,
}

impl DefectKind {
    pub fn label(self) -> &'static str {
        match self {
            DefectKind::BlownHighlights => "Blown highlights",
            DefectKind::DarkAreas => "Dark areas",
            DefectKind::NoisyShadows => "Noisy shadows",
        }
    }
}

/// Shadow noise of the photograph, in display code values (0..255).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct NoiseEstimate {
    /// Luminance noise of the cleanest shadow tiles (30th percentile, σ in levels).
    pub luma: f64,
    /// Colour noise of the same tiles (σ in levels).
    pub chroma: f64,
    /// 0 (clean) .. 1 (very noisy once lifted).
    pub score: f64,
    /// Shadow tiles measured.
    pub tiles: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct DefectReport {
    pub kind: DefectKind,
    pub name: String,
    /// Mean alpha of the repair mask over the frame.
    pub coverage: f64,
    /// How bad it was, 0..1.
    pub severity: f64,
    pub adjust: LocalAdjustments,
    pub before: RegionStats,
    pub after: RegionStats,
    pub notes: Vec<&'static str>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct AutoRepairReport {
    pub defects: Vec<DefectReport>,
    pub noise: NoiseEstimate,
    /// Problems looked at and deliberately left alone, in words.
    pub kept: Vec<&'static str>,
    /// The share (0..1) of every repair's strength the frame-wide clipping check allowed.
    pub guard_amount: f64,
    /// Repairs replaced from an earlier run.
    pub replaced: usize,
}

pub struct AutoRepair {
    pub report: AutoRepairReport,
    /// The repair masks, ids from `first_id` on.
    pub masks: Vec<Mask>,
}

// ---------------------------------------------------------------------------------------------
// Small helpers

#[inline]
fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn luma8(p: &[u8; 4]) -> f32 {
    0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32
}

fn quantile_f32(v: &[f32], q: f64) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    s[((s.len() - 1) as f64 * q).round() as usize]
}

fn plane_from(w: usize, h: usize, data: Vec<f32>) -> Plane {
    Plane {
        width: w,
        height: h,
        data,
    }
}

fn blur(p: &Plane, sigma: f32) -> Plane {
    if sigma < 0.3 {
        p.clone()
    } else {
        lightcraft_raster::blur::gaussian(p, sigma)
    }
}

/// 8-connected components of `on` (each a list of pixel indices).
fn components(on: &[bool], w: usize, h: usize) -> Vec<Vec<usize>> {
    let mut seen = vec![false; on.len()];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..on.len() {
        if !on[start] || seen[start] {
            continue;
        }
        let mut comp = Vec::new();
        seen[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            comp.push(i);
            let (x, y) = ((i % w) as isize, (i / w) as isize);
            for dy in -1..=1isize {
                for dx in -1..=1isize {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if on[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        out.push(comp);
    }
    out
}

/// The display encoding of a linear value, 0..255.
#[inline]
fn encode(v: f32) -> f32 {
    let x = v.clamp(0.0, 1.0);
    255.0
        * if x <= 0.003_130_8 {
            12.92 * x
        } else {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        }
}

// ---------------------------------------------------------------------------------------------
// Noise

/// Tile side (preview pixels) the noise is measured in.
const NOISE_TILE: usize = 32;
/// Most tiles measured (spread evenly), which bounds the cost on large previews.
const NOISE_MAX_TILES: usize = 1600;

/// Shadow noise of `src` (linear, preferably the full preview: a thumbnail averages the
/// noise away). Immerkær's fast estimate per tile, on display-encoded luminance and colour
/// differences, over tiles whose level is a shadow (14..100); the 30th percentile keeps
/// texture (leaves, fabric) from counting as noise.
pub fn estimate_noise(src: &Rgb32f) -> NoiseEstimate {
    let (w, h) = (src.width, src.height);
    if w < NOISE_TILE + 2 || h < NOISE_TILE + 2 {
        return NoiseEstimate::default();
    }
    let (tx, ty) = ((w - 2) / NOISE_TILE, (h - 2) / NOISE_TILE);
    let step = ((tx * ty) as f64 / NOISE_MAX_TILES as f64)
        .sqrt()
        .ceil()
        .max(1.0) as usize;
    let n = NOISE_TILE + 2;
    let mut yv = vec![0f32; n * n];
    let mut cr = vec![0f32; n * n];
    let mut cb = vec![0f32; n * n];
    let (mut sl, mut sc) = (Vec::new(), Vec::new());
    let k = (std::f32::consts::PI / 2.0).sqrt() / (6.0 * (NOISE_TILE * NOISE_TILE) as f32);
    let sigma = |v: &[f32]| -> f32 {
        let mut acc = 0.0f32;
        for y in 1..n - 1 {
            for x in 1..n - 1 {
                let at = |dx: isize, dy: isize| {
                    v[(y as isize + dy) as usize * n + (x as isize + dx) as usize]
                };
                let c = at(-1, -1) - 2.0 * at(0, -1) + at(1, -1) - 2.0 * at(-1, 0) + 4.0 * at(0, 0)
                    - 2.0 * at(1, 0)
                    + at(-1, 1)
                    - 2.0 * at(0, 1)
                    + at(1, 1);
                acc += c.abs();
            }
        }
        acc * k
    };
    for gy in (0..ty).step_by(step) {
        for gx in (0..tx).step_by(step) {
            let (x0, y0) = (gx * NOISE_TILE, gy * NOISE_TILE);
            let mut mean = 0.0f32;
            for y in 0..n {
                for x in 0..n {
                    let p = src.data[(y0 + y) * w + x0 + x];
                    let l = encode(0.2627 * p[0] + 0.6780 * p[1] + 0.0593 * p[2]);
                    yv[y * n + x] = l;
                    cr[y * n + x] = encode(p[0]) - l;
                    cb[y * n + x] = encode(p[2]) - l;
                    mean += l;
                }
            }
            mean /= (n * n) as f32;
            if !(14.0..=100.0).contains(&mean) {
                continue;
            }
            sl.push(sigma(&yv));
            sc.push(0.5 * (sigma(&cr) + sigma(&cb)));
        }
    }
    if sl.len() < 6 {
        return NoiseEstimate {
            tiles: sl.len(),
            ..Default::default()
        };
    }
    let luma = quantile_f32(&sl, 0.30);
    let chroma = quantile_f32(&sc, 0.30);
    let score = smooth(1.0, 4.0, luma).max(0.8 * smooth(1.5, 6.0, chroma));
    NoiseEstimate {
        luma: luma as f64,
        chroma: chroma as f64,
        score: score as f64,
        tiles: sl.len(),
    }
}

// ---------------------------------------------------------------------------------------------
// Detection (pure: works on one display-referred render, so its policy is testable)

/// A defect found on the analysis render: its soft map (0..1 per pixel) and severity.
#[derive(Clone, Debug)]
pub struct Found {
    pub kind: DefectKind,
    pub alpha: Vec<f32>,
    pub severity: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Detection {
    pub found: Vec<Found>,
    pub kept: Vec<&'static str>,
}

/// Global statistics of the analysis render.
struct Frame8 {
    w: usize,
    h: usize,
    l: Vec<f32>,
    /// How light a pixel looks: luma, or most of its brightest channel for strong colours
    /// (a saturated red hat has a low luma but is not dark).
    v: Vec<f32>,
    /// Skin-coloured blobs (any depth of skin; some wood, brick and sand too).
    skin: Vec<bool>,
    maxc: Vec<u8>,
    p90: f32,
    median: f32,
}

impl Frame8 {
    fn new(img: &[[u8; 4]], w: usize, h: usize) -> Frame8 {
        let l: Vec<f32> = img.iter().map(luma8).collect();
        let maxc: Vec<u8> = img.iter().map(|p| p[0].max(p[1]).max(p[2])).collect();
        let v = l
            .iter()
            .zip(&maxc)
            .map(|(l, m)| l.max(0.75 * *m as f32))
            .collect();
        // Skin tones: warm, moderately saturated, red clearly above green, in blobs big
        // enough to be a face or arms (scattered warm pixels in earth or brick do not count).
        let raw: Vec<bool> = img
            .iter()
            .zip(&l)
            .map(|(p, &y)| {
                let (r, g, b) = (p[0] as f32, p[1] as f32, p[2] as f32);
                if !(r > g
                    && g > b
                    && r - g >= 10.0
                    && r - b >= 25.0
                    && (20.0..=235.0).contains(&y))
                {
                    return false;
                }
                let hue = 60.0 * (g - b) / (r - b);
                let sat = (r - b) / r;
                (8.0..=42.0).contains(&hue) && (0.18..=0.68).contains(&sat)
            })
            .collect();
        let mut skin = vec![false; raw.len()];
        for comp in components(&raw, w, h) {
            if comp.len() as f64 >= 0.002 * raw.len() as f64 {
                for i in comp {
                    skin[i] = true;
                }
            }
        }
        let mut s = l.clone();
        s.sort_by(|a, b| a.total_cmp(b));
        let q = |q: f64| s[((s.len() - 1) as f64 * q).round() as usize];
        Frame8 {
            w,
            h,
            p90: q(0.90),
            median: q(0.50),
            l,
            v,
            skin,
            maxc,
        }
    }

    fn long(&self) -> f32 {
        self.w.max(self.h) as f32
    }
}

/// Blown highlights: clipped (any channel 250+) areas of at least 0.2 % of the frame whose
/// surroundings are lit. The map covers the clipped area and the bright shoulder around it.
fn detect_blown(f: &Frame8, out: &mut Detection) {
    let n = f.l.len();
    let on: Vec<bool> = f.maxc.iter().map(|&m| m >= 250).collect();
    let clipped_share = on.iter().filter(|&&b| b).count() as f64 / n as f64;
    if clipped_share < 0.002 {
        return;
    }
    if clipped_share > 0.40 {
        out.kept
            .push("mostly white photo (high key, snow or white backdrop): highlights kept");
        return;
    }
    let ring_r = (0.03 * f.long()).round().max(3.0) as isize;
    let mut core = vec![0f32; n];
    let (mut kept_area, mut light_sources) = (0usize, 0usize);
    for comp in components(&on, f.w, f.h) {
        if (comp.len() as f64) < 0.002 * n as f64 {
            continue;
        }
        // the median brightness of a ring around the component: a lamp, the Moon or a fire
        // sits in the dark, a sky or a white shirt in a lit scene
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for &i in &comp {
            let (x, y) = (i % f.w, i / f.w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        let mut ring = Vec::new();
        let (bx0, by0) = (
            (x0 as isize - ring_r).max(0) as usize,
            (y0 as isize - ring_r).max(0) as usize,
        );
        let (bx1, by1) = (
            (x1 as isize + ring_r).min(f.w as isize - 1) as usize,
            (y1 as isize + ring_r).min(f.h as isize - 1) as usize,
        );
        for y in by0..=by1 {
            for x in bx0..=bx1 {
                let i = y * f.w + x;
                if !on[i] {
                    ring.push(f.l[i]);
                }
            }
        }
        if quantile_f32(&ring, 0.5) < 60.0 {
            light_sources += 1;
            continue;
        }
        kept_area += comp.len();
        for &i in &comp {
            core[i] = 1.0;
        }
    }
    if light_sources > 0 && kept_area == 0 {
        out.kept
            .push("bright lights in a dark scene (lamps, Moon, fire): kept");
    }
    if (kept_area as f64) < 0.002 * n as f64 {
        return;
    }
    // grow over the bright shoulder, never into the midtones
    let grown = blur(&plane_from(f.w, f.h, core), 0.02 * f.long());
    let alpha: Vec<f32> = grown
        .data
        .iter()
        .zip(&f.l)
        .map(|(g, l)| (g * 3.0).min(1.0) * smooth(150.0, 225.0, *l))
        .collect();
    let alpha = blur(&plane_from(f.w, f.h, alpha), 1.0).data;
    let severity = (kept_area as f64 / n as f64 / 0.15).min(1.0);
    out.found.push(Found {
        kind: DefectKind::BlownHighlights,
        alpha,
        severity,
    });
}

/// Dark areas: regions of at least 2.5 % of the frame whose local level is below 62 (of 255)
/// in a photograph with real highlights (p90 ≥ 150), with texture to show. `subject`: a Select
/// Subject mask on the same render, if any.
fn detect_dark(f: &Frame8, subject: Option<&[f32]>, out: &mut Detection) {
    let n = f.l.len();
    if f.median < 50.0 && f.p90 < 140.0 {
        out.kept.push("low-key or night photo: dark areas kept");
        return;
    }
    if f.p90 < 150.0 {
        return;
    }
    let vp = plane_from(f.w, f.h, f.v.clone());
    let local = blur(&vp, 0.035 * f.long());
    let fine = blur(&vp, 1.2);
    let hp: Vec<f32> =
        f.v.iter()
            .zip(&fine.data)
            .map(|(a, b)| (a - b).abs())
            .collect();
    let tex = blur(&plane_from(f.w, f.h, hp), 0.03 * f.long());
    let on: Vec<bool> = (0..n)
        .map(|i| local.data[i] < 62.0 && f.v[i] < 95.0)
        .collect();
    let mut core = vec![0f32; n];
    let (mut area, mut silhouettes, mut lit, mut skin_kept, mut darkness) =
        (0usize, 0usize, 0usize, 0usize, 0.0f64);
    for comp in components(&on, f.w, f.h) {
        if (comp.len() as f64) < 0.025 * n as f64 {
            continue;
        }
        let vs: Vec<f32> = comp.iter().map(|&i| f.v[i]).collect();
        let med = quantile_f32(&vs, 0.5);
        let t = comp.iter().map(|&i| tex.data[i]).sum::<f32>() / comp.len() as f32;
        // a silhouette (near-black, nothing to show) is a choice, not a defect
        if med < 9.0 || (med < 20.0 && t < 0.8) {
            silhouettes += 1;
            continue;
        }
        if t < 1.0 && med < 25.0 {
            continue;
        }
        // An area in shadow is dim throughout: even its whites only reach a mid tone. A dark
        // thing in good light (dark skin, a black jacket, dark water, dark hair) still has
        // truly bright parts inside it — speculars, catchlights, foam, sheen — so its
        // darkness is its own colour, not a missing exposure. The bright parts are not in the
        // component itself, so look over its footprint (the component with its holes).
        let mut own = vec![0f32; n];
        for &i in &comp {
            own[i] = 1.0;
        }
        let foot = blur(&plane_from(f.w, f.h, own), 0.02 * f.long());
        let fv: Vec<f32> = (0..n)
            .filter(|&i| foot.data[i] > 0.6)
            .map(|i| f.v[i])
            .collect();
        let bright = fv.iter().filter(|&&v| v >= 175.0).count() as f64 / fv.len().max(1) as f64;
        let top = quantile_f32(&fv, 0.995);
        if top >= 175.0 || bright > 0.01 {
            lit += 1;
            continue;
        }
        // People are never brightened here. From pixels alone a person in shade and a
        // darker-skinned person in good light look alike, and lightening someone's skin is not
        // a repair; lifting only the pixels that read as skin leaves a blotchy face. So an area
        // with skin tones in it is left whole to Smart Auto's global exposure and to Auto on a
        // Select Subject mask, which the person chooses. (Wood, sand and earth share the hues
        // and are left alone with it.)
        let skin_share = comp.iter().filter(|&&i| f.skin[i]).count() as f64 / comp.len() as f64;
        if skin_share >= 0.10 {
            skin_kept += 1;
            continue;
        }
        area += comp.len();
        darkness += comp.len() as f64 * ((62.0 - med as f64) / 62.0).max(0.0);
        for &i in &comp {
            core[i] = 1.0;
        }
    }
    if lit > 0 && area == 0 {
        out.kept
            .push("dark subjects that are well lit (their own colour): kept");
    }
    if skin_kept > 0 {
        out.kept
            .push("dark areas with people or skin tones: left to Smart Auto and Subject Auto");
    }
    if silhouettes > 0 && area == 0 {
        out.kept
            .push("silhouette against a bright background: kept");
    }
    if area == 0 {
        return;
    }
    let grown = blur(&plane_from(f.w, f.h, core), 0.025 * f.long());
    let alpha: Vec<f32> = (0..n)
        .map(|i| {
            let a = (grown.data[i] * 1.6).min(1.0) * (1.0 - smooth(110.0, 185.0, f.l[i]));
            // a Select Subject mask: the subject gets the full repair, the rest a lighter one
            match subject {
                Some(s) => a * (0.55 + 0.45 * s[i]),
                None => a,
            }
        })
        .collect();
    let alpha = blur(&plane_from(f.w, f.h, alpha), 1.0).data;
    let severity = (darkness / n as f64 / 0.25).min(1.0);
    out.found.push(Found {
        kind: DefectKind::DarkAreas,
        alpha,
        severity,
    });
}

/// Noisy shadows that Smart Auto (or the person) already lifted: a mask over the shadows,
/// leaving out what the dark-area repair covers (it carries its own noise reduction).
fn detect_noisy_shadows(
    f: &Frame8,
    noise: &NoiseEstimate,
    lifted: bool,
    dark: Option<&[f32]>,
    out: &mut Detection,
) {
    if !lifted || noise.score < 0.25 {
        return;
    }
    let n = f.l.len();
    let alpha: Vec<f32> = (0..n)
        .map(|i| {
            let a = smooth(4.0, 14.0, f.l[i]) * (1.0 - smooth(60.0, 115.0, f.l[i]));
            a * (1.0 - dark.map_or(0.0, |d| d[i]))
        })
        .collect();
    let alpha = blur(&plane_from(f.w, f.h, alpha), 0.006 * f.long()).data;
    let coverage = alpha.iter().map(|&a| a as f64).sum::<f64>() / n as f64;
    if coverage < 0.03 {
        return;
    }
    out.found.push(Found {
        kind: DefectKind::NoisyShadows,
        alpha,
        severity: noise.score,
    });
}

/// Every defect on one analysis render (`img`, `w × h`, display-referred sRGB).
pub fn detect(
    img: &[[u8; 4]],
    w: usize,
    h: usize,
    subject: Option<&[f32]>,
    noise: &NoiseEstimate,
    lifted: bool,
) -> Detection {
    let mut out = Detection::default();
    if w < 16 || h < 16 || img.len() != w * h {
        return out;
    }
    let f = Frame8::new(img, w, h);
    detect_blown(&f, &mut out);
    detect_dark(&f, subject, &mut out);
    let dark = out
        .found
        .iter()
        .find(|d| d.kind == DefectKind::DarkAreas)
        .map(|d| d.alpha.clone());
    detect_noisy_shadows(&f, noise, lifted, dark.as_deref(), &mut out);
    out
}

// ---------------------------------------------------------------------------------------------
// Masks

/// The soft map `alpha` (on the analysis render, whose frame is `frame`) as a stored
/// segmentation over the oriented, uncropped image.
fn seg_of(alpha: &[f32], w: usize, h: usize, frame: &Frame) -> SegMask {
    let n2o = frame.norm_to_out(w, h);
    let mut logits = vec![-16.0f32; SEG_SIDE * SEG_SIDE];
    let at = |x: isize, y: isize| -> f32 {
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
            0.0
        } else {
            alpha[y as usize * w + x as usize]
        }
    };
    for gy in 0..SEG_SIDE {
        for gx in 0..SEG_SIDE {
            let n = Point::new(
                (gx as f64 + 0.5) / SEG_SIDE as f64,
                (gy as f64 + 0.5) / SEG_SIDE as f64,
            );
            let o = n2o.apply(n);
            let (fx, fy) = (o.x - 0.5, o.y - 0.5);
            let (x0, y0) = (fx.floor() as isize, fy.floor() as isize);
            let (tx, ty) = ((fx - x0 as f64) as f32, (fy - y0 as f64) as f32);
            let a = (at(x0, y0) * (1.0 - tx) + at(x0 + 1, y0) * tx) * (1.0 - ty)
                + (at(x0, y0 + 1) * (1.0 - tx) + at(x0 + 1, y0 + 1) * tx) * ty;
            let a = a.clamp(1e-6, 1.0 - 1e-6);
            logits[gy * SEG_SIDE + gx] = (a / (1.0 - a)).ln().clamp(-15.8, 15.8);
        }
    }
    SegMask::from_logits(SEG_SIDE, &logits)
}

fn repair_mask(id: u32, kind: DefectKind, seg: SegMask) -> Mask {
    Mask {
        id,
        name: format!("{NAME_PREFIX} · {}", kind.label()),
        visible: true,
        invert: false,
        components: vec![MaskComponent {
            name: None,
            op: MaskOp::Add,
            invert: false,
            hidden: false,
            shape: MaskShape::Object {
                hint: Vec::new(),
                exclude: Vec::new(),
                seg: Some(seg),
                detail: Vec::new(),
                edge: 0.0,
            },
        }],
        adjust: LocalAdjustments::default(),
        refine: 0.0,
    }
}

// ---------------------------------------------------------------------------------------------
// Tuning: each repair's sliders, measured on renders of the photograph as it will look

struct Renderer<'a> {
    proxy: Rgb32f,
    info: &'a SourceInfo,
    req: RenderRequest,
}

impl Renderer<'_> {
    fn render(&self, s: &DevelopSettings) -> Vec<[u8; 4]> {
        crate::render(&self.proxy, self.info, s, &self.req)
            .image
            .data
    }
}

/// Blown highlights: pull local Highlights until the area no longer clips (Whites too when
/// Highlights alone cannot), without dulling it into grey.
fn tune_blown(
    measure: &dyn Fn(&LocalAdjustments) -> RegionStats,
    before: &RegionStats,
    notes: &mut Vec<&'static str>,
) -> LocalAdjustments {
    let base = LocalAdjustments::default();
    let pull = |k: f64| LocalAdjustments {
        highlights: (-85.0 * k).round() + 0.0,
        ..base
    };
    let reached = |a: &LocalAdjustments| {
        let st = measure(a);
        st.white_clip <= 0.012 && st.p99 <= 248.0
    };
    let k = smallest_reaching(|k| reached(&pull(k)));
    // the area must stay bright: a blown sky becomes a bright sky, not a grey one
    let keep = largest_passing(|x| measure(&pull(k * x)).median >= before.median - 28.0);
    let mut a = pull(k * keep);
    if keep < 1.0 {
        notes.push("held back to keep the area bright");
    }
    if measure(&a).white_clip > 0.03 {
        let b = a;
        let whites = move |k: f64| LocalAdjustments {
            whites: (-30.0 * k).round() + 0.0,
            ..b
        };
        let k = smallest_reaching(|k| measure(&whites(k)).white_clip <= 0.015);
        a = whites(k);
    }
    let after = measure(&a);
    if a.highlights != 0.0 {
        notes.push("recovered highlights");
    }
    if a.whites != 0.0 {
        notes.push("softened clipped whites");
    }
    if after.white_clip > 0.5 * before.white_clip.max(1e-6) && before.p99 - after.p99 < 3.0 {
        notes.push("clipped beyond recovery in a JPEG: only the edges roll off");
    }
    a
}

/// Dark areas: local Exposure toward a readable level (limited by noise), then Shadows for
/// what is still blocked; newly clipped highlights inside the area are not allowed.
#[allow(clippy::too_many_arguments)]
fn tune_dark(
    measure: &dyn Fn(&LocalAdjustments) -> RegionStats,
    new_whites: &dyn Fn(&LocalAdjustments) -> f64,
    before: &RegionStats,
    rest: Option<&RegionStats>,
    noise: &NoiseEstimate,
    notes: &mut Vec<&'static str>,
) -> Option<LocalAdjustments> {
    let rest_median = rest.map_or(170.0, |r| r.median);
    let goal = (rest_median - 45.0).min(88.0).max(before.median + 10.0);
    if goal - before.median < 10.0 {
        return None;
    }
    let max_ev = 1.1 * (1.0 - 0.5 * noise.score);
    let mut e = (srgb_to_linear(goal) / srgb_to_linear(before.median.max(1.0)))
        .log2()
        .clamp(0.0, max_ev);
    for _ in 0..2 {
        let m = measure(&LocalAdjustments {
            exposure: e,
            ..Default::default()
        })
        .median;
        if (m - goal).abs() <= 4.0 {
            break;
        }
        e = (e + 0.8 * (srgb_to_linear(goal) / srgb_to_linear(m.max(1.0))).log2())
            .clamp(0.0, max_ev);
    }
    if e >= max_ev - 1e-6 && noise.score > 0.1 {
        notes.push("lift limited by shadow noise");
    }
    let mut e = (e * 20.0).round() / 20.0;
    let ok = |k: f64| {
        new_whites(&LocalAdjustments {
            exposure: ((e * k) * 20.0).floor() / 20.0,
            ..Default::default()
        }) <= 0.015
    };
    let k = largest_passing(ok);
    if k < 1.0 {
        notes.push("held back to avoid clipping");
    }
    e = ((e * k) * 20.0).floor() / 20.0;
    let mut a = LocalAdjustments {
        exposure: e + 0.0,
        ..Default::default()
    };
    let now = measure(&a);
    if now.p10 < 28.0 {
        let b = a;
        let lift = move |k: f64| LocalAdjustments {
            shadows: (45.0 * k).round() + 0.0,
            ..b
        };
        let k = smallest_reaching(|k| measure(&lift(k)).p10 >= 34.0);
        if measure(&lift(k)).p10 - now.p10 >= 3.0 {
            a = lift(k);
        }
    }
    if a.exposure == 0.0 && a.shadows == 0.0 {
        return None;
    }
    notes.push("brightened");
    if a.shadows != 0.0 {
        notes.push("opened shadows");
    }
    // the lift makes noise visible: clean it where it is lifted
    if noise.score > 0.12 {
        let strength =
            (0.5 + 0.5 * (a.exposure / 1.0).min(1.0)).max(if a.shadows > 15.0 { 0.6 } else { 0.0 });
        a.noise = ((12.0 + 48.0 * noise.score) * strength).round();
        if a.noise > 0.0 {
            notes.push("reduced noise where lifted");
        }
    }
    Some(a)
}

/// Auto Repair for the photograph `src` (linear; the full preview is best: noise is measured on
/// it) as `s` edits it. Earlier repairs in `s` are ignored and replaced; the returned masks take
/// ids from the first id `s` has free once they are gone.
pub fn auto_repair(src: &Rgb32f, info: &SourceInfo, s: &DevelopSettings) -> AutoRepair {
    let mut report = AutoRepairReport {
        guard_amount: 1.0,
        replaced: s.masks.iter().filter(|m| is_auto_repair(m)).count(),
        ..Default::default()
    };
    let mut clean = s.clone();
    clean.masks.retain(|m| !is_auto_repair(m));
    let first_id = clean.next_mask_id();
    // The analysis frame: the whole (uncropped, not perspective-corrected) photograph, so
    // render pixels map straight to the oriented image the masks are stored over.
    let mut analysis = clean.clone();
    analysis.geometry = Default::default();
    let proxy =
        lightcraft_raster::resample::fit(src, EDGE, EDGE, lightcraft_raster::resample::Filter::Box);
    let mut req = RenderRequest::fit(EDGE, EDGE);
    req.apply_crop = false;
    let r = Renderer { proxy, info, req };
    let first = crate::render(&r.proxy, info, &analysis, &r.req).image;
    let (w, h, base) = (first.width, first.height, first.data);
    let frame = Frame::new(r.proxy.width, r.proxy.height, &analysis, false);
    if base.len() != w * h || w < 16 || h < 16 {
        return AutoRepair {
            report,
            masks: Vec::new(),
        };
    }
    report.noise = estimate_noise(src);

    // A Select Subject mask the person made, measured on the same render.
    let subject = clean
        .masks
        .iter()
        .find(|m| {
            m.visible
                && region_kind(m) == RegionKind::Subject
                && !m.invert
                && m.components
                    .iter()
                    .any(|c| matches!(&c.shape, MaskShape::Object { seg: Some(_), .. }))
        })
        .map(|m| {
            let mut areq = r.req;
            areq.overlay = Overlay::Mask {
                id: m.id.min(u16::MAX as u32) as u16,
                view: MaskView::WhiteOnBlack,
                color: [255, 255, 255],
                opacity: 100,
            };
            crate::render(&r.proxy, info, &analysis, &areq)
                .image
                .data
                .iter()
                .map(|p| p[0] as f32 / 255.0)
                .collect::<Vec<f32>>()
        })
        .filter(|a| a.len() == w * h);
    let lifted = clean.light.exposure > 0.35
        || clean.light.shadows > 20.0
        || clean.curve.shadows > 8.0
        || clean.curve.darks > 8.0;
    let found = detect(&base, w, h, subject.as_deref(), &report.noise, lifted);
    report.kept = found.kept;

    let mut work = analysis.clone();
    let mut masks: Vec<Mask> = Vec::new();
    for d in found.found {
        let id = first_id + masks.len() as u32;
        let mut m = repair_mask(id, d.kind, seg_of(&d.alpha, w, h, &frame));
        work.masks.push(m.clone());
        let i = work.masks.len() - 1;
        // measured with the map as the renderer evaluates it
        let mut areq = r.req;
        areq.overlay = Overlay::Mask {
            id: id.min(u16::MAX as u32) as u16,
            view: MaskView::WhiteOnBlack,
            color: [255, 255, 255],
            opacity: 100,
        };
        let alpha: Vec<f64> = crate::render(&r.proxy, info, &work, &areq)
            .image
            .data
            .iter()
            .map(|p| p[0] as f64 / 255.0)
            .collect();
        if alpha.len() != w * h {
            work.masks.pop();
            continue;
        }
        let coverage = alpha.iter().sum::<f64>() / alpha.len() as f64;
        if coverage < 0.004 {
            work.masks.pop();
            continue;
        }
        let before_img = r.render(&work);
        let before = region_stats(&before_img, &alpha);
        let mut notes = Vec::new();
        let tuned = {
            let render_with = |a: &LocalAdjustments| {
                let mut t = work.clone();
                t.masks[i].adjust = *a;
                r.render(&t)
            };
            let measure = |a: &LocalAdjustments| region_stats(&render_with(a), &alpha);
            let new_whites =
                |a: &LocalAdjustments| newly_clipped(&before_img, &render_with(a), &alpha, true);
            let adjust = match d.kind {
                DefectKind::BlownHighlights => Some(tune_blown(&measure, &before, &mut notes))
                    .filter(|a| a.highlights != 0.0 || a.whites != 0.0),
                DefectKind::DarkAreas => {
                    let rest_w: Vec<f64> = alpha.iter().map(|a| 1.0 - a).collect();
                    let rest = (coverage < 0.97).then(|| region_stats(&before_img, &rest_w));
                    tune_dark(
                        &measure,
                        &new_whites,
                        &before,
                        rest.as_ref(),
                        &report.noise,
                        &mut notes,
                    )
                }
                DefectKind::NoisyShadows => {
                    notes.push("reduced noise in lifted shadows");
                    Some(LocalAdjustments {
                        noise: (10.0 + 45.0 * report.noise.score).round(),
                        ..Default::default()
                    })
                }
            };
            // global noise reduction (Auto Detail) already cleans part of it
            let relief = 1.0 - 0.5 * (clean.detail.nr_luminance / 40.0).clamp(0.0, 1.0);
            adjust.map(|mut a| {
                a.noise = (a.noise * relief).round() + 0.0;
                (a, measure(&a))
            })
        };
        let Some((adjust, after)) = tuned else {
            work.masks.pop();
            continue;
        };
        work.masks[i].adjust = adjust;
        m.adjust = adjust;
        report.defects.push(DefectReport {
            kind: d.kind,
            name: m.name.clone(),
            coverage,
            severity: d.severity,
            adjust,
            before,
            after,
            notes,
        });
        masks.push(m);
    }

    // Frame-wide check: all repairs together may not add clipping; if they do, every repair is
    // scaled back by the same share (its Amount).
    if !masks.is_empty() {
        let ones = vec![1.0f64; w * h];
        let n0 = analysis.masks.len();
        let scaled = |k: f64| {
            let mut t = work.clone();
            for m in t.masks[n0..].iter_mut() {
                m.adjust.amount = (100.0 * k).round();
            }
            t
        };
        let ok = |k: f64| {
            let img = r.render(&scaled(k));
            newly_clipped(&base, &img, &ones, true) <= FRAME_CLIP_LIMIT
                && newly_clipped(&base, &img, &ones, false) <= FRAME_CLIP_LIMIT
        };
        let k = largest_passing(ok);
        report.guard_amount = k;
        if k < 1.0 {
            for m in masks.iter_mut() {
                m.adjust.amount = (100.0 * k).round();
            }
            for d in report.defects.iter_mut() {
                d.adjust.amount = (100.0 * k).round();
                d.notes.push("scaled back by the clipping check");
            }
            if k <= 0.0 {
                masks.clear();
                report.defects.clear();
                report
                    .kept
                    .push("repairs would clip the photo: none applied");
            }
        }
    }
    AutoRepair { report, masks }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(v: f32) -> u8 {
        encode(v).round() as u8
    }

    /// Display-referred test frame from a closure giving sRGB levels.
    fn frame(w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> Vec<[u8; 4]> {
        (0..w * h)
            .map(|i| {
                let p = f(i % w, i / w);
                [p[0], p[1], p[2], 255]
            })
            .collect()
    }

    fn texture(x: usize, y: usize) -> i32 {
        ((x * 7 + y * 13) % 11) as i32 - 5
    }

    #[test]
    fn a_blown_sky_over_a_lit_landscape_is_found() {
        let (w, h) = (200, 150);
        let img = frame(w, h, |x, y| {
            if y < 50 {
                [255, 255, 255]
            } else {
                let v = (120 + texture(x, y) * 3) as u8;
                [v, v, v]
            }
        });
        let d = detect(&img, w, h, None, &NoiseEstimate::default(), false);
        let b = d
            .found
            .iter()
            .find(|f| f.kind == DefectKind::BlownHighlights)
            .expect("blown sky found");
        assert!(b.alpha[10 * w + 100] > 0.8, "inside the sky");
        assert!(b.alpha[120 * w + 100] < 0.05, "the land is untouched");
    }

    #[test]
    fn lamps_and_the_moon_in_the_dark_are_not_defects() {
        let (w, h) = (200, 150);
        let img = frame(w, h, |x, y| {
            let (dx, dy) = (x as i32 - 100, y as i32 - 60);
            if dx * dx + dy * dy < 15 * 15 {
                [255, 255, 250]
            } else {
                [8, 8, 12]
            }
        });
        let d = detect(&img, w, h, None, &NoiseEstimate::default(), false);
        assert!(
            d.found.is_empty(),
            "{:?}",
            d.found.iter().map(|f| f.kind).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_backlit_subject_is_found_but_a_silhouette_is_kept() {
        let (w, h) = (200, 150);
        // bright sky, a textured dark subject in the lower middle
        let backlit = frame(w, h, |x, y| {
            if (60..140).contains(&x) && y > 50 {
                let v = (35 + texture(x, y) * 3) as u8;
                [v, v, v]
            } else {
                [215, 220, 230]
            }
        });
        let d = detect(&backlit, w, h, None, &NoiseEstimate::default(), false);
        let dark = d
            .found
            .iter()
            .find(|f| f.kind == DefectKind::DarkAreas)
            .expect("dark subject found");
        assert!(dark.alpha[100 * w + 100] > 0.6);
        assert!(dark.alpha[10 * w + 10] < 0.05, "the sky is untouched");
        // the same shape, near black and featureless
        let silhouette = frame(w, h, |x, y| {
            if (60..140).contains(&x) && y > 50 {
                [4, 4, 5]
            } else {
                [215, 220, 230]
            }
        });
        let d = detect(&silhouette, w, h, None, &NoiseEstimate::default(), false);
        assert!(d.found.iter().all(|f| f.kind != DefectKind::DarkAreas));
        assert!(d.kept.iter().any(|k| k.contains("silhouette")));
    }

    #[test]
    fn night_photos_keep_their_darkness() {
        let (w, h) = (200, 150);
        let img = frame(w, h, |x, y| {
            let v = (30 + texture(x, y) * 2) as u8;
            [v, v, v + 4]
        });
        let d = detect(&img, w, h, None, &NoiseEstimate::default(), false);
        assert!(d.found.is_empty());
    }

    #[test]
    fn noise_is_measured_and_texture_is_not_mistaken_for_it() {
        let lin = |v: u8| {
            let x = v as f32 / 255.0;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        // clean shadows
        let clean = Rgb32f::from_fn(640, 480, |_, _| {
            let v = lin(40);
            [v, v, v]
        });
        assert!(estimate_noise(&clean).score < 0.05);
        // shadows with ±6 level pseudo-random noise
        let rnd = |x: usize, y: usize| {
            let mut h = (x as u32).wrapping_mul(0x9E37_79B9) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
            h ^= h >> 15;
            h = h.wrapping_mul(0x2C1B_3C6D);
            h ^= h >> 12;
            (h % 13) as i32 - 6
        };
        let noisy = Rgb32f::from_fn(640, 480, |x, y| {
            let v = lin((40 + rnd(x, y)) as u8);
            [v, v, v]
        });
        let n = estimate_noise(&noisy);
        assert!(n.score > 0.5, "{n:?}");
        // a clean photo where some shadow tiles are strongly textured (leaves)
        let leaves = Rgb32f::from_fn(640, 480, |x, y| {
            let v = if x < 200 {
                lin((40 + ((x / 3 + y / 3) % 2) as i32 * 30) as u8)
            } else {
                lin(40)
            };
            [v, v, v]
        });
        assert!(
            estimate_noise(&leaves).score < 0.1,
            "{:?}",
            estimate_noise(&leaves)
        );
        let _ = enc(0.5);
    }

    /// Linear test source from sRGB levels.
    fn src(w: usize, h: usize, f: impl Fn(usize, usize) -> u8) -> Rgb32f {
        Rgb32f::from_fn(w, h, |x, y| {
            let x8 = f(x, y) as f32 / 255.0;
            let v = if x8 <= 0.04045 {
                x8 / 12.92
            } else {
                ((x8 + 0.055) / 1.055).powf(2.4)
            };
            [v, v, v]
        })
    }

    #[test]
    fn a_backlit_photo_gets_a_dark_area_repair_that_brightens_only_the_subject() {
        // a clean subject: soft gradient and broad stripes, no pixel noise
        let img = src(320, 240, |x, y| {
            if (90..230).contains(&x) && y > 80 {
                (26 + (x % 40) / 4 + ((y / 8) % 2) * 6) as u8
            } else {
                225
            }
        });
        let s = DevelopSettings::default();
        let r = auto_repair(&img, &SourceInfo::default(), &s);
        assert!(r.report.noise.score < 0.15, "{:?}", r.report.noise);
        let d = r
            .report
            .defects
            .iter()
            .find(|d| d.kind == DefectKind::DarkAreas)
            .expect("repaired");
        assert!(d.adjust.exposure > 0.8, "{:?}", d.adjust);
        assert_eq!(d.adjust.noise, 0.0, "clean shadows need no noise reduction");
        assert!(
            d.after.median > d.before.median + 15.0,
            "{:?} → {:?}",
            d.before,
            d.after
        );
        // the stored mask, rendered in the real pipeline, covers the subject and not the sky
        let mut t = s.clone();
        t.masks = r.masks.clone();
        let id = r
            .masks
            .iter()
            .find(|m| m.name.contains("Dark"))
            .expect("mask")
            .id as u16;
        let mut req = RenderRequest::fit(320, 240);
        req.overlay = Overlay::Mask {
            id,
            view: MaskView::WhiteOnBlack,
            color: [255, 255, 255],
            opacity: 100,
        };
        let a = crate::render(&img, &SourceInfo::default(), &t, &req).image;
        assert!(a.data[200 * a.width + 160][0] > 140, "subject selected");
        assert!(a.data[20 * a.width + 20][0] < 20, "sky not selected");
    }

    #[test]
    fn noisy_shadows_are_lifted_less_and_cleaned() {
        // the same backlit subject, its shadows full of pixel noise
        let img = src(320, 240, |x, y| {
            if (90..230).contains(&x) && y > 80 {
                (32 + texture(x, y) * 3) as u8
            } else {
                225
            }
        });
        let r = auto_repair(&img, &SourceInfo::default(), &DevelopSettings::default());
        assert!(r.report.noise.score > 0.5, "{:?}", r.report.noise);
        let d = r
            .report
            .defects
            .iter()
            .find(|d| d.kind == DefectKind::DarkAreas)
            .expect("repaired");
        assert!(d.adjust.exposure <= 0.7, "{:?}", d.adjust);
        assert!(d.adjust.noise >= 30.0, "{:?}", d.adjust);
        assert!(d.notes.contains(&"lift limited by shadow noise"));
    }

    #[test]
    fn masks_land_in_place_on_a_rotated_photo() {
        use lightcraft_geom::Orientation;
        // dark block on the left of the source
        let img = src(320, 240, |x, y| {
            if x < 130 && y > 30 {
                (30 + texture(x, y) * 3) as u8
            } else {
                220
            }
        });
        let mut s = DevelopSettings::default();
        s.orientation = Orientation::Rotate90;
        let r = auto_repair(&img, &SourceInfo::default(), &s);
        let id = r
            .masks
            .iter()
            .find(|m| m.name.contains("Dark"))
            .expect("mask")
            .id as u16;
        let mut t = s.clone();
        t.masks = r.masks.clone();
        let plain = crate::render(
            &img,
            &SourceInfo::default(),
            &t,
            &RenderRequest::fit(320, 320),
        )
        .image;
        let mut req = RenderRequest::fit(320, 320);
        req.overlay = Overlay::Mask {
            id,
            view: MaskView::WhiteOnBlack,
            color: [255, 255, 255],
            opacity: 100,
        };
        let a = crate::render(&img, &SourceInfo::default(), &t, &req).image;
        // every strongly selected pixel is a dark one in the rotated render
        let (mut sel, mut wrong) = (0, 0);
        for (m, p) in a.data.iter().zip(&plain.data) {
            if m[0] > 200 {
                sel += 1;
                if p[1] > 170 {
                    wrong += 1;
                }
            }
        }
        assert!(
            sel > 500 && wrong * 20 < sel,
            "selected {sel}, on bright pixels {wrong}"
        );
    }

    #[test]
    fn running_again_replaces_earlier_repairs() {
        let img = src(320, 240, |x, y| {
            if (90..230).contains(&x) && y > 80 {
                (32 + texture(x, y) * 3) as u8
            } else {
                225
            }
        });
        let mut s = DevelopSettings::default();
        let first = auto_repair(&img, &SourceInfo::default(), &s);
        assert!(!first.masks.is_empty());
        s.masks = first.masks.clone();
        let again = auto_repair(&img, &SourceInfo::default(), &s);
        assert_eq!(again.report.replaced, first.masks.len());
        assert_eq!(
            again.masks.iter().map(|m| m.id).collect::<Vec<_>>(),
            first.masks.iter().map(|m| m.id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_well_exposed_photo_gets_no_repairs() {
        let img = src(320, 240, |x, y| {
            (110 + texture(x, y) * 6 + (x as i32 / 4)) as u8
        });
        let r = auto_repair(&img, &SourceInfo::default(), &DevelopSettings::default());
        assert!(
            r.masks.is_empty(),
            "{:?}",
            r.report.defects.iter().map(|d| d.kind).collect::<Vec<_>>()
        );
    }
}
