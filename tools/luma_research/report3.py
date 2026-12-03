"""Mobile HTML reports for research round 3 (self-contained, images embedded). Private: contains personal photos."""
import json, os, sys, io, base64, statistics as st, collections, html
from PIL import Image

out = sys.argv[1]
R = json.load(open(os.path.join(out, "results.json")))
SHOW = ["A", "B", "G", "J", "C", "D", "E", "F"]
ALL = ["B", "G", "J", "C", "C2", "D", "D2", "E", "E2", "F", "F2"]
NAMES = {}
for r in R:
    for c, v in r["cands"].items():
        NAMES[c] = v["name"]
NAMES["A"] = "Original"

def uri(path, width, q=78):
    im = Image.open(path).convert("RGB")
    if im.width > width:
        im = im.resize((width, round(im.height * width / im.width)), Image.LANCZOS)
    b = io.BytesIO(); im.save(b, "JPEG", quality=q)
    return "data:image/jpeg;base64," + base64.b64encode(b.getvalue()).decode()

CSS = """<style>body{font:15px/1.4 -apple-system,Roboto,sans-serif;margin:0;background:#111;color:#eee}
h1{font-size:20px;margin:12px}h2{font-size:17px;margin:18px 12px 6px}.p{border-top:1px solid #333;padding:6px 0}
.g{display:grid;grid-template-columns:1fr;gap:10px;padding:0 8px}.c{background:#1c1c1c;border-radius:8px;overflow:hidden}
.c img{width:100%;display:block}.t{padding:6px 8px;font-size:13px}.b{display:inline-block;padding:1px 7px;border-radius:9px;font-weight:600;font-size:12px}
.pass{background:#1e6b34}.warn{background:#8a6d12}.reject{background:#8b1f1f}.cr{display:grid;grid-template-columns:repeat(4,1fr);gap:4px;padding:0 8px}
.cr div{font-size:11px;text-align:center}.cr img{width:100%}table{border-collapse:collapse;margin:8px;font-size:12px}td,th{border:1px solid #333;padding:3px 5px;text-align:right}
th{background:#222}td:first-child,th:first-child{text-align:left}.n{color:#aaa;font-size:12px;padding:0 12px}a{color:#9cf}</style>"""

def badge(q):
    return f'<span class="b {q["verdict"]}">{q["verdict"]}</span>'

def nums(q):
    return (f'ΔE {q["delta_e"]:.1f} · colour ×{q["chroma_ratio"]:.2f} · contrast ×{q["contrast_ratio"]:.2f} · '
            f'noise ×{q["noise_ratio"]:.2f} · halos ×{q["halo_ratio"]:.2f} · hue {q["hue_shift"]:.1f}°'
            + (f' · skin {q["skin_hue"]:.1f}°' if q.get("skin_hue") is not None else "")
            + f' · new clip {q["new_white_clip"]*100:.2f}/{q["new_black_clip"]*100:.2f} %')

def adj(a):
    if not a: return ""
    keys = [("exposure", "Exp", "{:+.2f}"), ("contrast", "Con", "{:+.0f}"), ("highlights", "Hi", "{:+.0f}"), ("shadows", "Sh", "{:+.0f}"),
            ("whites", "Wh", "{:+.0f}"), ("blacks", "Bl", "{:+.0f}"), ("temp", "Temp", "{:.0f}"), ("vibrance", "Vib", "{:+.0f}"),
            ("texture", "Tex", "{:+.0f}"), ("clarity", "Cla", "{:+.0f}"), ("dehaze", "Dhz", "{:+.0f}"), ("sharpen_amount", "Shp", "{:.0f}")]
    s = [f"{n} {f.format(a[k])}" for k, n, f in keys if k in a and a[k] not in (0, None)]
    m = a.get("masks") or []
    return " · ".join(s) + (f" · {len(m)} masks" if m else "")

def photo_block(r):
    d = os.path.join(out, "img", r["stem"])
    sc = r["scene"]
    ev = [f'median luma {sc["median_luma"]:.2f}', f'noise {sc["noise"]:.1f}', f'edge overshoot {sc["overshoot"]:.2f}',
          f'sky {sc["sky_cover"]*100:.0f} %', f'subject: {sc["subject_src"] or "none"}']
    h = [f'<div class="p"><h2>{r["stem"]} <span class="n">{r["set"]} · {", ".join(r["tags"])}</span></h2>',
         f'<div class="n">Evidence: {" · ".join(ev)}</div><div class="g">']
    for c in SHOW:
        p = os.path.join(d, c + ".jpg")
        if not os.path.exists(p): continue
        if c == "A":
            h.append(f'<div class="c"><img src="{uri(p, 640)}"><div class="t"><b>A · Original</b></div></div>')
            continue
        v = r["cands"][c]; q = v["q"]
        why = "; ".join(q["rejects"] + q["warnings"])
        par = adj(r.get("lab", {}).get({"B": "B", "G": "D"}.get(c, "x"))) if c in ("B", "G") else \
            ", ".join(f"{k} {vv}" for k, vv in v["params"].items())
        h.append(f'<div class="c"><img src="{uri(p, 640)}"><div class="t"><b>{c} · {html.escape(v["name"])}</b> {badge(q)}<br>'
                 f'{nums(q)}<br><span class="n" style="padding:0">{html.escape(par)}</span>'
                 + (f'<br><i>{html.escape(why)}</i>' if why else "") + "</div></div>")
    h.append("</div>")
    for k, reason in enumerate(r.get("crop_reasons", [])):
        h.append(f'<div class="n">Native-resolution crop: {html.escape(reason)}</div><div class="cr">')
        for c in SHOW:
            p = os.path.join(d, f"{c}_crop{k}.jpg")
            if os.path.exists(p):
                h.append(f'<div><img src="{uri(p, 300, 82)}">{c}</div>')
        h.append("</div>")
    h.append("</div>")
    return "".join(h)

def summary():
    rows = []
    for sets, label in ((("dev", "validation"), "Tuning photos (55)"), (("heldout",), "Held-out (18)")):
        rs = [r for r in R if r["set"] in sets]
        rows.append(f"<h2>{label}</h2><table><tr><th>Candidate</th><th>pass</th><th>warn</th><th>reject</th><th>ΔE</th><th>colour ×</th><th>contrast ×</th><th>noise ×</th><th>halos ×</th><th>hue °</th><th>ms</th></tr>")
        for c in ALL:
            qs = [r["cands"][c]["q"] for r in rs if c in r["cands"]]
            if not qs: continue
            v = collections.Counter(q["verdict"] for q in qs)
            m = lambda k: st.median(q[k] for q in qs)
            ms = [r["cands"][c]["ms"] for r in rs if c in r["cands"] and r["cands"][c]["ms"] is not None]
            rows.append(f'<tr><td>{c} {html.escape(NAMES[c])}</td><td>{v["pass"]}</td><td>{v["warn"]}</td><td>{v["reject"]}</td>'
                        f'<td>{m("delta_e"):.1f}</td><td>{m("chroma_ratio"):.2f}</td><td>{m("contrast_ratio"):.2f}</td><td>{m("noise_ratio"):.2f}</td>'
                        f'<td>{m("halo_ratio"):.2f}</td><td>{m("hue_shift"):.1f}</td><td>{(st.median(ms) if ms else 0):.0f}</td></tr>')
        rows.append("</table>")
    # rejection reasons
    rows.append("<h2>Why candidates were rejected (all 73)</h2><table><tr><th>Candidate</th><th>reasons</th></tr>")
    for c in ALL:
        cnt = collections.Counter()
        for r in R:
            if c in r["cands"]:
                for x in r["cands"][c]["q"]["rejects"]:
                    cnt[x.split(" ")[0] + (" " + x.split(" ")[1] if x.startswith("new") else "")] += 1
        rows.append(f"<tr><td>{c}</td><td style='text-align:left'>{html.escape(', '.join(f'{k} {n}' for k, n in cnt.most_common()))}</td></tr>")
    rows.append("</table>")
    # scene types
    groups = {"night / low light": ("night", "dusk", "blue-hour", "moonlight"), "portraits": ("portrait",),
              "sunset / golden hour": ("sunset", "golden-hour", "backlit"), "landscape / daylight": ("landscape", "daylight", "flowers", "clouds", "water")}
    rows.append("<h2>Rejected by scene type (all 73)</h2><table><tr><th>Candidate</th>" + "".join(f"<th>{g}</th>" for g in groups) + "</tr>")
    for c in ALL:
        cells = []
        for g, tg in groups.items():
            rs = [r for r in R if c in r["cands"] and any(t in r["tags"] for t in tg)]
            n = sum(r["cands"][c]["q"]["verdict"] == "reject" for r in rs)
            cells.append(f"<td>{n}/{len(rs)}</td>")
        rows.append(f"<tr><td>{c}</td>{''.join(cells)}</tr>")
    rows.append("</table>")
    jstat = collections.Counter(r["cands"]["J"]["params"]["local"].split(":")[0].split(" ")[0] for r in R if "J" in r["cands"])
    rows.append(f'<p class="n">J local-contrast step: {dict(jstat)}</p>')
    return "".join(rows)

notes = open(os.path.join(out, "notes.html")).read() if os.path.exists(os.path.join(out, "notes.html")) else ""
open(os.path.join(out, "mobile-summary.html"), "w").write(
    f"<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><title>Luma round 3 summary</title>{CSS}"
    f"<h1>Luma Photography · research round 3 — algorithm comparison</h1>{notes}{summary()}")
for setname in ("heldout", "dev", "validation"):
    rs = [r for r in R if r["set"] == setname]
    for i in range(0, len(rs), 8):
        part = rs[i:i + 8]
        fn = f"mobile-{setname}-{i // 8 + 1}.html"
        open(os.path.join(out, fn), "w").write(
            f"<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><title>{fn}</title>{CSS}"
            f"<h1>Round 3 · {setname} {i + 1}–{i + len(part)}</h1>"
            f"<p class=n>A original · B LumaWorks beta.9 · G Luma Smart Auto · J G + gated local contrast · C percentile levels · "
            f"D SimpleWB + CLAHE · E protected Gray World + CLAHE · F Retinex. Crops are native resolution.</p>"
            + "".join(photo_block(r) for r in part))
        print(fn, os.path.getsize(os.path.join(out, fn)) // 1024, "KB")
