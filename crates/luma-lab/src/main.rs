//! Luma Photography Research Lab (Generation 2, round 1).
//!
//! Batch photographic evaluation of Smart Auto candidates with the app's own decoder
//! (`lightcraft_engine::files::load_bytes`: ICC-aware, EXIF-oriented, linear Rec.2020, the 2560 px
//! preview the app plans on and native pixels for Auto Detail), the production one-tap plan
//! (`lightcraft_pipeline::smart_auto::plan`, what `develop.auto` runs) and the production renderer
//! (whole views, and native-resolution windows exactly as the app's zoomed view renders them).
//!
//! ```text
//! luma-lab run --library <library.json | dir> --out <dir> [--candidates A,B,C,D,E,F]
//!              [--profile file.json]... [--set dev|validation|heldout|all] [--only a,b]
//!              [--edge 1200] [--crop 384] [--no-mobile]
//! luma-lab profiles --out <dir>        # export the built-in tuning profiles as JSON
//! ```
//! Model outputs (the app's scene labels, Select Subject and Select Sky) are read from sidecars
//! beside each photo: `<stem>.scene`, `<stem>.subject`, `<stem>.subjectsrc`, `<stem>.sky`
//! (tools/scene_labels.py, tools/subject_maps.py). See docs/luma/RESEARCH_LAB.md.
mod analysis;
mod imageio;
mod metrics;
mod multiscale;
mod report;

use std::path::{Path, PathBuf};
use std::time::Instant;
use std::{env, fs};

use lightcraft_develop::{DevelopSettings, SegMask};
use lightcraft_pipeline::auto_profile::AutoProfile;
use lightcraft_pipeline::defect_repair::{SceneMap, is_auto_repair};
use lightcraft_pipeline::smart_auto::{self, Inputs, Options, Selection, SubjectSource, is_smart_auto_mask};
use lightcraft_pipeline::{MaskView, Overlay, PixelWindow, RenderRequest, SourceInfo};
use lightcraft_raster::{Rgb32f, Rgba8};
use serde::{Deserialize, Serialize};

pub const LAB_VERSION: &str = "luma-lab 0.1 (round 1)";

// ---------------------------------------------------------------- library

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibraryPhoto {
    pub file: String,
    #[serde(default = "dev")]
    pub set: String,
    /// camera-original, edited, reference, unknown
    #[serde(default = "unknown")]
    pub provenance: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub people: bool,
    #[serde(default)]
    pub note: String,
}
fn dev() -> String {
    "dev".into()
}
fn unknown() -> String {
    "unknown".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Library {
    #[serde(default)]
    pub name: String,
    pub photos: Vec<LibraryPhoto>,
    #[serde(skip)]
    pub root: PathBuf,
}

fn load_library(path: &Path) -> Result<Library, String> {
    if path.is_dir() {
        let manifest = path.join("library.json");
        if manifest.exists() {
            return load_library(&manifest);
        }
        let mut photos: Vec<LibraryPhoto> = fs::read_dir(path)
            .map_err(|e| e.to_string())?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| is_photo(p))
            .map(|p| LibraryPhoto {
                file: p.file_name().unwrap().to_string_lossy().into(),
                set: dev(),
                provenance: unknown(),
                tags: vec![],
                people: false,
                note: String::new(),
            })
            .collect();
        photos.sort_by(|a, b| a.file.cmp(&b.file));
        return Ok(Library { name: path.display().to_string(), photos, root: path.to_path_buf() });
    }
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut lib: Library = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    lib.root = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    Ok(lib)
}

fn is_photo(p: &Path) -> bool {
    let e = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    ["jpg", "jpeg", "png", "heic", "heif", "dng", "tif", "tiff", "webp"].contains(&e.as_str())
}

/// Probability grid sidecar (u8 0..255, side = sqrt(len)) → the app's stored selection.
fn seg_from(path: &Path) -> Option<SegMask> {
    let b = fs::read(path).ok()?;
    let side = (b.len() as f64).sqrt().round() as usize;
    if side < 8 || side * side != b.len() {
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

// ---------------------------------------------------------------- candidates

#[derive(Clone, Debug, Serialize)]
pub struct Candidate {
    pub id: String,
    pub label: String,
    /// None: the original photograph.
    pub profile: Option<AutoProfile>,
    pub profile_fingerprint: Option<String>,
    /// Lab-only post-processing applied to the finished render.
    pub multiscale: Option<multiscale::MultiscaleParams>,
}

fn builtin_candidates() -> Vec<Candidate> {
    let plan = |id: &str, label: &str, p: AutoProfile, ms: Option<multiscale::MultiscaleParams>| Candidate {
        id: id.into(),
        label: label.into(),
        profile_fingerprint: Some(p.fingerprint()),
        profile: Some(p),
        multiscale: ms,
    };
    vec![
        Candidate { id: "A".into(), label: "Original".into(), profile: None, profile_fingerprint: None, multiscale: None },
        plan("B", "LumaWorks Smart Auto (beta.9)", AutoProfile::lumaworks_beta9(), None),
        plan("C", "G2 correction only", AutoProfile::g2_correct(), None),
        plan("D", "G2 balanced", AutoProfile::g2_balanced(), None),
        plan("E", "G2 advanced", AutoProfile::g2_advanced(), None),
        plan("F", "G2 balanced + multiscale", AutoProfile::g2_balanced(), Some(multiscale::MultiscaleParams::default())),
    ]
}

// ---------------------------------------------------------------- results

#[derive(Clone, Debug, Serialize)]
pub struct Adjustments {
    pub exposure: f64,
    pub contrast: f64,
    pub highlights: f64,
    pub shadows: f64,
    pub whites: f64,
    pub blacks: f64,
    pub temp: f64,
    pub tint: f64,
    pub vibrance: f64,
    pub saturation: f64,
    pub texture: f64,
    pub clarity: f64,
    pub dehaze: f64,
    pub nr_luminance: f64,
    pub sharpen_amount: f64,
    pub masks: Vec<String>,
}

fn adjustments(s: &DevelopSettings) -> Adjustments {
    Adjustments {
        exposure: s.light.exposure,
        contrast: s.light.contrast,
        highlights: s.light.highlights,
        shadows: s.light.shadows,
        whites: s.light.whites,
        blacks: s.light.blacks,
        temp: s.wb.temp,
        tint: s.wb.tint,
        vibrance: s.color.vibrance,
        saturation: s.color.saturation,
        texture: s.effects.texture,
        clarity: s.effects.clarity,
        dehaze: s.effects.dehaze,
        nr_luminance: s.detail.nr_luminance,
        sharpen_amount: s.detail.sharpen_amount,
        masks: s
            .masks
            .iter()
            .map(|m| {
                let a = &m.adjust;
                let mut parts = Vec::new();
                for (n, v) in [
                    ("exp", a.exposure),
                    ("hi", a.highlights),
                    ("sh", a.shadows),
                    ("wh", a.whites),
                    ("bl", a.blacks),
                    ("sat", a.saturation),
                    ("tex", a.texture),
                    ("cla", a.clarity),
                    ("dh", a.dehaze),
                    ("temp", a.temp),
                ] {
                    if v != 0.0 {
                        parts.push(if n == "exp" { format!("{n} {v:+.2}") } else { format!("{n} {v:+.0}") });
                    }
                }
                format!("{}: {}", m.name, parts.join(" "))
            })
            .collect(),
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct CandidateResult {
    pub id: String,
    pub plan_ms: f64,
    pub render_ms: f64,
    pub adjustments: Option<Adjustments>,
    pub quality: Option<metrics::Quality>,
    /// Paths (relative to the output folder).
    pub view: String,
    pub crops: Vec<String>,
    pub histogram: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct PhotoResult {
    pub stem: String,
    pub photo: LibraryPhoto,
    pub source_size: [usize; 2],
    pub decode_ms: f64,
    pub models: Vec<String>,
    pub analysis: analysis::Analysis,
    pub crop_windows: Vec<[usize; 4]>,
    pub crop_reasons: Vec<String>,
    pub mask_overlay: Option<String>,
    pub candidates: Vec<CandidateResult>,
    pub rss_mb: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Experiment {
    pub id: String,
    pub lab: &'static str,
    pub git_commit: String,
    pub started: String,
    pub library: String,
    pub sets: String,
    pub photos: usize,
    pub candidates: Vec<Candidate>,
    pub render_edge: usize,
    pub crop_size: usize,
    pub decoder: &'static str,
    pub models: &'static str,
    pub threads: usize,
    pub total_s: f64,
    pub peak_rss_mb: f64,
}

fn proc_status_mb(key: &str) -> f64 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok()))
        .map(|kb| kb / 1024.0)
        .unwrap_or(0.0)
}

fn git_commit() -> String {
    std::process::Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "unknown".into())
}

fn now_label() -> String {
    std::process::Command::new("date")
        .args(["-u", "+%Y%m%d-%H%M%S"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "now".into())
}

// ---------------------------------------------------------------- crops

/// Two native-resolution windows worth inspecting: the most detailed area, and the subject (or,
/// without one, the darkest area that still has detail — where noise and shadow lifting show).
fn crop_windows(full: &Rgb32f, subject: Option<&SegMask>, size: usize) -> (Vec<[usize; 4]>, Vec<String>) {
    let (w, h) = (full.width, full.height);
    let size = size.min(w).min(h);
    let g = 16usize;
    let (gw, gh) = (w / g, h / g);
    let lum: Vec<f32> = (0..gw * gh)
        .map(|i| {
            let (x, y) = ((i % gw) * g + g / 2, (i / gw) * g + g / 2);
            lightcraft_color::luminance_2020(full.data[y * w + x]).max(0.0).powf(1.0 / 2.4)
        })
        .collect();
    let detail = |x: usize, y: usize| -> f32 {
        // variance of the 16 px samples in a size × size window around (x, y)
        let r = (size / g / 2).max(1);
        let (cx, cy) = (x / g, y / g);
        let (mut s, mut ss, mut n) = (0f32, 0f32, 0f32);
        for yy in cy.saturating_sub(r)..(cy + r).min(gh) {
            for xx in cx.saturating_sub(r)..(cx + r).min(gw) {
                let v = lum[yy * gw + xx];
                s += v;
                ss += v * v;
                n += 1.0;
            }
        }
        if n < 2.0 { 0.0 } else { ss / n - (s / n).powi(2) }
    };
    let mut best = (0.0f32, w / 2, h / 2);
    let mut darkest: Option<(f32, usize, usize)> = None;
    let step = (size / 2).max(g);
    let mut y = size / 2;
    while y + size / 2 <= h {
        let mut x = size / 2;
        while x + size / 2 <= w {
            let d = detail(x, y);
            if d > best.0 {
                best = (d, x, y);
            }
            let m = lum[(y / g).min(gh - 1) * gw + (x / g).min(gw - 1)];
            if d > 0.002 && m > 0.08 && darkest.is_none_or(|b| m < b.0) {
                darkest = Some((m, x, y));
            }
            x += step;
        }
        y += step;
    }
    let win = |cx: usize, cy: usize| {
        let x = cx.saturating_sub(size / 2).min(w - size);
        let y = cy.saturating_sub(size / 2).min(h - size);
        [x, y, size, size]
    };
    let mut out = vec![win(best.1, best.2)];
    let mut why = vec!["most detailed area".to_string()];
    let subject_centre = subject.and_then(|seg| {
        let l = seg.logits()?;
        let n = seg.side as usize;
        let (mut sx, mut sy, mut sw) = (0f64, 0f64, 0f64);
        for (i, v) in l.iter().enumerate() {
            if *v > 0.0 {
                sx += (i % n) as f64;
                sy += (i / n) as f64;
                sw += 1.0;
            }
        }
        (sw > 4.0).then(|| (((sx / sw + 0.5) / n as f64 * w as f64) as usize, ((sy / sw + 0.5) / n as f64 * h as f64) as usize))
    });
    if let Some((cx, cy)) = subject_centre {
        out.push(win(cx, cy));
        why.push("subject".into());
    } else if let Some((_, x, y)) = darkest {
        out.push(win(x, y));
        why.push("darkest area with detail (noise, shadows)".into());
    }
    if out.len() == 2 && out[0] == out[1] {
        out.pop();
        why.pop();
    }
    (out, why)
}

/// A native-resolution window of the render, with a margin so spatial stages see their neighbours.
fn render_window(src: &Rgb32f, info: &SourceInfo, s: &DevelopSettings, win: [usize; 4], margin: usize) -> (Rgba8, usize, usize) {
    let (w, h) = (src.width, src.height);
    let x0 = win[0].saturating_sub(margin);
    let y0 = win[1].saturating_sub(margin);
    let x1 = (win[0] + win[2] + margin).min(w);
    let y1 = (win[1] + win[3] + margin).min(h);
    let mut req = RenderRequest::fit(w, h);
    req.window = Some(PixelWindow { x: x0, y: y0, w: x1 - x0, h: y1 - y0 });
    let img = lightcraft_pipeline::render(src, info, s, &req).image;
    (img, win[0] - x0, win[1] - y0)
}

// ---------------------------------------------------------------- run

struct Args {
    library: PathBuf,
    out: PathBuf,
    candidates: Vec<String>,
    profiles: Vec<PathBuf>,
    set: String,
    only: Vec<String>,
    edge: usize,
    crop: usize,
    mobile: bool,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args {
        library: PathBuf::new(),
        out: PathBuf::from("lab-out"),
        candidates: vec![],
        profiles: vec![],
        set: "all".into(),
        only: vec![],
        edge: 1200,
        crop: 384,
        mobile: true,
    };
    let mut i = 0;
    while i < args.len() {
        let v = || args.get(i + 1).cloned().ok_or(format!("{} needs a value", args[i]));
        match args[i].as_str() {
            "--library" => a.library = v()?.into(),
            "--out" => a.out = v()?.into(),
            "--candidates" => a.candidates = v()?.split(',').map(|s| s.trim().to_string()).collect(),
            "--profile" => a.profiles.push(v()?.into()),
            "--set" => a.set = v()?,
            "--only" => a.only = v()?.split(',').map(|s| s.trim().to_string()).collect(),
            "--edge" => a.edge = v()?.parse().map_err(|_| "--edge: a number")?,
            "--crop" => a.crop = v()?.parse().map_err(|_| "--crop: a number")?,
            "--no-mobile" => {
                a.mobile = false;
                i += 1;
                continue;
            }
            x => return Err(format!("unknown option {x}")),
        }
        i += 2;
    }
    if a.library.as_os_str().is_empty() {
        return Err("--library is required".into());
    }
    Ok(a)
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let r = match args.get(1).map(String::as_str) {
        Some("run") => parse(&args[2..]).and_then(|a| run(&a)),
        Some("profiles") => export_profiles(&args[2..]),
        _ => Err("usage: luma-lab run --library <library.json|dir> --out <dir> [options]  |  luma-lab profiles --out <dir>".into()),
    };
    if let Err(e) = r {
        eprintln!("luma-lab: {e}");
        std::process::exit(2);
    }
}

fn export_profiles(args: &[String]) -> Result<(), String> {
    let out = PathBuf::from(args.iter().position(|a| a == "--out").and_then(|i| args.get(i + 1)).cloned().unwrap_or("profiles".into()));
    fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    for id in AutoProfile::builtin_ids() {
        let p = AutoProfile::builtin(id).unwrap();
        fs::write(out.join(format!("{id}.json")), p.to_json()).map_err(|e| e.to_string())?;
        println!("{id}: {}", p.fingerprint());
    }
    Ok(())
}

fn run(a: &Args) -> Result<(), String> {
    let t_all = Instant::now();
    let lib = load_library(&a.library)?;
    let mut cands = builtin_candidates();
    for (k, p) in a.profiles.iter().enumerate() {
        let (prof, notes) = AutoProfile::from_json(&fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?)?;
        for n in notes {
            eprintln!("profile {}: {n}", p.display());
        }
        cands.push(Candidate {
            id: format!("P{}", k + 1),
            label: format!("Profile {}", prof.id),
            profile_fingerprint: Some(prof.fingerprint()),
            profile: Some(prof),
            multiscale: None,
        });
    }
    if !a.candidates.is_empty() {
        cands.retain(|c| c.id == "A" || c.id.starts_with('P') || a.candidates.contains(&c.id));
    }
    let photos: Vec<LibraryPhoto> = lib
        .photos
        .iter()
        .filter(|p| a.set == "all" || a.set.split(',').any(|s| s.trim() == p.set))
        .filter(|p| a.only.is_empty() || a.only.iter().any(|o| p.file.starts_with(o.as_str())))
        .cloned()
        .collect();
    let exp_id = format!("{}-{}", now_label(), git_commit());
    fs::create_dir_all(a.out.join("img")).map_err(|e| e.to_string())?;
    let mut results = Vec::new();
    for (n, ph) in photos.iter().enumerate() {
        let path = lib.root.join(&ph.file);
        match process(&path, ph, &cands, a) {
            Ok(r) => {
                let summary: Vec<String> = r
                    .candidates
                    .iter()
                    .filter_map(|c| {
                        c.quality.as_ref().map(|q| {
                            format!("{}{}", c.id, if !q.rejects.is_empty() { "✗" } else if !q.warnings.is_empty() { "!" } else { "✓" })
                        })
                    })
                    .collect();
                println!(
                    "[{}/{}] {} ({}x{}, {:.0} ms decode) {}  rss {:.0} MB",
                    n + 1,
                    photos.len(),
                    r.stem,
                    r.source_size[0],
                    r.source_size[1],
                    r.decode_ms,
                    summary.join(" "),
                    r.rss_mb
                );
                results.push(r);
            }
            Err(e) => eprintln!("[{}/{}] {}: {e}", n + 1, photos.len(), ph.file),
        }
    }
    let exp = Experiment {
        id: exp_id,
        lab: LAB_VERSION,
        git_commit: git_commit(),
        started: now_label(),
        library: lib.name.clone(),
        sets: a.set.clone(),
        photos: results.len(),
        candidates: cands.clone(),
        render_edge: a.edge,
        crop_size: a.crop,
        decoder: "lightcraft_engine::files::load_bytes (production: ICC-aware, EXIF-oriented, linear Rec.2020); plan on the 2560 px preview, Auto Detail on native pixels",
        models: "sidecars from tools/scene_labels.py and tools/subject_maps.py (same ONNX models as the app; app's guided edge refinement not reproduced)",
        threads: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        total_s: t_all.elapsed().as_secs_f64(),
        peak_rss_mb: proc_status_mb("VmHWM:"),
    };
    fs::write(a.out.join("experiment.json"), serde_json::to_string_pretty(&exp).unwrap()).map_err(|e| e.to_string())?;
    fs::write(a.out.join("results.json"), serde_json::to_string_pretty(&results).unwrap()).map_err(|e| e.to_string())?;
    fs::write(a.out.join("results.csv"), report::csv(&results)).map_err(|e| e.to_string())?;
    report::write_all(&a.out, &exp, &results, a.mobile)?;
    println!("{} photos, {} candidates in {:.0} s; peak memory {:.0} MB; report: {}", results.len(), cands.len(), exp.total_s, exp.peak_rss_mb, a.out.join("index.html").display());
    Ok(())
}

fn process(path: &Path, ph: &LibraryPhoto, cands: &[Candidate], a: &Args) -> Result<PhotoResult, String> {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("photo").to_string();
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let t = Instant::now();
    let (preview, info) = lightcraft_engine::files::load_bytes(&bytes, 2560)?;
    let (full, _) = lightcraft_engine::files::load_bytes(&bytes, usize::MAX)?;
    let decode_ms = t.elapsed().as_secs_f64() * 1e3;
    let standard = full.width * full.height <= 24_000_000;
    let mut models = Vec::new();
    let scene = fs::read(path.with_extension("scene")).ok().and_then(|b| {
        let side = (b.len() as f64).sqrt() as usize;
        SceneMap::new(side, b)
    });
    if scene.is_some() {
        models.push("scene".to_string());
    }
    let source = match fs::read_to_string(path.with_extension("subjectsrc")).unwrap_or_default().trim() {
        "person" => SubjectSource::Person,
        "object" => SubjectSource::Object,
        _ => SubjectSource::Scene,
    };
    let subject = seg_from(&path.with_extension("subject")).map(|seg| Selection { seg, source });
    if subject.is_some() {
        models.push(format!("subject ({source:?})").to_lowercase());
    }
    let sky = seg_from(&path.with_extension("sky"));
    if sky.is_some() {
        models.push("sky".into());
    }
    let analysis = analysis::analyse(&preview, &full, &info, scene.as_ref());
    let (windows, reasons) = crop_windows(&full, subject.as_ref().map(|s| &s.seg), a.crop);
    let dir = a.out.join("img").join(&stem);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let view_req = RenderRequest::fit(a.edge, a.edge);
    let margin = 96;
    let base = DevelopSettings::default();
    // the original, then each candidate
    let orig_view = lightcraft_pipeline::render(&preview, &info, &base, &view_req).image;
    let orig_crops: Vec<Rgba8> = windows
        .iter()
        .map(|w| {
            let (img, ox, oy) = render_window(&full, &info, &base, *w, margin);
            imageio::crop(&img, ox, oy, w[2], w[3])
        })
        .collect();
    let mut out = Vec::new();
    let mut overlay = None;
    let long_full = full.width.max(full.height);
    for c in cands {
        let t = Instant::now();
        let settings = match &c.profile {
            None => base.clone(),
            Some(p) => {
                smart_auto::plan(&Inputs {
                    src: &preview,
                    detail_src: standard.then_some(&full),
                    info: &info,
                    current: &base,
                    scene: scene.as_ref(),
                    subject: subject.clone(),
                    sky: sky.clone(),
                    options: Options { profile: p.clone(), ..Options::default() },
                })
                .settings
            }
        };
        let plan_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let mut view = if c.profile.is_none() { orig_view.clone() } else { lightcraft_pipeline::render(&preview, &info, &settings, &view_req).image };
        let crops: Vec<Rgba8> = if c.profile.is_none() {
            orig_crops.clone()
        } else {
            windows
                .iter()
                .map(|w| {
                    let (img, ox, oy) = render_window(&full, &info, &settings, *w, margin);
                    match &c.multiscale {
                        Some(ms) => imageio::crop(&multiscale::apply(&img, long_full, ms), ox, oy, w[2], w[3]),
                        None => imageio::crop(&img, ox, oy, w[2], w[3]),
                    }
                })
                .collect()
        };
        if let Some(ms) = &c.multiscale {
            view = multiscale::apply(&view, view.width.max(view.height), ms);
        }
        let render_ms = t.elapsed().as_secs_f64() * 1e3;
        let quality = c.profile.as_ref().map(|_| {
            let pairs: Vec<(Rgba8, Rgba8)> = orig_crops.iter().cloned().zip(crops.iter().cloned()).collect();
            metrics::inspect(&orig_view, &view, &pairs, ph.people || matches!(source, SubjectSource::Person) && subject.is_some())
        });
        let vname = format!("img/{stem}/{}.jpg", c.id);
        fs::write(a.out.join(&vname), imageio::jpeg(&view, 88)).map_err(|e| e.to_string())?;
        let mut cnames = Vec::new();
        for (k, ci) in crops.iter().enumerate() {
            let n = format!("img/{stem}/{}_crop{k}.jpg", c.id);
            fs::write(a.out.join(&n), imageio::jpeg(ci, 92)).map_err(|e| e.to_string())?;
            cnames.push(n);
        }
        let hname = format!("img/{stem}/{}_hist.png", c.id);
        fs::write(a.out.join(&hname), imageio::histogram_png(&view)).map_err(|e| e.to_string())?;
        // the region map of the main G2 candidate (subject red, background dark, sky blue, repairs white)
        if c.id == "D" {
            let mut map = view.clone();
            for p in map.data.iter_mut() {
                let g = (0.3 * p[0] as f32 + 0.59 * p[1] as f32 + 0.11 * p[2] as f32) * 0.6;
                *p = [g as u8, g as u8, g as u8, 255];
            }
            for m in settings.masks.iter().filter(|m| is_auto_repair(m) || is_smart_auto_mask(m)) {
                let colour = if is_auto_repair(m) {
                    [255.0, 255.0, 255.0]
                } else if m.name.ends_with("Subject") {
                    [255.0, 50.0, 40.0]
                } else if m.name.ends_with("Sky") {
                    [60.0, 140.0, 255.0]
                } else {
                    [20.0, 20.0, 20.0]
                };
                let mut req = view_req;
                req.overlay = Overlay::Mask { id: m.id as u16, view: MaskView::WhiteOnBlack, color: [255, 255, 255], opacity: 100 };
                let alpha = lightcraft_pipeline::render(&preview, &info, &settings, &req).image;
                let k0 = if is_auto_repair(m) { 0.35 } else { 0.6 };
                for (p, q) in map.data.iter_mut().zip(&alpha.data) {
                    let k = q[0] as f32 / 255.0 * k0;
                    for ch in 0..3 {
                        p[ch] = (p[ch] as f32 * (1.0 - k) + colour[ch] * k) as u8;
                    }
                }
            }
            let n = format!("img/{stem}/regions.jpg");
            fs::write(a.out.join(&n), imageio::jpeg(&map, 85)).map_err(|e| e.to_string())?;
            overlay = Some(n);
        }
        out.push(CandidateResult {
            id: c.id.clone(),
            plan_ms,
            render_ms,
            adjustments: c.profile.as_ref().map(|_| adjustments(&settings)),
            quality,
            view: vname,
            crops: cnames,
            histogram: hname,
        });
    }
    Ok(PhotoResult {
        stem,
        photo: ph.clone(),
        source_size: [full.width, full.height],
        decode_ms,
        models,
        analysis,
        crop_windows: windows,
        crop_reasons: reasons,
        mask_overlay: overlay,
        candidates: out,
        rss_mb: proc_status_mb("VmRSS:"),
    })
}
