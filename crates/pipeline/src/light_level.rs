//! How much light the photograph was taken in, read from the photo as shot (LumaWorks
//! v0.6.34).
//!
//! Smart Auto's steps each used to judge "night" on the photo as the edit before them had
//! left it. The global tone brightened a night photo first, and Auto Repair then saw a
//! daylight-looking frame and lifted its dark areas again (the night driveway went from
//! +1.1 EV to +2.2 EV with a lilac sky). One reading, made on the unedited photo, now tells
//! every step what kind of light it is: night and low-key photos keep their dark, dim photos
//! (dusk, twilight: nothing in the frame near white) are lifted only gently.
use lightcraft_develop::DevelopSettings;
use lightcraft_raster::Rgb32f;
use serde::Serialize;

use crate::{RenderRequest, SourceInfo};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Light {
    /// Ordinary light: every step works as usual.
    #[default]
    Day,
    /// Dusk, twilight, a dim room: no tone near white. Lifted, but gently.
    Dim,
    /// Night or low-key: the dark is the picture. Little or no lift, no dark-area repairs.
    Night,
}

/// The reading and the numbers it rests on (8-bit luma of the as-shot render).
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct LightLevel {
    pub light: Light,
    pub p50: f64,
    pub p90: f64,
    pub p99: f64,
    /// Share of near-black pixels (< 12) in the top tenth of the frame.
    pub top_black: f64,
    /// 95th percentile of the top tenth of the frame.
    pub top_p95: f64,
    pub reason: &'static str,
}

impl LightLevel {
    pub fn night(&self) -> bool {
        self.light == Light::Night
    }
    pub fn dim(&self) -> bool {
        self.light == Light::Dim
    }
}

/// Classify the 8-bit luma of a render (`w × h`, top row first).
pub fn classify_luma(l: &[f64], w: usize, h: usize) -> LightLevel {
    if l.is_empty() || w == 0 || h == 0 || l.len() != w * h {
        return LightLevel::default();
    }
    let band = w * (h / 10).max(1);
    let mut top: Vec<f64> = l[..band].to_vec();
    let top_black = top.iter().filter(|&&v| v < 12.0).count() as f64 / band as f64;
    top.sort_by(|a, b| a.total_cmp(b));
    let mut s = l.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let q = |v: &[f64], x: f64| v[((v.len() - 1) as f64 * x).round() as usize];
    let mut r = LightLevel {
        light: Light::Day,
        p50: q(&s, 0.50),
        p90: q(&s, 0.90),
        p99: q(&s, 0.99),
        top_black,
        top_p95: q(&top, 0.95),
        reason: "daylight",
    };
    if r.p50 < 50.0 && r.p90 < 140.0 && (r.top_p95 < 80.0 || r.p50 < 25.0) {
        r.light = Light::Night;
        r.reason = "dark frame with no real highlights (night, low-key)";
    } else if r.p50 < 50.0 && r.p90 < 140.0 {
        // dark land under a sky that still holds light: twilight, not night
        r.light = Light::Dim;
        r.reason = "dim light under a twilight sky";
    } else if r.top_black >= 0.18 && r.top_p95 < 80.0 {
        r.light = Light::Night;
        r.reason = "black sky across the top of the frame (night with a lit foreground)";
    } else if r.top_p95 < 60.0 && r.p50 < 90.0 {
        r.light = Light::Night;
        r.reason = "dark sky across the top of the frame (night)";
    } else if r.p50 < 70.0 && r.p99 < 170.0 {
        r.light = Light::Dim;
        r.reason = "dim light: nothing in the frame near white (dusk, twilight)";
    }
    r
}

/// Read the light of `src` as shot: no edit, the person's orientation (so the top of the
/// frame is the top of the picture).
pub fn classify(src: &Rgb32f, info: &SourceInfo, current: &DevelopSettings) -> LightLevel {
    const SIDE: usize = 256;
    let proxy = lightcraft_raster::resample::fit(src, SIDE, SIDE, lightcraft_raster::resample::Filter::Box);
    let mut t = DevelopSettings::default();
    t.orientation = current.orientation;
    let r = crate::render(&proxy, info, &t, &RenderRequest::fit(SIDE, SIDE)).image;
    let l: Vec<f64> = r
        .data
        .iter()
        .map(|p| 0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64)
        .collect();
    classify_luma(&l, r.width, r.height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: usize, h: usize, f: impl Fn(usize, usize) -> f64) -> Vec<f64> {
        (0..w * h).map(|i| f(i % w, i / w)).collect()
    }

    #[test]
    fn a_bright_daylight_frame_is_day() {
        let l = frame(100, 80, |x, y| 60.0 + (x + y) as f64);
        assert_eq!(classify_luma(&l, 100, 80).light, Light::Day);
    }

    #[test]
    fn a_moon_on_black_is_night() {
        let l = frame(100, 80, |x, y| if (40..60).contains(&x) && (30..50).contains(&y) { 150.0 } else { 1.0 });
        assert_eq!(classify_luma(&l, 100, 80).light, Light::Night);
    }

    #[test]
    fn a_lit_driveway_under_a_dark_sky_is_night() {
        let l = frame(100, 80, |_, y| if y < 30 { 20.0 } else { 60.0 + y as f64 * 0.3 });
        assert_eq!(classify_luma(&l, 100, 80).light, Light::Night);
    }

    #[test]
    fn twilight_with_nothing_near_white_is_dim() {
        let l = frame(100, 80, |_, y| if y < 30 { 120.0 } else { 55.0 + (y % 7) as f64 });
        assert_eq!(classify_luma(&l, 100, 80).light, Light::Dim);
    }
}
