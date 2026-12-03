//! Reports: CSV / JSON results, and mobile-friendly HTML with the real Rust-rendered photographs —
//! an overview, a page per photograph (candidates, native-resolution crops, histograms, region
//! map, adjustments, measurements, analysis) and a blind A/B page (candidates hidden, left/right
//! random, picks kept on the phone and copyable). Two forms: linked (`index.html`, `photos/`,
//! `ab.html`, images in `img/`) and self-contained (`mobile-<set>.html`, `mobile-ab.html`) with the
//! images embedded, to open on a phone straight from a chat or a file.
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use crate::{Experiment, PhotoResult, imageio};

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn csv(results: &[PhotoResult]) -> String {
    let mut s = String::from(
        "photo,set,provenance,people,tags,candidate,plan_ms,render_ms,verdict,rejects,warnings,lightness_shift,new_white_clip,new_black_clip,hue_shift_deg,skin_hue_shift_deg,chroma_ratio,colourfulness_orig,colourfulness_new,contrast_ratio,fine_ratio,medium_ratio,halo_ratio,noise_ratio,exposure,contrast,highlights,shadows,whites,blacks,temp,tint,vibrance,saturation,texture,clarity,dehaze,nr_luminance,sharpen_amount,masks\n",
    );
    for r in results {
        for c in &r.candidates {
            let (verdict, rej, warn) = match &c.quality {
                Some(q) => (
                    if !q.rejects.is_empty() { "reject" } else if !q.warnings.is_empty() { "warn" } else { "pass" },
                    q.rejects.join("; "),
                    q.warnings.join("; "),
                ),
                None => ("original", String::new(), String::new()),
            };
            let _ = write!(
                s,
                "{},{},\"{}\",{},\"{}\",{},{:.0},{:.0},{},\"{}\",\"{}\"",
                r.stem,
                r.photo.set,
                r.photo.provenance.replace('"', "'"),
                r.photo.people,
                r.photo.tags.join(" "),
                c.id,
                c.plan_ms,
                c.render_ms,
                verdict,
                rej,
                warn
            );
            match &c.quality {
                Some(q) => {
                    let _ = write!(
                        s,
                        ",{:.4},{:.4},{:.4},{:.2},{:.2},{:.3},{:.1},{:.1},{:.3},{:.3},{:.3},{:.3},{:.3}",
                        q.lightness_shift,
                        q.new_white_clip,
                        q.new_black_clip,
                        q.hue_shift_deg,
                        q.skin_hue_shift_deg,
                        q.chroma_ratio,
                        q.colourfulness[0],
                        q.colourfulness[1],
                        q.contrast_ratio,
                        q.fine_ratio,
                        q.medium_ratio,
                        q.halo_ratio,
                        q.noise_ratio
                    );
                }
                None => s.push_str(",,,,,,,,,,,,,"),
            }
            match &c.adjustments {
                Some(a) => {
                    let _ = write!(
                        s,
                        ",{:.2},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},\"{}\"",
                        a.exposure,
                        a.contrast,
                        a.highlights,
                        a.shadows,
                        a.whites,
                        a.blacks,
                        a.temp,
                        a.tint,
                        a.vibrance,
                        a.saturation,
                        a.texture,
                        a.clarity,
                        a.dehaze,
                        a.nr_luminance,
                        a.sharpen_amount,
                        a.masks.join(" | ").replace('"', "'")
                    );
                }
                None => s.push_str(",,,,,,,,,,,,,,,,"),
            }
            s.push('\n');
        }
    }
    s
}

const STYLE: &str = r#"
:root{color-scheme:dark}
*{box-sizing:border-box}
body{margin:0;background:#111214;color:#e8e6e3;font:15px/1.45 system-ui,-apple-system,Segoe UI,Roboto,sans-serif}
header,section{padding:12px 14px}
h1{font-size:20px;margin:4px 0}
h2{font-size:17px;margin:18px 0 8px}
h3{font-size:15px;margin:12px 0 6px;color:#cfc8bf}
a{color:#f3b35e}
small,.dim{color:#9a958e}
.card{background:#1b1c1f;border-radius:12px;padding:10px;margin:12px 0}
.row{display:flex;gap:6px;overflow-x:auto;scroll-snap-type:x mandatory;padding-bottom:4px}
.row figure{margin:0;flex:0 0 auto;scroll-snap-align:start;width:46vw;max-width:300px}
.row img{width:100%;border-radius:6px;display:block}
figcaption{font-size:12px;color:#bdb6ad;margin-top:3px}
.b{display:inline-block;min-width:1.4em;text-align:center;border-radius:5px;padding:0 4px;font-size:12px;font-weight:600}
.pass{background:#24492f;color:#9fe0ad}.warn{background:#4d4120;color:#f0d38a}.reject{background:#562229;color:#f3a3ab}.orig{background:#2c2d31;color:#bbb}
table{border-collapse:collapse;width:100%;font-size:12.5px;display:block;overflow-x:auto}
td,th{border-bottom:1px solid #2a2b2f;padding:4px 6px;text-align:left;white-space:nowrap}
th{color:#cfc8bf;font-weight:600}
.big img{width:100%;border-radius:8px;display:block}
.tabs{display:flex;gap:6px;flex-wrap:wrap;margin:8px 0}
.tabs button,.ab button{background:#2a2b30;color:#eee;border:0;border-radius:8px;padding:9px 12px;font-size:14px}
.tabs button.on{background:#f3b35e;color:#1a1208}
.crops{display:grid;grid-template-columns:repeat(auto-fill,minmax(150px,1fr));gap:6px}
.crops img{width:100%;border-radius:4px;image-rendering:auto;display:block}
.pair{display:grid;grid-template-columns:1fr;gap:8px}
@media(min-width:800px){.pair{grid-template-columns:1fr 1fr}.row figure{width:22vw}}
.pair img{width:100%;border-radius:8px;display:block}
.ab{display:flex;gap:8px;flex-wrap:wrap;margin:10px 0}
.ab button{flex:1 1 30%;padding:14px 8px;font-size:15px}
textarea{width:100%;height:160px;background:#1b1c1f;color:#ddd;border:1px solid #333;border-radius:8px}
"#;

fn verdict_class(c: &crate::CandidateResult) -> (&'static str, &'static str) {
    match &c.quality {
        None => ("orig", "–"),
        Some(q) if !q.rejects.is_empty() => ("reject", "✗"),
        Some(q) if !q.warnings.is_empty() => ("warn", "!"),
        Some(_) => ("pass", "✓"),
    }
}

/// How a page refers to an image: a relative link, or embedded (re-encoded at `edge`).
type Img<'a> = dyn Fn(&str, usize) -> String + 'a;

fn linked<'a>(prefix: &'a str) -> impl Fn(&str, usize) -> String + 'a {
    move |p: &str, _| format!("{prefix}{p}")
}

fn embedded<'a>(out: &'a Path) -> impl Fn(&str, usize) -> String + 'a {
    move |p: &str, edge: usize| {
        let path = out.join(p);
        let Ok(bytes) = fs::read(&path) else { return String::new() };
        if p.ends_with(".png") {
            return imageio::data_uri("image/png", &bytes);
        }
        match image::load_from_memory(&bytes) {
            Ok(im) => {
                let rgb = im.to_rgba8();
                let img = lightcraft_raster::Rgba8 {
                    width: rgb.width() as usize,
                    height: rgb.height() as usize,
                    data: rgb.pixels().map(|p| p.0).collect(),
                };
                let small = imageio::shrink(&img, edge);
                imageio::data_uri("image/jpeg", &imageio::jpeg(&small, 80))
            }
            Err(_) => imageio::data_uri("image/jpeg", &bytes),
        }
    }
}

fn legend(exp: &Experiment) -> String {
    let mut s = String::from("<div class=card><h3>Candidates</h3><table><tr><th>id</th><th>what</th><th>profile</th></tr>");
    for c in &exp.candidates {
        let _ = write!(
            s,
            "<tr><td><b>{}</b></td><td>{}{}</td><td><small>{}</small></td></tr>",
            esc(&c.id),
            esc(&c.label),
            if c.multiscale.is_some() { " (lab-only multiscale)" } else { "" },
            esc(&c.profile.as_ref().map(|p| format!("{} · {}", p.id, c.profile_fingerprint.clone().unwrap_or_default())).unwrap_or("—".into()))
        );
    }
    s.push_str("</table></div>");
    s
}

fn summary(exp: &Experiment, results: &[PhotoResult]) -> String {
    let mut s = String::from("<div class=card><h3>Inspector summary</h3><table><tr><th>cand.</th><th>pass</th><th>warn</th><th>reject</th><th>plan ms</th><th>colour ×</th><th>local contrast ×</th><th>halo ×</th><th>noise ×</th></tr>");
    for c in &exp.candidates {
        let qs: Vec<(&crate::CandidateResult, &crate::metrics::Quality)> = results
            .iter()
            .filter_map(|r| r.candidates.iter().find(|x| x.id == c.id))
            .filter_map(|x| x.quality.as_ref().map(|q| (x, q)))
            .collect();
        if qs.is_empty() {
            continue;
        }
        let n = qs.len() as f32;
        let pass = qs.iter().filter(|(_, q)| q.rejects.is_empty() && q.warnings.is_empty()).count();
        let warn = qs.iter().filter(|(_, q)| q.rejects.is_empty() && !q.warnings.is_empty()).count();
        let rej = qs.iter().filter(|(_, q)| !q.rejects.is_empty()).count();
        let mean = |f: &dyn Fn(&crate::metrics::Quality) -> f32| qs.iter().map(|(_, q)| f(q)).sum::<f32>() / n;
        let plan = qs.iter().map(|(x, _)| x.plan_ms as f32).sum::<f32>() / n;
        let _ = write!(
            s,
            "<tr><td><b>{}</b></td><td>{pass}</td><td>{warn}</td><td>{rej}</td><td>{plan:.0}</td><td>{:.2}</td><td>{:.2}</td><td>{:.2}</td><td>{:.2}</td></tr>",
            esc(&c.id),
            mean(&|q| q.chroma_ratio),
            mean(&|q| q.medium_ratio),
            mean(&|q| q.halo_ratio),
            mean(&|q| q.noise_ratio)
        );
    }
    s.push_str("</table><small>Averages hide individual photographs: open each one. ✓ pass · ! warning · ✗ hard rejection.</small></div>");
    s
}

fn header(exp: &Experiment, title: &str) -> String {
    format!(
        "<header><h1>{}</h1><small>Experiment {} · commit {} · {} photos · {} · {:.0} s · peak {:.0} MB<br>Decoder: {}<br>Models: {}</small></header>",
        esc(title),
        esc(&exp.id),
        esc(&exp.git_commit),
        exp.photos,
        esc(exp.lab),
        exp.total_s,
        exp.peak_rss_mb,
        esc(exp.decoder),
        esc(exp.models)
    )
}

fn photo_card(r: &PhotoResult, img: &Img, thumb: usize, link: Option<&str>) -> String {
    let mut s = String::new();
    let title = match link {
        Some(l) => format!("<a href=\"{}\">{}</a>", esc(l), esc(&r.stem)),
        None => esc(&r.stem),
    };
    let _ = write!(
        s,
        "<div class=card id=\"p-{}\"><h3>{title} <small>{} · {} · {}{}</small></h3><div class=row>",
        esc(&r.stem),
        esc(&r.photo.set),
        esc(&r.photo.provenance),
        esc(&r.photo.tags.join(", ")),
        if r.photo.people { " · people" } else { "" }
    );
    for c in &r.candidates {
        let (cls, sym) = verdict_class(c);
        let _ = write!(
            s,
            "<figure><img loading=lazy src=\"{}\" alt=\"{}\"><figcaption><span class=\"b {cls}\">{}</span> {}</figcaption></figure>",
            img(&c.view, thumb),
            esc(&c.id),
            sym,
            esc(&c.id)
        );
    }
    s.push_str("</div></div>");
    s
}

fn photo_detail(r: &PhotoResult, exp: &Experiment, img: &Img, big: usize, crop: usize) -> String {
    let mut s = String::new();
    let id = esc(&r.stem);
    // viewer: tap a candidate to show it
    let _ = write!(s, "<div class=card><h3>{id} <small>{} · {} · {}{}</small></h3><div class=\"big\"><img id=\"v-{id}\" alt=\"{id}\"></div><div class=tabs>",
        esc(&r.photo.set), esc(&r.photo.provenance), esc(&r.photo.tags.join(", ")), if r.photo.people { " · people" } else { "" });
    for (k, c) in r.candidates.iter().enumerate() {
        let _ = write!(
            s,
            "<button class=\"{}\" data-src=\"{}\" onclick=\"show('{id}',this)\">{}</button>",
            if k == 0 { "on" } else { "" },
            img(&c.view, big),
            esc(&c.id)
        );
    }
    s.push_str("</div>");
    // crops
    for (k, why) in r.crop_reasons.iter().enumerate() {
        let w = r.crop_windows[k];
        let _ = write!(s, "<h3>Native-resolution crop {}: {} <small>({}×{} at {},{})</small></h3><div class=crops>", k + 1, esc(why), w[2], w[3], w[0], w[1]);
        for c in &r.candidates {
            if let Some(p) = c.crops.get(k) {
                let _ = write!(s, "<figure style=margin:0><img loading=lazy src=\"{}\"><figcaption>{}</figcaption></figure>", img(p, crop), esc(&c.id));
            }
        }
        s.push_str("</div>");
    }
    // histograms and region map
    s.push_str("<h3>Histograms</h3><div class=crops>");
    for c in &r.candidates {
        let _ = write!(s, "<figure style=margin:0><img loading=lazy src=\"{}\"><figcaption>{}</figcaption></figure>", img(&c.histogram, 256), esc(&c.id));
    }
    s.push_str("</div>");
    if let Some(m) = &r.mask_overlay {
        let _ = write!(s, "<h3>Regions (candidate D)</h3><small>red subject · dark background · blue sky · white Auto Repair</small><div class=big><img loading=lazy src=\"{}\"></div>", img(m, big.min(900)));
    }
    // measurements
    s.push_str("<h3>Inspector</h3><table><tr><th></th><th>verdict</th><th>light Δ</th><th>clip w/b %</th><th>hue°</th><th>skin°</th><th>colour×</th><th>contrast×</th><th>fine×</th><th>local×</th><th>halo×</th><th>noise×</th><th>notes</th></tr>");
    for c in &r.candidates {
        if let Some(q) = &c.quality {
            let (cls, sym) = verdict_class(c);
            let notes = q.rejects.iter().chain(q.warnings.iter()).cloned().collect::<Vec<_>>().join("; ");
            let _ = write!(
                s,
                "<tr><td><b>{}</b></td><td><span class=\"b {cls}\">{sym}</span></td><td>{:+.3}</td><td>{:.2}/{:.2}</td><td>{:.1}</td><td>{:.1}</td><td>{:.2}</td><td>{:.2}</td><td>{:.2}</td><td>{:.2}</td><td>{:.2}</td><td>{:.2}</td><td>{}</td></tr>",
                esc(&c.id),
                q.lightness_shift,
                q.new_white_clip * 100.0,
                q.new_black_clip * 100.0,
                q.hue_shift_deg,
                q.skin_hue_shift_deg,
                q.chroma_ratio,
                q.contrast_ratio,
                q.fine_ratio,
                q.medium_ratio,
                q.halo_ratio,
                q.noise_ratio,
                esc(&notes)
            );
        }
    }
    s.push_str("</table><h3>Adjustments</h3><table><tr><th></th><th>exp</th><th>con</th><th>hi</th><th>sh</th><th>wh</th><th>bl</th><th>temp/tint</th><th>vib</th><th>sat</th><th>tex</th><th>cla</th><th>dh</th><th>NR</th><th>sharp</th><th>plan ms</th></tr>");
    for c in &r.candidates {
        if let Some(a) = &c.adjustments {
            let _ = write!(
                s,
                "<tr><td><b>{}</b></td><td>{:+.2}</td><td>{:.0}</td><td>{:.0}</td><td>{:.0}</td><td>{:.0}</td><td>{:.0}</td><td>{:.0}/{:.0}</td><td>{:.0}</td><td>{:.0}</td><td>{:.0}</td><td>{:.0}</td><td>{:.0}</td><td>{:.0}</td><td>{:.0}</td><td>{:.0}</td></tr>",
                esc(&c.id),
                a.exposure,
                a.contrast,
                a.highlights,
                a.shadows,
                a.whites,
                a.blacks,
                a.temp,
                a.tint,
                a.vibrance,
                a.saturation,
                a.texture,
                a.clarity,
                a.dehaze,
                a.nr_luminance,
                a.sharpen_amount,
                c.plan_ms
            );
            if !a.masks.is_empty() {
                let _ = write!(s, "<tr><td></td><td colspan=15><small>{}</small></td></tr>", esc(&a.masks.join(" · ")));
            }
        }
    }
    s.push_str("</table>");
    // analysis
    let an = &r.analysis;
    let _ = write!(
        s,
        "<h3>Analysis</h3><small>{}×{} · decode {:.0} ms · models: {} · key {} (median {:+.2} EV, p99.5 {:+.2} EV, dark {:.0} %, bright {:.0} %) · noise σ {:.2}{} · camera sharpening index {:.2}<br>White balance — estimator agreement {:.2} (spread {:.0} mired, {:.0} tint): ",
        r.source_size[0],
        r.source_size[1],
        r.decode_ms,
        esc(&r.models.join(", ")),
        an.key,
        an.median_ev,
        an.p995_ev,
        an.dark_fraction * 100.0,
        an.bright_fraction * 100.0,
        an.noise_luma,
        an.noise_luma_no_foliage.map(|v| format!(" ({v:.2} without foliage)")).unwrap_or_default(),
        an.sharpening_index,
        an.wb.agreement,
        an.wb.temp_spread_mired,
        an.wb.tint_spread
    );
    for e in &an.wb.estimates {
        let _ = write!(s, "{} {:.0} K / {:+.0}; ", e.method, e.temp, e.tint);
    }
    s.push_str("</small></div>");
    let _ = exp;
    s
}

const SHOW_JS: &str = r#"<script>function show(id,b){document.getElementById('v-'+id).src=b.dataset.src;b.parentNode.querySelectorAll('button').forEach(x=>x.classList.remove('on'));b.classList.add('on')}
document.querySelectorAll('.tabs').forEach(t=>{const b=t.querySelector('button');if(b)b.click()})</script>"#;

fn page(title: &str, body: &str) -> String {
    format!("<!doctype html><html lang=en><head><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>{}</title><style>{STYLE}</style></head><body>{body}{SHOW_JS}</body></html>", esc(title))
}

/// The blind A/B page: for each photograph, the comparisons that matter in round 1.
fn ab_page(exp: &Experiment, results: &[PhotoResult], img: &Img, edge: usize) -> String {
    let have: Vec<String> = exp.candidates.iter().map(|c| c.id.clone()).collect();
    let wanted = [("B", "D"), ("D", "E"), ("D", "F"), ("C", "D")];
    let pairs: Vec<(&str, &str)> = wanted.iter().copied().filter(|(a, b)| have.iter().any(|h| h == a) && have.iter().any(|h| h == b)).collect();
    let mut data = String::from("{");
    let mut list = String::from("[");
    for r in results {
        let mut used: Vec<&str> = pairs.iter().flat_map(|(a, b)| [*a, *b]).collect();
        used.sort();
        used.dedup();
        let _ = write!(data, "\"{}\":{{", esc(&r.stem));
        for u in &used {
            if let Some(c) = r.candidates.iter().find(|c| c.id == *u) {
                let _ = write!(data, "\"{}\":\"{}\",", u, img(&c.view, edge));
            }
        }
        data.push_str("},");
        for (a, b) in &pairs {
            let _ = write!(list, "[\"{}\",\"{a}\",\"{b}\"],", esc(&r.stem));
        }
    }
    data.push('}');
    list.push(']');
    let body = format!(
        r#"{head}<section><div class=card>Pick the better photograph of each pair — the algorithms are hidden and sides are random. Your picks stay on this phone; tap <b>Results</b> any time to see the tally and copy it back.</div>
<div class=card><div id=prog class=dim></div><div class=pair><img id=L><img id=R></div>
<div class=ab><button onclick="pick(0)">Left better</button><button onclick="pick(2)">About the same</button><button onclick="pick(1)">Right better</button></div>
<div class=ab><button onclick="back()">Back</button><button onclick="results()">Results</button></div></div>
<div class=card id=res style=display:none></div></section>
<script>
const IMG={data}, PAIRS={list}, KEY='luma-ab-{id}';
let seed=0;for(const ch of KEY)seed=(seed*31+ch.charCodeAt(0))>>>0;
function rnd(){{seed=(seed*1664525+1013904223)>>>0;return seed/4294967296}}
const order=PAIRS.map((p,i)=>[rnd(),i,rnd()<0.5]).sort((a,b)=>a[0]-b[0]);
let picks={{}};try{{picks=JSON.parse(localStorage.getItem(KEY)||'{{}}')}}catch(e){{}}
let i=0;while(i<order.length&&picks[order[i][1]]!==undefined)i++;
function draw(){{if(i>=order.length){{document.getElementById('prog').textContent='All '+order.length+' pairs done.';results();return}}
const [_,k,swap]=order[i];const [s,a,b]=PAIRS[k];const l=swap?b:a,r=swap?a:b;
document.getElementById('L').src=IMG[s][l];document.getElementById('R').src=IMG[s][r];
document.getElementById('prog').textContent='Pair '+(i+1)+' of '+order.length+' · photo '+s;}}
function save(){{try{{localStorage.setItem(KEY,JSON.stringify(picks))}}catch(e){{}}}}
function pick(v){{if(i>=order.length)return;const [_,k,swap]=order[i];const [s,a,b]=PAIRS[k];
picks[k]=v==2?'same':((v==0)!=swap?a:b);save();i++;draw()}}
function back(){{if(i>0){{i--;delete picks[order[i][1]];save();draw()}}}}
function results(){{const t={{}};const rows=[];for(const k in picks){{const [s,a,b]=PAIRS[k];const key=a+' vs '+b;t[key]=t[key]||{{}};t[key][picks[k]]=(t[key][picks[k]]||0)+1;rows.push([s,a,b,picks[k]])}}
let h='<h3>Tally</h3><table><tr><th>pair</th><th>wins</th></tr>';for(const k in t){{h+='<tr><td>'+k+'</td><td>'+Object.entries(t[k]).map(e=>e[0]+': '+e[1]).join(' · ')+'</td></tr>'}}
h+='</table><h3>Copy and send back</h3><textarea id=out>'+JSON.stringify({{experiment:'{id}',picks:rows}})+'</textarea><div class=ab><button onclick="navigator.clipboard&&navigator.clipboard.writeText(document.getElementById(\'out\').value)">Copy</button></div>';
const el=document.getElementById('res');el.innerHTML=h;el.style.display='block'}}
draw();
</script>"#,
        head = header(exp, "Luma Photography — blind A/B"),
        data = data,
        list = list,
        id = esc(&exp.id),
    );
    page("Luma Photography — blind A/B", &body)
}

pub fn write_all(out: &Path, exp: &Experiment, results: &[PhotoResult], mobile: bool) -> Result<(), String> {
    let w = |name: &str, html: String| fs::write(out.join(name), html).map_err(|e| e.to_string());
    // linked
    fs::create_dir_all(out.join("photos")).map_err(|e| e.to_string())?;
    let root = linked("");
    let up = linked("../");
    let mut body = header(exp, "Luma Photography — Research Lab");
    body.push_str("<section>");
    body.push_str(&legend(exp));
    body.push_str(&summary(exp, results));
    body.push_str("<div class=card><a href=\"ab.html\">Blind A/B comparison →</a></div>");
    for r in results {
        body.push_str(&photo_card(r, &root, 0, Some(&format!("photos/{}.html", r.stem))));
    }
    body.push_str("</section>");
    w("index.html", page("Luma Photography — Research Lab", &body))?;
    for r in results {
        let b = format!(
            "{}<section><a href=\"../index.html\">← all photographs</a>{}{}</section>",
            header(exp, &r.stem),
            photo_card(r, &up, 0, None),
            photo_detail(r, exp, &up, 0, 0)
        );
        fs::write(out.join("photos").join(format!("{}.html", r.stem)), page(&r.stem, &b)).map_err(|e| e.to_string())?;
    }
    w("ab.html", ab_page(exp, results, &root, 0))?;
    if !mobile {
        return Ok(());
    }
    // self-contained, one file per photo set (sizes stay phone-friendly)
    let emb = embedded(out);
    let mut sets: Vec<String> = results.iter().map(|r| r.photo.set.clone()).collect();
    sets.sort();
    sets.dedup();
    for set in &sets {
        let all: Vec<&PhotoResult> = results.iter().filter(|r| &r.photo.set == set).collect();
        let chunks: Vec<&[&PhotoResult]> = all.chunks(10).collect();
        for (ci, rs) in chunks.iter().enumerate() {
        let part = if chunks.len() > 1 { format!(" (part {} of {})", ci + 1, chunks.len()) } else { String::new() };
        let mut b = header(exp, &format!("Luma Photography — {set} set{part}"));
        b.push_str("<section>");
        b.push_str(&legend(exp));
        let owned: Vec<PhotoResult> = rs.iter().map(|r| (*r).clone()).collect();
        b.push_str(&summary(exp, &owned));
        b.push_str("<div class=card><b>Photographs</b><br>");
        for r in rs.iter() {
            let _ = write!(b, "<a href=\"#d-{0}\">{0}</a> · ", esc(&r.stem));
        }
        b.push_str("</div>");
        for r in rs.iter() {
            let _ = write!(b, "<div id=\"d-{}\"></div>", esc(&r.stem));
            b.push_str(&photo_detail(r, exp, &emb, 820, 300));
        }
        b.push_str("</section>");
        let name = if chunks.len() > 1 { format!("mobile-{set}-{}.html", ci + 1) } else { format!("mobile-{set}.html") };
        w(&name, page(&format!("Luma Photography — {set}{part}"), &b))?;
        }
    }
    w("mobile-ab.html", ab_page(exp, results, &emb, 820))?;
    Ok(())
}
