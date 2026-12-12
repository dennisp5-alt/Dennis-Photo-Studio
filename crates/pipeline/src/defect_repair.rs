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
//! - **Blue shade** (v0.6.33-beta.3): a local colour cast — an area in open shade on a sunny
//!   day whose greys are clearly blue against the sunlit rest. It must be at least ~0.7 stop
//!   darker than the sun (different light), hold many colours (shade falls on everything; a
//!   painted teal shutter is one colour) and be blue outright, not just less warm than a
//!   beige wall. Only near-neutral pixels are read, so skies, water and coloured things are
//!   not casts. Warm light (lamps, golden hour) is left as mood. Repaired with local Temp,
//!   most of the way (a little of the shade's coolness is kept).
//! - **Haze** (v0.6.33-beta.3): distant parts with a raised, veiled black level while the
//!   foreground is clear (Smart Auto's Dehaze already handles haze over the whole photo).
//!   Repaired with local Dehaze until the area's blacks come most of the way down to the
//!   foreground's. Smooth sky is never treated as haze.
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
const EDGE: usize = 288;
/// Side of the stored defect segmentations.
const SEG_SIDE: usize = 160;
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
    /// A part of the photo in open shade, bluer than the sunlit rest.
    CoolCast,
    /// Distant parts veiled by haze while the foreground is clear.
    Haze,
    /// People in front of a bright light (sky, window), left in shadow (needs the scene map).
    BacklitPeople,
}

impl DefectKind {
    pub fn label(self) -> &'static str {
        match self {
            DefectKind::BlownHighlights => "Blown highlights",
            DefectKind::DarkAreas => "Dark areas",
            DefectKind::NoisyShadows => "Noisy shadows",
            DefectKind::CoolCast => "Blue shade",
            DefectKind::Haze => "Haze",
            DefectKind::BacklitPeople => "Backlit people",
        }
    }
}

/// Shadow noise of the photograph, in display code values (0..255).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct NoiseEstimate {
    /// Luminance noise of the cleanest shadow tiles (15th percentile, σ in levels).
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
    /// Whether the scene model's map was used.
    pub scene: bool,
    /// The light of the photograph as shot (v0.6.34): night keeps its dark.
    pub light: crate::light_level::Light,
}

pub struct AutoRepair {
    pub report: AutoRepairReport,
    /// The repair masks, ids from `first_id` on.
    pub masks: Vec<Mask>,
}

// ---------------------------------------------------------------------------------------------
// Scene map (v0.6.33-beta.6)

/// What a part of the photo is, from the app's on-device scene model (SegFormer-B0 trained on
/// ADE20K's 150 classes), grouped the way Auto Repair needs it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    #[default]
    Other,
    Sky,
    Person,
    Vegetation,
    Building,
    Ground,
    Water,
    /// Mountains, hills, rock: what distance haze lies over.
    Terrain,
}

impl Group {
    /// The group of an ADE20K class id (zero-based, as the model outputs it).
    pub fn of_ade(class: u8) -> Group {
        match class {
            2 => Group::Sky,
            12 => Group::Person,
            4 | 9 | 17 | 29 | 66 | 72 => Group::Vegetation,
            0 | 1 | 8 | 14 | 25 | 32 | 38 | 48 | 79 | 84 => Group::Building,
            3 | 6 | 11 | 13 | 46 | 52 | 53 | 54 | 59 | 91 | 94 | 121 => Group::Ground,
            21 | 26 | 60 | 104 | 109 | 113 | 128 => Group::Water,
            16 | 34 | 68 => Group::Terrain,
            _ => Group::Other,
        }
    }
}

/// The scene model's labels: `side × side` ADE20K class ids over the uncropped, oriented photo
/// stretched to a square (the same frame stored segmentations use).
#[derive(Clone, Debug, PartialEq)]
pub struct SceneMap {
    pub side: usize,
    pub labels: Vec<u8>,
}

impl SceneMap {
    pub fn new(side: usize, labels: Vec<u8>) -> Option<SceneMap> {
        (side >= 8 && side <= 1024 && labels.len() == side * side)
            .then_some(SceneMap { side, labels })
    }

    /// The group at normalized oriented coordinates (0..1); outside the photo is `Other`.
    pub fn at(&self, u: f64, v: f64) -> Group {
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return Group::Other;
        }
        let (x, y) = (
            (u * self.side as f64) as usize,
            (v * self.side as f64) as usize,
        );
        Group::of_ade(self.labels[y.min(self.side - 1) * self.side + x.min(self.side - 1)])
    }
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
const NOISE_MAX_TILES: usize = 3000;

/// Shadow noise of `src` (linear, preferably the full preview: a thumbnail averages the
/// noise away). Immerkær's fast estimate per tile, on display-encoded luminance and colour
/// differences, over tiles whose level is a shadow (14..100); the 30th percentile keeps
/// texture (leaves, fabric) from counting as noise.
pub fn estimate_noise(src: &Rgb32f) -> NoiseEstimate {
    estimate_noise_where(src, &|_, _| true)
}

/// [`estimate_noise`] over the tiles whose centre (normalized 0..1 source coordinates) passes
/// `measure`. Fine texture — grass, leaves, gravel — reads like noise to the estimator, so with
/// the scene map foliage is left out of the measurement; real sensor noise shows just as well
/// in the sky, walls and roads around it.
pub fn estimate_noise_where(src: &Rgb32f, measure: &dyn Fn(f64, f64) -> bool) -> NoiseEstimate {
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
            if !measure(
                (x0 + n / 2) as f64 / w as f64,
                (y0 + n / 2) as f64 / h as f64,
            ) {
                continue;
            }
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
    // Noise is a floor under every tile; texture (fur, roofs, fences) only lifts some. So read
    // the quiet end of the tiles, not the middle.
    let luma = quantile_f32(&sl, 0.15);
    let chroma = quantile_f32(&sc, 0.15);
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
    img: Vec<[u8; 4]>,
    l: Vec<f32>,
    /// How light a pixel looks: luma, or most of its brightest channel for strong colours
    /// (a saturated red hat has a low luma but is not dark).
    v: Vec<f32>,
    /// Skin-coloured blobs (any depth of skin; some wood, brick and sand too).
    skin: Vec<bool>,
    maxc: Vec<u8>,
    /// What each pixel is (all `Other` without a scene map).
    group: Vec<Group>,
    has_scene: bool,
    p90: f32,
    median: f32,
    /// The photograph as shot is night or low-key (v0.6.34): its dark is never "repaired",
    /// however bright the edit before Auto Repair has made it.
    night: bool,
}

impl Frame8 {
    fn new(img: &[[u8; 4]], w: usize, h: usize, scene: Option<&[Group]>) -> Frame8 {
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
                // broad enough for pale, freckled and deep skin alike
                if !(r > g && g > b && r - g >= 8.0 && r - b >= 20.0 && (20.0..=240.0).contains(&y))
                {
                    return false;
                }
                let hue = 60.0 * (g - b) / (r - b);
                let sat = (r - b) / r;
                (6.0..=45.0).contains(&hue) && (0.14..=0.70).contains(&sat)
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
            img: img.to_vec(),
            group: scene
                .filter(|g| g.len() == w * h)
                .map_or_else(|| vec![Group::Other; w * h], |g| g.to_vec()),
            has_scene: scene.is_some_and(|g| g.len() == w * h),
            p90: q(0.90),
            median: q(0.50),
            night: false,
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
    if f.night {
        out.kept.push("night or low-key as shot: dark areas kept");
        return;
    }
    if f.median < 50.0 && f.p90 < 140.0 {
        out.kept.push("low-key or night photo: dark areas kept");
        return;
    }
    if f.p90 < 150.0 {
        return;
    }
    // Night with a lit foreground (flash, a street lamp on the grass): the top of the frame
    // holds no light at all — black sky between dark trees. The dark is the night itself.
    let band: Vec<f32> = f.v[..f.w * (f.h / 10).max(1)].to_vec();
    let black = band.iter().filter(|&&v| v < 12.0).count() as f64 / band.len() as f64;
    if black >= 0.18 && quantile_f32(&band, 0.95) < 80.0 {
        out.kept.push("low-key or night photo: dark areas kept");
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
    // With the scene map, sky and water (dark by nature) are never dark areas, and people (with
    // a margin for hair and hands the coarse map misses) are handled by their own repair.
    let people_near: Vec<f32> = if f.has_scene {
        let p: Vec<f32> = f
            .group
            .iter()
            .map(|g| if *g == Group::Person { 1.0 } else { 0.0 })
            .collect();
        blur(&plane_from(f.w, f.h, p), 0.02 * f.long())
            .data
            .iter()
            .map(|a| (a * 8.0).min(1.0))
            .collect()
    } else {
        vec![0.0; n]
    };
    let on: Vec<bool> = (0..n)
        .map(|i| {
            local.data[i] < 62.0
                && f.v[i] < 95.0
                && !matches!(f.group[i], Group::Sky | Group::Water)
                && people_near[i] < 0.5
        })
        .collect();
    let mut core = vec![0f32; n];
    let (mut area, mut silhouettes, mut lit, mut skin_kept, mut sky_kept, mut darkness) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0.0f64);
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
        let foot = blur(&plane_from(f.w, f.h, own.clone()), 0.02 * f.long());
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
        // Hair, a dark jumper or a beard right next to a face belongs to the person too:
        // look around the area as well as inside it.
        let near = blur(&plane_from(f.w, f.h, own), 0.04 * f.long());
        let (mut around, mut skin_around) = (0usize, 0usize);
        for i in 0..n {
            if near.data[i] > 0.15 {
                around += 1;
                skin_around += f.skin[i] as usize;
            }
        }
        let skin_near = skin_around as f64 / around.max(1) as f64;
        // a face or arms touching a big dark area (a night sky behind people, a black shirt)
        // count however small a share of that area they are
        let skin_touch = skin_around as f64 / n as f64;
        // where the area sits and how many colours it holds
        let (mut su, mut sv, mut su2, mut sv2, mut np) = (0f64, 0f64, 0f64, 0f64, 0f64);
        let (mut top, mut touches_top) = (0usize, false);
        for &i in &comp {
            if i / f.w < f.h * 45 / 100 {
                top += 1;
            }
            touches_top |= i / f.w == 0;
            if f.v[i] >= 20.0 {
                let (u, v) = lean(&f.img[i]);
                let (u, v) = (u as f64, v as f64);
                su += u;
                sv += v;
                su2 += u * u;
                sv2 += v * v;
                np += 1.0;
            }
        }
        let variety = if np > 0.0 {
            ((su2 / np - (su / np).powi(2)).max(0.0) + (sv2 / np - (sv / np).powi(2)).max(0.0))
                .sqrt()
        } else {
            0.0
        };
        // A dark sky (night, a storm) fills the top of the frame and is smooth. It is the
        // mood of the photo, not a missing exposure.
        if touches_top && top as f64 >= 0.6 * comp.len() as f64 && t < 2.0 {
            sky_kept += 1;
            continue;
        }
        // One dark material — a roof, hair, a black shirt, a tree trunk, a storm cloud — is
        // that thing's own colour. A foreground in shadow holds many (grass, path, walls,
        // bushes, people's clothes).
        if variety < 0.15 {
            lit += 1;
            continue;
        }
        // (with the scene map people are already out of the area, and the colour guess,
        // which also fires on wood and earth, is not needed)
        if !f.has_scene && (skin_share >= 0.10 || skin_near >= 0.05 || skin_touch >= 0.01) {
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
            .push("dark things that are their own colour (well lit, or one dark material): kept");
    }
    if sky_kept > 0 {
        out.kept.push("dark sky (night or storm): kept");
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
            let a = (grown.data[i] * 1.6).min(1.0)
                * (1.0 - smooth(110.0, 185.0, f.l[i]))
                * (1.0 - people_near[i]);
            // a Select Subject mask: the subject gets the full repair, the rest a lighter one
            match subject {
                Some(s) => a * (0.2 + 0.8 * s[i]),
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

/// Backlit people (scene map only): a person much darker than a background that is a light
/// source — a bright sky or window near clipping around them. The decision rests on the light
/// behind them, never on skin colour, and the repair lifts each whole person evenly, so every
/// skin tone is treated the same. A person in front of a pale wall or in a night scene is left.
fn detect_backlit_people(f: &Frame8, out: &mut Detection) {
    if !f.has_scene {
        return;
    }
    let n = f.l.len();
    let person: Vec<bool> = f.group.iter().map(|g| *g == Group::Person).collect();
    if (person.iter().filter(|&&b| b).count() as f64) < 0.03 * n as f64 {
        return;
    }
    let lin = |v: f32| srgb_to_linear(v as f64).max(1e-5);
    let mut keep = vec![0f32; n];
    let (mut kept, mut not_backlit, mut stops_sum) = (0usize, 0usize, 0.0f64);
    for comp in components(&person, f.w, f.h) {
        if (comp.len() as f64) < 0.01 * n as f64 {
            continue;
        }
        let mut own = vec![0f32; n];
        for &i in &comp {
            own[i] = 1.0;
        }
        let near = blur(&plane_from(f.w, f.h, own), 0.06 * f.long());
        let ring: Vec<f32> = (0..n)
            .filter(|&i| !person[i] && near.data[i] > 0.05)
            .map(|i| f.v[i])
            .collect();
        if ring.len() < 50 {
            continue;
        }
        let bright = ring.iter().filter(|&&v| v >= 235.0).count() as f64 / ring.len() as f64;
        let ring_med = quantile_f32(&ring, 0.5);
        let pv: Vec<f32> = comp.iter().map(|&i| f.v[i]).collect();
        let person_med = quantile_f32(&pv, 0.5);
        let stops = (lin(ring_med) / lin(person_med)).log2();
        if stops < 1.5 {
            continue;
        }
        if bright < 0.25 {
            not_backlit += 1;
            continue;
        }
        kept += comp.len();
        stops_sum += stops * comp.len() as f64;
        for &i in &comp {
            keep[i] = 1.0;
        }
    }
    if not_backlit > 0 && kept == 0 {
        out.kept
            .push("people darker than a background that is not a light source: kept");
    }
    if kept == 0 {
        return;
    }
    // the whole person, softly edged, with rim light and bright clothing protected
    let soft = blur(&plane_from(f.w, f.h, keep), 1.5);
    let alpha: Vec<f32> = soft
        .data
        .iter()
        .zip(&f.l)
        .map(|(a, &l)| (a * 1.3).min(1.0) * (1.0 - smooth(200.0, 240.0, l)))
        .collect();
    let severity = (stops_sum / kept as f64 / 3.0).min(1.0);
    out.found.push(Found {
        kind: DefectKind::BacklitPeople,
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
    if !lifted || noise.score < 0.30 {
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

/// Tiles per long edge for the colour-cast and haze maps.
const TILES: usize = 24;

struct Grid {
    tw: usize,
    th: usize,
    /// Tile side in pixels (tiles cover the frame; edge tiles are smaller).
    step: usize,
}

impl Grid {
    fn new(f: &Frame8) -> Grid {
        let step = (f.w.max(f.h) as f32 / TILES as f32).ceil().max(4.0) as usize;
        Grid {
            tw: f.w.div_ceil(step),
            th: f.h.div_ceil(step),
            step,
        }
    }

    fn pixels(&self, f: &Frame8, t: usize) -> impl Iterator<Item = usize> + '_ {
        let (tx, ty) = (t % self.tw, t / self.tw);
        let (x0, y0) = (tx * self.step, ty * self.step);
        let (x1, y1) = ((x0 + self.step).min(f.w), (y0 + self.step).min(f.h));
        let w = f.w;
        (y0..y1).flat_map(move |y| (x0..x1).map(move |x| y * w + x))
    }

    /// Tiles marked `on` as a soft per-pixel map (bilinear between tile centres), blurred.
    fn map(&self, f: &Frame8, on: &[bool], sigma: f32) -> Vec<f32> {
        let mut out = vec![0f32; f.w * f.h];
        let at = |x: isize, y: isize| -> f32 {
            let x = x.clamp(0, self.tw as isize - 1) as usize;
            let y = y.clamp(0, self.th as isize - 1) as usize;
            if on[y * self.tw + x] { 1.0 } else { 0.0 }
        };
        for y in 0..f.h {
            for x in 0..f.w {
                let gx = (x as f32 + 0.5) / self.step as f32 - 0.5;
                let gy = (y as f32 + 0.5) / self.step as f32 - 0.5;
                let (x0, y0) = (gx.floor() as isize, gy.floor() as isize);
                let (tx, ty) = (gx - x0 as f32, gy - y0 as f32);
                out[y * f.w + x] = (at(x0, y0) * (1.0 - tx) + at(x0 + 1, y0) * tx) * (1.0 - ty)
                    + (at(x0, y0 + 1) * (1.0 - tx) + at(x0 + 1, y0 + 1) * tx) * ty;
            }
        }
        blur(&plane_from(f.w, f.h, out), sigma).data
    }

    /// 4-connected groups of tiles marked `on`.
    fn groups(&self, on: &[bool]) -> Vec<Vec<usize>> {
        let mut seen = vec![false; on.len()];
        let mut out = Vec::new();
        for start in 0..on.len() {
            if !on[start] || seen[start] {
                continue;
            }
            let mut g = Vec::new();
            let mut stack = vec![start];
            seen[start] = true;
            while let Some(t) = stack.pop() {
                g.push(t);
                let (x, y) = (t % self.tw, t / self.tw);
                let mut push = |nx: usize, ny: usize| {
                    let j = ny * self.tw + nx;
                    if on[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                };
                if x > 0 {
                    push(x - 1, y);
                }
                if x + 1 < self.tw {
                    push(x + 1, y);
                }
                if y > 0 {
                    push(x, y - 1);
                }
                if y + 1 < self.th {
                    push(x, y + 1);
                }
            }
            out.push(g);
        }
        out
    }
}

/// A pixel that should be grey (or near it) under good white balance: mid-level, low
/// saturation, not skin, not a pale bright sky. Only these show a cast.
pub(crate) fn neutral_candidate(p: &[u8; 4]) -> bool {
    let (r, g, b) = (p[0] as f32, p[1] as f32, p[2] as f32);
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    (22.0..=190.0).contains(&y) && mx > 0.0 && (mx - mn) / mx < 0.40
}

/// Where a grey pixel's colour leans: (warm − cool, green − magenta), in log ratios
/// (0.1 ≈ 10 %).
#[inline]
pub(crate) fn lean(p: &[u8; 4]) -> (f32, f32) {
    let (r, g, b) = (
        (p[0] as f32 + 4.0).ln(),
        (p[1] as f32 + 4.0).ln(),
        (p[2] as f32 + 4.0).ln(),
    );
    (r - b, g - 0.5 * (r + b))
}

/// The mean lean of the near-grey pixels of `img` weighted by `w` (and their weight).
pub(crate) fn cast_of(img: &[[u8; 4]], w: &[f64], cand: &[bool]) -> (f64, f64, f64) {
    let (mut su, mut sv, mut sw) = (0.0, 0.0, 0.0);
    for ((p, &wt), &c) in img.iter().zip(w).zip(cand) {
        if c && wt > 0.0 {
            let (u, v) = lean(p);
            su += wt * u as f64;
            sv += wt * v as f64;
            sw += wt;
        }
    }
    if sw <= 0.0 {
        (0.0, 0.0, 0.0)
    } else {
        (su / sw, sv / sw, sw)
    }
}

/// Local colour casts: tiles whose near-grey pixels lean the same way, clearly more than the
/// photo as a whole, in a group of at least 6 % of the frame.
fn detect_casts(f: &Frame8, img: &[[u8; 4]], out: &mut Detection) {
    if f.night {
        return; // shade is a daylight thing: at night the colour of the dark is the light
    }
    let g = Grid::new(f);
    let nt = g.tw * g.th;
    let mut lean_t = vec![None; nt];
    let mut level = vec![0f64; nt];
    let mut all = Vec::new();
    for (t, slot) in lean_t.iter_mut().enumerate() {
        let (mut su, mut sv, mut n, mut tot) = (0f32, 0f32, 0usize, 0usize);
        for i in g.pixels(f, t) {
            tot += 1;
            level[t] += srgb_to_linear(f.l[i] as f64);
            if neutral_candidate(&img[i]) && !f.skin[i] {
                let (u, v) = lean(&img[i]);
                su += u;
                sv += v;
                n += 1;
            }
        }
        level[t] /= tot.max(1) as f64;
        // sky and water are blue by nature, never shade
        let skywater = g
            .pixels(f, t)
            .filter(|&i| matches!(f.group[i], Group::Sky | Group::Water))
            .count();
        if f.has_scene && skywater * 2 > tot {
            continue;
        }
        if tot > 0 && n * 4 >= tot {
            let l = (su / n as f32, sv / n as f32);
            *slot = Some(l);
            all.push(l);
        }
    }
    if all.len() < nt / 4 {
        return;
    }
    // The reference: true grey when a good part of the photo's greys already are grey (the
    // white balance is right there, so leaning areas are the casts); otherwise what most of its
    // greys do (a deliberately warm or cool photo keeps its mood).
    let near_grey = all
        .iter()
        .filter(|l| l.0.abs() < 0.06 && l.1.abs() < 0.05)
        .count();
    let (ref_u, ref_v) = if near_grey as f64 >= 0.3 * all.len() as f64 {
        (0.0, 0.0)
    } else {
        (
            quantile_f32(&all.iter().map(|l| l.0).collect::<Vec<_>>(), 0.5),
            quantile_f32(&all.iter().map(|l| l.1).collect::<Vec<_>>(), 0.5),
        )
    };
    let class = |l: (f32, f32)| -> Option<DefectKind> {
        let (du, dv) = (l.0 - ref_u, l.1 - ref_v);
        // green/magenta leans are left alone: from pixels they are mostly foliage bounce or
        // painted surfaces, and a phone's white balance already handles fluorescent light
        // Only the blue of open shade is treated as a defect. Warm light (lamps, golden hour)
        // is nearly always wanted mood, and a warm-looking area is far more often brown
        // things (wood, rock, earth) than a cast. Teal and cyan things lean green as well as
        // blue, so the lean has to be almost purely blue.
        (du <= -0.12 && du.abs() >= 2.5 * dv.abs()).then_some(DefectKind::CoolCast)
    };
    // the level of the light the reference greys sit in
    let ref_tiles: Vec<f32> = (0..nt)
        .filter(|&t| lean_t[t].is_some_and(|l| class(l).is_none()))
        .map(|t| level[t] as f32)
        .collect();
    let ref_level = quantile_f32(&ref_tiles, 0.5) as f64;
    let mut painted = false;
    for kind in [DefectKind::CoolCast] {
        let mut on: Vec<bool> = lean_t
            .iter()
            .map(|l| l.and_then(class) == Some(kind))
            .collect();
        // tiles with too little grey to read (a red flower, a green bush) belong to the area
        // around them when it is in the same light
        let seed = on.clone();
        for t in 0..nt {
            if lean_t[t].is_some() {
                continue;
            }
            let (x, y) = (t % g.tw, t / g.tw);
            let mut n = 0;
            if x > 0 && seed[t - 1] {
                n += 1;
            }
            if x + 1 < g.tw && seed[t + 1] {
                n += 1;
            }
            if y > 0 && seed[t - g.tw] {
                n += 1;
            }
            if y + 1 < g.th && seed[t + g.tw] {
                n += 1;
            }
            on[t] = n >= 2;
        }
        let mut keep = vec![false; nt];
        let mut strength = 0.0f64;
        let mut tiles = 0usize;
        for grp in g.groups(&on) {
            if (grp.len() as f64) < 0.08 * nt as f64 {
                continue;
            }
            // A cast comes with different light: shade is darker than sun, a lamp-lit corner
            // brighter or darker than the window-lit room. An area as bright as the rest that
            // simply leans blue or beige is most likely painted that colour.
            let glevel = grp.iter().map(|&t| level[t]).sum::<f64>() / grp.len() as f64;
            let stops = (glevel.max(1e-6) / ref_level.max(1e-6)).log2();
            // Open shade is at least ~0.7 stop darker than the sunlit rest. Sky (blue and
            // bright) and pale painted walls (same light) are not.
            let light_changes = stops <= -0.7;
            // Shade falls over whatever is there (wall, plants, path, a white chair), so the
            // area holds many colours, all pushed blue. One painted thing in the shadows (teal
            // shutters, a blue door) is a single colour.
            let (mut su, mut sv, mut su2, mut sv2, mut np) = (0f64, 0f64, 0f64, 0f64, 0f64);
            for &t in &grp {
                for i in g.pixels(f, t) {
                    if (15.0..=235.0).contains(&f.l[i]) {
                        let (u, v) = lean(&img[i]);
                        let (u, v) = (u as f64, v as f64);
                        su += u;
                        sv += v;
                        su2 += u * u;
                        sv2 += v * v;
                        np += 1.0;
                    }
                }
            }
            let variety = if np > 0.0 {
                ((su2 / np - (su / np).powi(2)).max(0.0) + (sv2 / np - (sv / np).powi(2)).max(0.0))
                    .sqrt()
            } else {
                0.0
            };
            // and the area really is blue, not just less warm than a beige wall next to it
            let lean_tiles: Vec<f32> = grp.iter().filter_map(|&t| lean_t[t].map(|l| l.0)).collect();
            let blue = !lean_tiles.is_empty()
                && lean_tiles.iter().sum::<f32>() / (lean_tiles.len() as f32) <= -0.05;
            // Shade is still daylight: an area this dark (night sky, the inside of a tree) has
            // too little light for its colour to mean anything. And a smooth area across the
            // top of the frame is sky, not shade.
            let gl: Vec<f32> = grp
                .iter()
                .flat_map(|&t| g.pixels(f, t))
                .map(|i| f.l[i])
                .collect();
            let lit_enough = quantile_f32(&gl, 0.5) >= 45.0;
            let top_rows = grp.iter().filter(|&&t| t / g.tw < g.th * 45 / 100).count();
            let skyish = grp.iter().any(|&t| t / g.tw == 0) && top_rows * 10 >= grp.len() * 6;
            if ref_tiles.len() < 4
                || !light_changes
                || variety < 0.12
                || !blue
                || !lit_enough
                || skyish
            {
                painted = true;
                continue;
            }
            for &t in &grp {
                keep[t] = true;
                let l = lean_t[t].unwrap_or_default();
                strength += ((l.0 - ref_u).powi(2) + (l.1 - ref_v).powi(2)).sqrt() as f64;
                tiles += 1;
            }
        }
        // a cast over most of the photo is the white balance's job, not a local repair
        if tiles == 0 || tiles as f64 > 0.6 * nt as f64 {
            continue;
        }
        let map = g.map(f, &keep, 0.03 * f.long());
        // speculars and deep blacks carry no colour worth moving
        let alpha: Vec<f32> = map
            .iter()
            .zip(&f.l)
            .map(|(m, &l)| {
                (m * 1.4).min(1.0) * smooth(6.0, 18.0, l) * (1.0 - smooth(225.0, 250.0, l))
            })
            .collect();
        let severity = (strength / tiles as f64 / 0.25).min(1.0);
        out.found.push(Found {
            kind,
            alpha,
            severity,
        });
    }
    if painted {
        out.kept
            .push("colour leaning areas in the same light (likely their own colour): kept");
    }
}

/// Haze: tiles with structure whose blacks are lifted and contrast flattened (a veil), clearly
/// more than the clear parts of the photo; smooth sky is not haze.
fn detect_haze(f: &Frame8, img: &[[u8; 4]], out: &mut Detection) {
    let g = Grid::new(f);
    let nt = g.tw * g.th;
    let mut dark = vec![0f32; nt];
    let mut mean_l = vec![0f32; nt];
    let mut hazy = vec![false; nt];
    let mut sky = vec![false; nt];
    let mut clear = Vec::new();
    let mut clear_y = Vec::new();
    let lp = plane_from(f.w, f.h, f.l.clone());
    let soft = blur(&lp, 1.0);
    for t in 0..nt {
        let mut fine = 0f32;
        let mut mins = Vec::new();
        let mut ls = Vec::new();
        let mut sat = 0f32;
        for i in g.pixels(f, t) {
            let p = img[i];
            let (mx, mn) = (
                p[0].max(p[1]).max(p[2]) as f32,
                p[0].min(p[1]).min(p[2]) as f32,
            );
            mins.push(mn);
            ls.push(f.l[i]);
            sat += if mx > 0.0 { (mx - mn) / mx } else { 0.0 };
            fine += (f.l[i] - soft.data[i]).abs();
        }
        let sat = sat / ls.len().max(1) as f32;
        let fine = fine / ls.len().max(1) as f32;
        if ls.len() < 8 {
            continue;
        }
        let mean = ls.iter().sum::<f32>() / ls.len() as f32;
        mean_l[t] = mean;
        let sd = (ls.iter().map(|l| (l - mean).powi(2)).sum::<f32>() / ls.len() as f32).sqrt();
        let dc = quantile_f32(&mins, 0.05);
        let spread = quantile_f32(&ls, 0.95) - quantile_f32(&ls, 0.05);
        dark[t] = dc;
        // sky: from the scene map when there is one; otherwise smooth or very bright
        let (sky_px, land_px) =
            g.pixels(f, t)
                .fold((0usize, 0usize), |(s, l), i| match f.group[i] {
                    Group::Sky => (s + 1, l),
                    Group::Terrain | Group::Vegetation | Group::Building => (s, l + 1),
                    _ => (s, l),
                });
        let is_sky = if f.has_scene {
            sky_px * 10 >= ls.len() * 6
        } else {
            ((sd < 4.0 || (sd < 6.0 && fine < 1.0)) && mean > 90.0) || mean > 235.0
        };
        if is_sky {
            sky[t] = true;
            continue;
        }
        // haze lies over distant land (hills, trees, buildings), never over sky or water
        if f.has_scene && land_px * 2 < ls.len() {
            if dc < 45.0 {
                clear.push(dc);
                clear_y.push((t / g.tw) as f32);
            }
            continue;
        }
        // A veil lifts the blacks, flattens contrast and washes colour out; there is still fine
        // structure under it (tree lines, ridges, buildings), which clouds mostly lack.
        if dc >= 60.0
            && spread < 80.0
            && fine >= 1.3
            && sat < 0.20
            && (60.0..=210.0).contains(&mean)
        {
            hazy[t] = true;
        } else if dc < 45.0 {
            clear.push(dc);
            clear_y.push((t / g.tw) as f32);
        }
    }
    // a veil over everything is Smart Auto's global Dehaze; here the foreground must be clear,
    // and there must be a sky for the distance to lie under
    let sky_tiles = sky.iter().filter(|&&b| b).count();
    if (clear.len() as f64) < 0.2 * nt as f64 || (sky_tiles as f64) < 0.05 * nt as f64 {
        return;
    }
    let clear_dc = quantile_f32(&clear, 0.5);
    let mut keep = vec![false; nt];
    let (mut tiles, mut veil) = (0usize, 0.0f64);
    for grp in g.groups(&hazy) {
        if (grp.len() as f64) < 0.05 * nt as f64 {
            continue;
        }
        let gdc = grp.iter().map(|&t| dark[t]).sum::<f32>() / grp.len() as f32;
        if gdc < clear_dc + 25.0 {
            continue;
        }
        // Haze is distance: the veiled part lies above the clear foreground and meets the sky
        // (or the top of the frame). A pale wall, a face or a misty foreground does not.
        let gy = grp.iter().map(|&t| (t / g.tw) as f32).sum::<f32>() / grp.len() as f32;
        let meets_sky = grp.iter().any(|&t| {
            let (x, y) = (t % g.tw, t / g.tw);
            (y > 0 && sky[t - g.tw]) || (x > 0 && sky[t - 1]) || (x + 1 < g.tw && sky[t + 1])
        });
        if gy >= quantile_f32(&clear_y, 0.5) || !meets_sky {
            continue;
        }
        // hazy land is darker than the sky it meets; clouds (also soft, pale and textured)
        // are as bright as their sky or brighter
        let mut sky_l = Vec::new();
        let mut grp_l = Vec::new();
        for &t in &grp {
            let (x, y) = (t % g.tw, t / g.tw);
            for n in [
                (y > 0).then(|| t - g.tw),
                (x > 0).then(|| t - 1),
                (x + 1 < g.tw).then(|| t + 1),
            ]
            .into_iter()
            .flatten()
            {
                if sky[n] {
                    sky_l.push(mean_l[n]);
                }
            }
            grp_l.push(mean_l[t]);
        }
        if grp_l.iter().sum::<f32>() / (grp_l.len() as f32) > quantile_f32(&sky_l, 0.5) - 10.0 {
            continue;
        }
        for &t in &grp {
            keep[t] = true;
        }
        tiles += grp.len();
        veil += grp.len() as f64 * (gdc - clear_dc) as f64;
    }
    if tiles == 0 || tiles as f64 > 0.7 * nt as f64 {
        return;
    }
    let map = g.map(f, &keep, 0.03 * f.long());
    let alpha: Vec<f32> = map
        .iter()
        .zip(&f.l)
        .map(|(m, &l)| (m * 1.4).min(1.0) * (1.0 - smooth(232.0, 250.0, l)))
        .collect();
    let severity = (veil / tiles as f64 / 80.0).min(1.0);
    out.found.push(Found {
        kind: DefectKind::Haze,
        alpha,
        severity,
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
    detect_with_scene(img, w, h, subject, noise, lifted, None)
}

/// [`detect`] with the scene model's groups for every pixel of the render, when available.
pub fn detect_with_scene(
    img: &[[u8; 4]],
    w: usize,
    h: usize,
    subject: Option<&[f32]>,
    noise: &NoiseEstimate,
    lifted: bool,
    scene: Option<&[Group]>,
) -> Detection {
    detect_with_light(img, w, h, subject, noise, lifted, scene, false)
}

/// [`detect_with_scene`] knowing whether the photograph *as shot* is night or low-key
/// ([`crate::light_level`]): then dark areas and blue shade are never repaired.
#[allow(clippy::too_many_arguments)]
pub fn detect_with_light(
    img: &[[u8; 4]],
    w: usize,
    h: usize,
    subject: Option<&[f32]>,
    noise: &NoiseEstimate,
    lifted: bool,
    scene: Option<&[Group]>,
    night: bool,
) -> Detection {
    let mut out = Detection::default();
    if w < 16 || h < 16 || img.len() != w * h {
        return out;
    }
    let mut f = Frame8::new(img, w, h, scene);
    f.night = night;
    detect_blown(&f, &mut out);
    detect_dark(&f, subject, &mut out);
    detect_backlit_people(&f, &mut out);
    let dark = out
        .found
        .iter()
        .find(|d| d.kind == DefectKind::DarkAreas)
        .map(|d| d.alpha.clone());
    detect_noisy_shadows(&f, noise, lifted, dark.as_deref(), &mut out);
    detect_casts(&f, img, &mut out);
    detect_haze(&f, img, &mut out);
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
    cap: f64,
    notes: &mut Vec<&'static str>,
) -> Option<LocalAdjustments> {
    let rest_median = rest.map_or(170.0, |r| r.median);
    let goal = (rest_median - 45.0).min(88.0).max(before.median + 10.0);
    if goal - before.median < 10.0 {
        return None;
    }
    let max_ev = cap * (1.0 - 0.5 * noise.score);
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
    if noise.score > 0.30 {
        let strength =
            (0.5 + 0.5 * (a.exposure / 1.0).min(1.0)).max(if a.shadows > 15.0 { 0.6 } else { 0.0 });
        a.noise = ((12.0 + 48.0 * noise.score) * strength).round();
        if a.noise > 0.0 {
            notes.push("reduced noise where lifted");
        }
    }
    Some(a)
}

/// Blue shade: local Temp until the area's greys lean at most 35 % as much as before against
/// the rest of the photo (a little of the shade's coolness stays).
fn tune_cast(
    lean_now: &dyn Fn(&LocalAdjustments) -> (f64, f64),
    reference: (f64, f64),
    notes: &mut Vec<&'static str>,
) -> Option<LocalAdjustments> {
    let start = lean_now(&LocalAdjustments::default());
    let du0 = start.0 - reference.0;
    let mut a = LocalAdjustments::default();
    if du0.abs() >= 0.05 {
        // warm area → cool it (negative Temp), and the reverse
        let sign = if du0 > 0.0 { -1.0 } else { 1.0 };
        let temp = |k: f64| LocalAdjustments {
            temp: (sign * 60.0 * k).round() + 0.0,
            ..a
        };
        let k =
            smallest_reaching(|k| (lean_now(&temp(k)).0 - reference.0).abs() <= 0.35 * du0.abs());
        a = temp(k);
    }
    if a.temp == 0.0 && a.tint == 0.0 {
        return None;
    }
    notes.push("warmed the blue shade toward the rest of the photo");
    Some(a)
}

/// Haze: local Dehaze until the area's blacks come at least half way down to the clear parts'
/// blacks, without darkening the area by more than 25 levels.
fn tune_haze(
    measure: &dyn Fn(&LocalAdjustments) -> RegionStats,
    before: &RegionStats,
    rest: &RegionStats,
    notes: &mut Vec<&'static str>,
) -> Option<LocalAdjustments> {
    let goal = before.p10 - 0.5 * (before.p10 - rest.p10).max(0.0);
    if before.p10 - goal < 4.0 {
        return None;
    }
    let dh = |k: f64| LocalAdjustments {
        dehaze: (40.0 * k).round() + 0.0,
        ..Default::default()
    };
    let k = smallest_reaching(|k| measure(&dh(k)).p10 <= goal);
    let keep = largest_passing(|x| measure(&dh(k * x)).median >= before.median - 25.0);
    if keep < 1.0 {
        notes.push("held back to keep the area bright");
    }
    let a = dh(k * keep);
    if a.dehaze == 0.0 {
        return None;
    }
    notes.push("cleared the haze");
    Some(a)
}

/// Auto Repair for the photograph `src` (linear; the full preview is best: noise is measured on
/// it) as `s` edits it. Earlier repairs in `s` are ignored and replaced; the returned masks take
/// ids from the first id `s` has free once they are gone.
pub fn auto_repair(src: &Rgb32f, info: &SourceInfo, s: &DevelopSettings) -> AutoRepair {
    auto_repair_with_scene(src, info, s, None)
}

/// [`auto_repair`] knowing what is in the photo: the app's scene model labels (sky, people,
/// trees, buildings, ground, water, hills) take the place of guesses from colour and texture.
pub fn auto_repair_with_scene(
    src: &Rgb32f,
    info: &SourceInfo,
    s: &DevelopSettings,
    scene: Option<&SceneMap>,
) -> AutoRepair {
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
    report.noise = match scene {
        Some(map) => {
            let o = analysis.orientation;
            estimate_noise_where(src, &|u, v| {
                let (x, y) = o.map(u, v, 1.0, 1.0);
                map.at(x, y) != Group::Vegetation
            })
        }
        None => estimate_noise(src),
    };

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
    let groups: Option<Vec<Group>> = scene.map(|map| {
        let o2n = frame.out_to_norm(w, h);
        (0..w * h)
            .map(|i| {
                let n = o2n.apply(Point::new((i % w) as f64 + 0.5, (i / w) as f64 + 0.5));
                map.at(n.x, n.y)
            })
            .collect()
    });
    report.scene = groups.is_some();
    // Night or low-key as shot, read on the unedited photo: Smart Auto's global tone may
    // already have brightened it into something that looks like daylight here.
    let light = crate::light_level::classify(src, info, s);
    report.light = light.light;
    let found = detect_with_light(
        &base,
        w,
        h,
        subject.as_deref(),
        &report.noise,
        lifted,
        groups.as_deref(),
        light.night(),
    );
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
                DefectKind::BacklitPeople => {
                    // gently: a fill light, not a new exposure
                    let rest_w: Vec<f64> = alpha.iter().map(|a| 1.0 - a).collect();
                    let rest = (coverage < 0.97).then(|| region_stats(&before_img, &rest_w));
                    let a = tune_dark(
                        &measure,
                        &new_whites,
                        &before,
                        rest.as_ref(),
                        &report.noise,
                        0.7,
                        &mut notes,
                    );
                    a.map(|mut a| {
                        a.shadows = a.shadows.min(25.0);
                        a
                    })
                }
                DefectKind::DarkAreas => {
                    let rest_w: Vec<f64> = alpha.iter().map(|a| 1.0 - a).collect();
                    let rest = (coverage < 0.97).then(|| region_stats(&before_img, &rest_w));
                    tune_dark(
                        &measure,
                        &new_whites,
                        &before,
                        rest.as_ref(),
                        &report.noise,
                        1.1,
                        &mut notes,
                    )
                }
                DefectKind::CoolCast => {
                    let cand: Vec<bool> = before_img.iter().map(neutral_candidate).collect();
                    let rest_w: Vec<f64> = alpha.iter().map(|a| (1.0 - a).max(0.0)).collect();
                    let (ru, rv, rw) = cast_of(&before_img, &rest_w, &cand);
                    let core: Vec<f64> = alpha
                        .iter()
                        .map(|&a| if a > 0.5 { a } else { 0.0 })
                        .collect();
                    if rw <= 0.0 || cast_of(&before_img, &core, &cand).2 <= 0.0 {
                        None
                    } else {
                        let lean_now = |a: &LocalAdjustments| {
                            let (u, v, _) = cast_of(&render_with(a), &core, &cand);
                            (u, v)
                        };
                        tune_cast(&lean_now, (ru, rv), &mut notes)
                    }
                }
                DefectKind::Haze => {
                    let rest_w: Vec<f64> = alpha.iter().map(|a| (1.0 - a).max(0.0)).collect();
                    let rest = region_stats(&before_img, &rest_w);
                    tune_haze(&measure, &before, &rest, &mut notes)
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
                let v = (35 + texture(x, y) * 3) as f32;
                let m = mix(x, y);
                [(v * m[0]) as u8, (v * m[1]) as u8, (v * m[2]) as u8]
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
    /// Linear test source from sRGB levels; levels below 100 get the mix of colours a real
    /// shadowed foreground has (grass, earth, grey path).
    fn src(w: usize, h: usize, f: impl Fn(usize, usize) -> u8) -> Rgb32f {
        let lin = |x8: f32| {
            let x8 = (x8 / 255.0).clamp(0.0, 1.0);
            if x8 <= 0.04045 {
                x8 / 12.92
            } else {
                ((x8 + 0.055) / 1.055).powf(2.4)
            }
        };
        Rgb32f::from_fn(w, h, |x, y| {
            let v = f(x, y) as f32;
            let tint = if v < 100.0 {
                mix(x, y)
            } else {
                [1.0, 1.0, 1.0]
            };
            [lin(v * tint[0]), lin(v * tint[1]), lin(v * tint[2])]
        })
    }

    /// Per-channel factors for a varied shadowed scene.
    fn mix(x: usize, y: usize) -> [f32; 3] {
        match (x / 14 + y / 11) % 3 {
            0 => [0.75, 1.15, 0.7],
            1 => [0.85, 0.95, 1.25],
            _ => [1.0, 1.0, 1.05],
        }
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
    fn a_blue_shaded_area_is_a_cast_but_a_blue_sky_is_not() {
        let (w, h) = (224, 168);
        // grey wall in sun on the left, the same wall in open shade (blue) on the right
        // a scene of grey wall, red flowers and green leaves; the right half in open shade
        let scene = |x: usize, y: usize| -> [f32; 3] {
            let t = texture(x, y) as f32 * 2.0;
            match (x / 18 + y / 14) % 3 {
                0 => [150.0 + t, 150.0 + t, 150.0 + t],
                1 => [170.0 + t, 70.0 + t, 60.0 + t],
                _ => [80.0 + t, 140.0 + t, 70.0 + t],
            }
        };
        let shade = frame(w, h, |x, y| {
            let p = scene(x, y);
            if x < 112 {
                [p[0] as u8, p[1] as u8, p[2] as u8]
            } else {
                [
                    (p[0] * 0.55) as u8,
                    (p[1] * 0.62) as u8,
                    (p[2] * 0.78).min(255.0) as u8,
                ]
            }
        });
        let d = detect(&shade, w, h, None, &NoiseEstimate::default(), false);
        let c = d
            .found
            .iter()
            .find(|f| f.kind == DefectKind::CoolCast)
            .expect("cool cast found");
        assert!(c.alpha[80 * w + 190] > 0.7, "the shade");
        assert!(c.alpha[80 * w + 30] < 0.05, "the sunlit wall");
        // a saturated blue sky over grey ground: colour, not a cast
        let sky = frame(w, h, |x, y| {
            if y < 70 {
                [70, 140, 235]
            } else {
                let v = (120 + texture(x, y) * 2) as u8;
                [v, v, v]
            }
        });
        let d = detect(&sky, w, h, None, &NoiseEstimate::default(), false);
        assert!(d.found.iter().all(|f| f.kind != DefectKind::CoolCast));
        // a pale blue wall in the same light as the grey one: its own colour
        let painted = frame(w, h, |x, y| {
            let t = texture(x, y) * 2;
            if x < 140 {
                let v = (150 + t) as u8;
                [v, v, v]
            } else {
                [(138 + t) as u8, (148 + t) as u8, (172 + t) as u8]
            }
        });
        let d = detect(&painted, w, h, None, &NoiseEstimate::default(), false);
        assert!(d.found.iter().all(|f| f.kind != DefectKind::CoolCast));
        // the whole photo blue: white balance's job
        let all_blue = frame(w, h, |x, y| {
            let t = texture(x, y) * 2;
            [(88 + t) as u8, (100 + t) as u8, (128 + t) as u8]
        });
        let d = detect(&all_blue, w, h, None, &NoiseEstimate::default(), false);
        assert!(d.found.iter().all(|f| f.kind != DefectKind::CoolCast));
    }

    #[test]
    fn distant_haze_is_found_but_smooth_sky_and_clear_land_are_not() {
        let (w, h) = (224, 168);
        let img = frame(w, h, |x, y| {
            let t = texture(x, y);
            if y < 40 {
                [200, 215, 235] // smooth sky
            } else if y < 90 {
                // hazy distant hills: lifted blacks, flat contrast, some structure
                let v = (160 + t * 2) as i32;
                [(v - 8) as u8, v as u8, (v + 10) as u8]
            } else {
                // clear foreground: deep blacks and strong texture
                let v = (70 + t * 9) as i32;
                [(v + 10) as u8, (v + 20) as u8, (v - 10).max(0) as u8]
            }
        });
        let d = detect(&img, w, h, None, &NoiseEstimate::default(), false);
        let hz = d
            .found
            .iter()
            .find(|f| f.kind == DefectKind::Haze)
            .expect("haze found");
        assert!(hz.alpha[65 * w + 112] > 0.6, "the hills");
        assert!(hz.alpha[150 * w + 112] < 0.05, "the foreground");
        assert!(hz.alpha[8 * w + 112] < 0.3, "the sky");
    }

    #[test]
    fn haze_and_shade_repairs_move_the_right_sliders() {
        // shade: right half bluish greys
        let lin = |v: f32| {
            let x = v / 255.0;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        let shade = Rgb32f::from_fn(320, 240, |x, y| {
            let t = texture(x, y) as f32 * 2.0;
            let p = match (x / 26 + y / 20) % 3 {
                0 => [150.0 + t, 150.0 + t, 150.0 + t],
                1 => [170.0 + t, 70.0 + t, 60.0 + t],
                _ => [80.0 + t, 140.0 + t, 70.0 + t],
            };
            if x < 200 {
                [lin(p[0]), lin(p[1]), lin(p[2])]
            } else {
                [
                    lin(p[0] * 0.55),
                    lin(p[1] * 0.62),
                    lin((p[2] * 0.78).min(255.0)),
                ]
            }
        });
        let r = auto_repair(&shade, &SourceInfo::default(), &DevelopSettings::default());
        let c = r
            .report
            .defects
            .iter()
            .find(|d| d.kind == DefectKind::CoolCast)
            .expect("repaired");
        assert!(c.adjust.temp > 10.0, "warmed: {:?}", c.adjust);
        let haze = Rgb32f::from_fn(320, 240, |x, y| {
            let t = texture(x, y) as f32;
            if y < 55 {
                [lin(200.0), lin(215.0), lin(235.0)]
            } else if y < 130 {
                let v = 160.0 + t * 2.0;
                [lin(v - 8.0), lin(v), lin(v + 10.0)]
            } else {
                let v = 70.0 + t * 9.0;
                [lin(v + 10.0), lin(v + 20.0), lin((v - 10.0).max(0.0))]
            }
        });
        let r = auto_repair(&haze, &SourceInfo::default(), &DevelopSettings::default());
        let hz = r
            .report
            .defects
            .iter()
            .find(|d| d.kind == DefectKind::Haze)
            .expect("repaired");
        assert!(
            hz.adjust.dehaze > 5.0 && hz.after.p10 < hz.before.p10 - 3.0,
            "{:?} {:?} → {:?}",
            hz.adjust,
            hz.before,
            hz.after
        );
    }

    #[test]
    fn ade_classes_group_as_auto_repair_needs() {
        assert_eq!(Group::of_ade(2), Group::Sky);
        assert_eq!(Group::of_ade(12), Group::Person);
        assert_eq!(Group::of_ade(4), Group::Vegetation);
        assert_eq!(Group::of_ade(25), Group::Building);
        assert_eq!(Group::of_ade(6), Group::Ground);
        assert_eq!(Group::of_ade(26), Group::Water);
        assert_eq!(Group::of_ade(16), Group::Terrain);
        assert_eq!(Group::of_ade(126), Group::Other);
        let labels = (0..64)
            .map(|i| match (i % 8 >= 4, i / 8 >= 4) {
                (_, false) => 2,
                (false, true) => 12,
                (true, true) => 4,
            })
            .collect();
        let map = SceneMap::new(8, labels).unwrap();
        assert_eq!(map.at(0.2, 0.2), Group::Sky);
        assert_eq!(map.at(0.2, 0.8), Group::Person);
        assert_eq!(map.at(0.8, 0.8), Group::Vegetation);
        assert_eq!(map.at(1.2, 0.5), Group::Other);
        assert!(SceneMap::new(4, vec![0; 15]).is_none());
    }

    /// A person (any colouring) in the lower middle against `bg`; groups to match.
    fn person_scene(
        w: usize,
        h: usize,
        person: [u8; 3],
        bg: [u8; 3],
    ) -> (Vec<[u8; 4]>, Vec<Group>) {
        let inside = |x: usize, y: usize| (70..150).contains(&x) && y > 45;
        let img = frame(w, h, |x, y| {
            if inside(x, y) {
                let t = texture(x, y) * 2;
                [
                    (person[0] as i32 + t) as u8,
                    (person[1] as i32 + t) as u8,
                    (person[2] as i32 + t) as u8,
                ]
            } else {
                bg
            }
        });
        let groups = (0..w * h)
            .map(|i| {
                if inside(i % w, i / w) {
                    Group::Person
                } else {
                    Group::Sky
                }
            })
            .collect();
        (img, groups)
    }

    #[test]
    fn backlit_people_are_found_from_the_light_behind_them_not_their_skin() {
        let (w, h) = (224, 168);
        let n = NoiseEstimate::default();
        // in front of a blown-out sky: backlit, whatever their colouring
        for person in [[70, 52, 42], [40, 30, 26], [60, 58, 60]] {
            let (img, g) = person_scene(w, h, person, [246, 248, 252]);
            let d = detect_with_scene(&img, w, h, None, &n, false, Some(&g));
            let p = d
                .found
                .iter()
                .find(|f| f.kind == DefectKind::BacklitPeople)
                .expect("backlit");
            assert!(p.alpha[120 * w + 110] > 0.7);
            assert!(p.alpha[20 * w + 20] < 0.02, "the sky is untouched");
            assert!(
                d.found.iter().all(|f| f.kind != DefectKind::DarkAreas),
                "people are not a dark area"
            );
        }
        // the same people in front of a pale wall that is not a light: their own colouring
        for person in [[70, 52, 42], [40, 30, 26]] {
            let (img, mut g) = person_scene(w, h, person, [205, 208, 212]);
            for x in g.iter_mut() {
                if *x == Group::Sky {
                    *x = Group::Building;
                }
            }
            let d = detect_with_scene(&img, w, h, None, &n, false, Some(&g));
            assert!(
                d.found
                    .iter()
                    .all(|f| !matches!(f.kind, DefectKind::BacklitPeople | DefectKind::DarkAreas)),
                "{:?}",
                d.found.iter().map(|f| f.kind).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn with_the_scene_map_dark_sky_and_dark_water_are_never_lifted() {
        let (w, h) = (224, 168);
        // a bright band of land between a dark, textured sky (top) and dark water (bottom)
        let img = frame(w, h, |x, y| {
            let t = texture(x, y) * 3;
            let m = mix(x, y);
            if y < 60 || y > 110 {
                let v = (35 + t) as f32;
                [(v * m[0]) as u8, (v * m[1]) as u8, (v * m[2]) as u8]
            } else {
                [200, 205, 190]
            }
        });
        let g: Vec<Group> = (0..w * h)
            .map(|i| match i / w {
                y if y < 60 => Group::Sky,
                y if y > 110 => Group::Water,
                _ => Group::Vegetation,
            })
            .collect();
        let d = detect_with_scene(&img, w, h, None, &NoiseEstimate::default(), false, Some(&g));
        assert!(d.found.iter().all(|f| f.kind != DefectKind::DarkAreas));
        // without the map the same frame would be read from pixels alone
        let _ = detect(&img, w, h, None, &NoiseEstimate::default(), false);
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
