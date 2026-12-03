"""Luma Photography — research round 3: established algorithms vs LumaWorks and Luma Smart Auto.

Candidates (addendum 2026-12-03):
  A original · B LumaWorks beta.9 (Rust lab) · C linked percentile levels · D SimpleWB + LAB-L CLAHE
  E protected Gray World + blended LAB-L CLAHE · F controlled Retinex (+ optional CLAHE)
  G Luma parametric Smart Auto, g2-balanced (Rust lab) · J G + scene-gated local CLAHE, accepted only
  when the inspector finds no harm.  H (IAT/Paris) and I (AutoLevels) are reported separately.

Everything runs in float32 (one 8-bit quantisation at the end). The same inspector measures every candidate.
Usage: python3 round3.py LIBRARY_DIR LAB_FULL_DIR OUT_DIR [--only a,b]
"""
import json, os, sys, time, resource, base64, io
import numpy as np
import cv2
from PIL import Image

# ---------------------------------------------------------------- colour helpers
def s2l(x):
    return np.where(x <= 0.04045, x / 12.92, ((x + 0.055) / 1.055) ** 2.4).astype(np.float32)

def l2s(x):
    x = np.clip(x, 0, 1)
    return np.where(x <= 0.0031308, x * 12.92, 1.055 * x ** (1 / 2.4) - 0.055).astype(np.float32)

def oklab(lin):
    M1 = np.array([[0.4122214708, 0.5363325363, 0.0514459929], [0.2119034982, 0.6806995451, 0.1073969566],
                   [0.0883024619, 0.2817188376, 0.6299787005]], np.float32)
    M2 = np.array([[0.2104542553, 0.7936177850, -0.0040720468], [1.9779984951, -2.4285922050, 0.4505937099],
                   [0.0259040371, 0.7827717662, -0.8086757660]], np.float32)
    lms = np.cbrt(np.maximum(lin @ M1.T, 0))
    return lms @ M2.T

def luma(srgb):
    return srgb[..., 0] * 0.2126 + srgb[..., 1] * 0.7152 + srgb[..., 2] * 0.0722

def to8(x):
    return (np.clip(x, 0, 1) * 255 + 0.5).astype(np.uint8)

# ---------------------------------------------------------------- operators
def clahe_L(srgb, clip=1.5, grid=8, blend=0.15, weight=None):
    """CLAHE on CIELAB L only (16-bit), blended; a, b untouched. weight: per-pixel 0..1 (e.g. not-sky)."""
    lab = cv2.cvtColor(srgb.astype(np.float32), cv2.COLOR_RGB2LAB)  # L 0..100
    L16 = np.clip(lab[..., 0] / 100 * 65535, 0, 65535).astype(np.uint16)
    c = cv2.createCLAHE(clipLimit=clip, tileGridSize=(grid, grid)).apply(L16).astype(np.float32) / 65535 * 100
    w = blend if weight is None else blend * weight
    lab[..., 0] = lab[..., 0] * (1 - w) + c * w
    return np.clip(cv2.cvtColor(lab, cv2.COLOR_LAB2RGB), 0, 1)

def clip_frac(srgb):
    mx = srgb.max(-1)
    return float((mx >= 0.996).mean()), float((mx <= 0.008).mean())

def cand_C(srgb, lo_p=0.1, hi_p=99.9, allow=0.001):
    """Linked-channel percentile levels (one gain/offset for R, G, B), with a new-clipping allowance and
    limits so low-key and high-key photographs are not stretched to a full range."""
    w0, b0 = clip_frac(srgb)
    lo = float(np.percentile(srgb, lo_p)); hi = float(np.percentile(srgb, hi_p))
    lo = min(lo, 0.06); hi = max(hi, 0.75)
    def ap(h):
        return np.clip((srgb - lo) / (h - lo), 0, 1)
    h = hi
    for _ in range(20):  # raise the white point until new clipping fits the allowance
        y = ap(h); w, _b = clip_frac(y)
        if w - w0 <= allow or h >= 1.0: break
        h = min(1.0, h + 0.01)
    y = ap(h)
    _w, b = clip_frac(y)
    if b - b0 > allow:
        lo2 = lo
        for _ in range(20):
            lo2 *= 0.8
            y = np.clip((srgb - lo2) / (h - lo2), 0, 1)
            if clip_frac(y)[1] - b0 <= allow: break
    return y, {"black": round(lo, 4), "white": round(h, 4)}

def cand_D(srgb, blend=0.15, clip=1.5, grid=8):
    """OpenCV SimpleWB (per-channel stretch, reference) + LAB-L CLAHE blend."""
    bgr = np.ascontiguousarray(np.clip(srgb[..., ::-1], 0, 1).astype(np.float32))
    wb = cv2.xphoto.createSimpleWB()
    wb.setInputMin(0.0); wb.setInputMax(1.0); wb.setOutputMin(0.0); wb.setOutputMax(1.0)
    out = np.clip(wb.balanceWhite(bgr)[..., ::-1], 0, 1)
    return clahe_L(out, clip, grid, blend), {"wb": "SimpleWB", "clahe": f"{clip}/{grid}x{grid}/{blend}"}

def protected_grayworld_gains(srgb, sat_thr=0.25, cap=0.08):
    lin = s2l(srgb)
    mx, mn = lin.max(-1), lin.min(-1)
    sat = np.where(mx > 1e-4, (mx - mn) / np.maximum(mx, 1e-4), 0)
    m = (mx < 0.92) & (mx > 0.02) & (sat < sat_thr)
    if m.mean() < 0.02:
        return np.ones(3, np.float32), float(m.mean())
    mean = lin[m].mean(0)
    g = mean.mean() / np.maximum(mean, 1e-6)
    g = g / (0.2126 * g[0] + 0.7152 * g[1] + 0.0722 * g[2])
    return np.clip(g, 1 - cap, 1 + cap).astype(np.float32), float(m.mean())

def cand_E(srgb, wb_blend=0.35, blend=0.15, clip=1.5, grid=8):
    """Protected Gray World (no clipped, dark or saturated pixels; gains capped ±8 %, 35 % blend) + CLAHE."""
    g, cover = protected_grayworld_gains(srgb)
    g = 1 + wb_blend * (g - 1)
    out = l2s(s2l(srgb) * g)
    return clahe_L(out, clip, grid, blend), {"gains": [round(float(v), 3) for v in g], "neutral_cover": round(cover, 3),
                                           "clahe": f"{clip}/{grid}x{grid}/{blend}"}

def cand_F(srgb, alpha=0.35, clahe=0.0):
    """Controlled multiscale Retinex on luminance: illumination = mean of log-Gaussian estimates at three
    scales; gain = (target / illumination)^alpha, limited to 0.7..2.2, applied to linear RGB (hue kept)."""
    lin = s2l(srgb)
    Y = np.maximum(lin @ np.array([0.2126, 0.7152, 0.0722], np.float32), 1e-4)
    logY = np.log(Y)
    h, w = logY.shape
    k = 4  # illumination is smooth: estimate it at a quarter of the size
    small = cv2.resize(logY, (w // k, h // k), interpolation=cv2.INTER_AREA)
    long = max(small.shape)
    ill = np.zeros_like(small)
    for f in (0.01, 0.04, 0.12):
        ill += cv2.GaussianBlur(small, (0, 0), max(0.8, f * long))
    ill = np.exp(cv2.resize(ill / 3, (w, h), interpolation=cv2.INTER_LINEAR))
    target = float(np.clip(np.exp(logY.mean()), 0.10, 0.22))
    gain = np.clip((target / ill) ** alpha, 0.7, 2.2)
    out = lin * gain[..., None]
    # soft shoulder so lifted highlights do not clip
    out = out / (1 + np.maximum(out - 0.8, 0) * 1.25)
    y = l2s(out)
    if clahe > 0:
        y = clahe_L(y, 1.5, 8, clahe)
    return y, {"alpha": alpha, "target": round(target, 3), "clahe": clahe}

# ---------------------------------------------------------------- inspector
def blur(p, s):
    return cv2.GaussianBlur(p, (0, 0), s)

def detail(orig_crops, new_crops):
    """Fine detail, halo and noise ratios on native-resolution crops (lists of HxWx3 arrays)."""
    acc = {"fine": [0, 0], "halo": [0, 0], "noise": [0, 0]}
    for o, n in zip(orig_crops, new_crops):
        L0, L1 = oklab(s2l(o))[..., 0], oklab(s2l(n))[..., 0]
        f0, f1 = np.abs(L0 - blur(L0, 1.0)), np.abs(L1 - blur(L1, 1.0))
        e0, e1 = np.abs(blur(L0, 1.0) - blur(L0, 4.0)), np.abs(blur(L1, 1.0) - blur(L1, 4.0))
        g = np.hypot(cv2.Sobel(blur(L0, 1.5), cv2.CV_32F, 1, 0), cv2.Sobel(blur(L0, 1.5), cv2.CV_32F, 0, 1))
        strong = g > np.percentile(g, 97)
        near = cv2.dilate(strong.astype(np.uint8), np.ones((9, 9), np.uint8)).astype(bool) & ~strong
        flat = g < np.percentile(g, 35)
        for k, a, b, m in (("fine", f0, f1, None), ("halo", e0, e1, near), ("noise", f0, f1, flat)):
            if m is None: acc[k][0] += a.sum(); acc[k][1] += b.sum()
            elif m.any(): acc[k][0] += a[m].sum(); acc[k][1] += b[m].sum()
    return {k + "_ratio": float(v[1] / max(v[0], 1e-9)) for k, v in acc.items()}

def measures(orig, new, people_mask=None, det=None):
    lo, ln = oklab(s2l(orig)), oklab(s2l(new))
    L0, L1 = lo[..., 0], ln[..., 0]
    C0, C1 = np.hypot(lo[..., 1], lo[..., 2]), np.hypot(ln[..., 1], ln[..., 2])
    w0, b0 = clip_frac(orig); w1, b1 = clip_frac(new)
    m = (C0 > 0.03) & (C1 > 0.03)
    dh = np.abs((np.degrees(np.arctan2(ln[..., 2], ln[..., 1])) - np.degrees(np.arctan2(lo[..., 2], lo[..., 1])) + 180) % 360 - 180)
    hue = float((dh[m] * C0[m]).sum() / max(C0[m].sum(), 1e-6)) if m.any() else 0.0
    skin = None
    if people_mask is not None:
        mm = m & (people_mask > 0.5)
        if mm.sum() > 200:
            skin = float((dh[mm] * C0[mm]).sum() / C0[mm].sum())
    def fine(L): return np.abs(L - blur(L, 1.0))
    def med(L): return np.abs(blur(L, 1.0) - blur(L, 4.0))
    f0, f1 = fine(L0), fine(L1)
    e0, e1 = med(L0), med(L1)
    gx = cv2.Sobel(blur(L0, 1.5), cv2.CV_32F, 1, 0); gy = cv2.Sobel(blur(L0, 1.5), cv2.CV_32F, 0, 1)
    g = np.hypot(gx, gy)
    strong = g > np.percentile(g, 97)
    near = cv2.dilate(strong.astype(np.uint8), np.ones((9, 9), np.uint8)).astype(bool) & ~strong
    flat = g < np.percentile(g, 35)
    r = lambda a, b, msk: float(b[msk].mean() / max(a[msk].mean(), 1e-6)) if msk.any() else 1.0
    q = {
        "new_white_clip": max(0.0, w1 - w0), "new_black_clip": max(0.0, b1 - b0),
        "hue_shift": hue, "skin_hue": skin,
        "chroma_ratio": float(C1.mean() / max(C0.mean(), 1e-6)),
        "contrast_ratio": float(L1.std() / max(L0.std(), 1e-6)),
        "lightness_shift": float(L1.mean() - L0.mean()),
        "medium_ratio": float(e1.mean() / max(e0.mean(), 1e-6)),
        "delta_e": float(np.sqrt((L1 - L0) ** 2 + (ln[..., 1] - lo[..., 1]) ** 2 + (ln[..., 2] - lo[..., 2]) ** 2).mean() * 100),
    }
    rej, war = [], []
    def chk(name, v, rl, wl, fmt):
        if v is None: return
        if v > rl: rej.append(fmt % v)
        elif v > wl: war.append(fmt % v)
    chk("w", q["new_white_clip"] * 100, 0.6, 0.3, "new white clipping %.2f %%")
    chk("b", q["new_black_clip"] * 100, 1.2, 0.6, "new black clipping %.2f %%")
    chk("h", q["hue_shift"], 8, 4, "hue shift %.1f°")
    chk("s", skin, 5, 3, "skin hue shift %.1f°")
    if q["chroma_ratio"] > 1.45: war.append("colour ×%.2f" % q["chroma_ratio"])
    if q["delta_e"] < 1.0: war.append("barely visible edit (ΔE %.1f)" % q["delta_e"])
    q["rejects"], q["warnings"] = rej, war
    return q

def judge(q):
    rej, war = list(q["rejects"]), list(q["warnings"])
    def chk(v, rl, wl, fmt):
        if v > rl: rej.append(fmt % v)
        elif v > wl: war.append(fmt % v)
    chk(q["halo_ratio"], 1.8, 1.4, "halos ×%.2f")
    chk(q["fine_ratio"], 1.9, 1.5, "fine-detail energy ×%.2f")
    chk(q["noise_ratio"], 1.6, 1.3, "noise ×%.2f")
    q["rejects"], q["warnings"] = rej, war
    q["verdict"] = "reject" if rej else "warn" if war else "pass"
    return q

# ---------------------------------------------------------------- scene evidence (from the image)
def scene(srgb, stem, lib):
    Y = luma(srgb)
    med = float(np.median(Y))
    src = open(os.path.join(lib, stem + ".subjectsrc")).read().strip() if os.path.exists(os.path.join(lib, stem + ".subjectsrc")) else ""
    h, w = Y.shape
    def side(ext):
        p = os.path.join(lib, stem + ext)
        if not os.path.exists(p): return None
        a = np.frombuffer(open(p, "rb").read(), np.uint8)
        n = int(round(np.sqrt(a.size)))
        return cv2.resize(a.reshape(n, n).astype(np.float32) / 255, (w, h), interpolation=cv2.INTER_LINEAR)
    subj, sky = side(".subject"), side(".sky")
    L = oklab(s2l(srgb))[..., 0]
    g = np.hypot(cv2.Sobel(blur(L, 1.5), cv2.CV_32F, 1, 0), cv2.Sobel(blur(L, 1.5), cv2.CV_32F, 0, 1))
    flat = g < np.percentile(g, 35)
    noise = float(np.abs(L - blur(L, 1.0))[flat].mean() * 1000)
    # already-processed phone JPEG: strong overshoot next to edges (sharpening halo) relative to edge contrast
    strong = g > np.percentile(g, 97)
    near = cv2.dilate(strong.astype(np.uint8), np.ones((5, 5), np.uint8)).astype(bool) & ~strong
    overshoot = float(np.abs(L - blur(L, 2.0))[near].mean() / max(np.abs(L - blur(L, 2.0))[strong].mean(), 1e-6))
    return {"median_luma": med, "low_key": med < 0.22, "person": src == "person", "subject_src": src,
            "noise": noise, "noisy": noise > 9.0, "overshoot": overshoot,
            "sky_cover": float((sky > 0.5).mean()) if sky is not None else 0.0}, subj, sky

def cand_J(g_img, orig, sc, sky, people):
    """G plus a gated local-contrast step: CLAHE on L (blend 0.15) off the sky, skipped for low-key, noisy,
    portrait and already-sharpened photographs; kept only if the inspector finds no extra harm vs G."""
    why = []
    if sc["low_key"]: why.append("low-key/night")
    if sc["person"]: why.append("portrait")
    if sc["noisy"]: why.append("visible noise")
    if sc["overshoot"] > 0.62: why.append("already sharpened")
    if why:
        return g_img, {"local": "skipped: " + ", ".join(why)}
    weight = 1 - (sky if sky is not None else 0)
    j = clahe_L(g_img, 1.5, 8, 0.15, weight=np.clip(weight, 0, 1))
    qg = measures(orig, g_img, people); qg.update(detail([orig], [g_img])); judge(qg)
    qj = measures(orig, j, people); qj.update(detail([orig], [j])); judge(qj)
    if qj["halo_ratio"] > qg["halo_ratio"] * 1.12 or qj["noise_ratio"] > qg["noise_ratio"] * 1.12 or (qj["rejects"] and not qg["rejects"]):
        return g_img, {"local": "rejected by inspector (halo ×%.2f, noise ×%.2f vs G)" % (qj["halo_ratio"] / qg["halo_ratio"], qj["noise_ratio"] / qg["noise_ratio"])}
    return j, {"local": "accepted: CLAHE 1.5/8×8/0.15 off sky"}

# ---------------------------------------------------------------- run
CANDS = [
    ("C", "Percentile levels", lambda s, **k: cand_C(s)),
    ("C2", "Percentile levels 0.5/99.5", lambda s, **k: cand_C(s, 0.5, 99.5)),
    ("D", "SimpleWB + CLAHE 0.15", lambda s, **k: cand_D(s)),
    ("D2", "SimpleWB + CLAHE 0.35", lambda s, **k: cand_D(s, 0.35)),
    ("E", "Protected Gray World + CLAHE 0.15", lambda s, **k: cand_E(s)),
    ("E2", "Protected Gray World + CLAHE 2.0/0.30", lambda s, **k: cand_E(s, 0.35, 0.30, 2.0)),
    ("F", "Retinex α0.35", lambda s, **k: cand_F(s)),
    ("F2", "Retinex α0.5 + CLAHE 0.15", lambda s, **k: cand_F(s, 0.5, 0.15)),
]

def load_rgb(p):
    return np.asarray(Image.open(p).convert("RGB")).astype(np.float32) / 255

def main():
    lib, labdir, out = sys.argv[1:4]
    labres = {p["stem"]: p for p in json.load(open(os.path.join(labdir, "results.json")))}
    only = None
    if "--only" in sys.argv:
        only = set(sys.argv[sys.argv.index("--only") + 1].split(","))
    os.makedirs(os.path.join(out, "img"), exist_ok=True)
    manifest = json.load(open(os.path.join(lib, "library.json")))
    photos = [p for p in manifest["photos"] if p["set"] in ("dev", "validation", "heldout")]
    if only: photos = [p for p in photos if os.path.splitext(p["file"])[0] in only]
    results = []
    for i, ph in enumerate(photos):
        stem = os.path.splitext(ph["file"])[0]
        a = load_rgb(os.path.join(lib, ph["file"]))
        sc, subj, sky = scene(a, stem, lib)
        people = subj if (sc["person"] and subj is not None) else None
        rec = {"stem": stem, "set": ph["set"], "tags": ph["tags"], "people": ph["people"], "scene": sc, "cands": {}}
        d = os.path.join(out, "img", stem); os.makedirs(d, exist_ok=True)
        V = 1200
        sV = V / max(a.shape[:2])
        def view(im):
            return cv2.resize(im, (round(im.shape[1] * sV), round(im.shape[0] * sV)), interpolation=cv2.INTER_AREA) if sV < 1 else im
        lr = labres.get(stem)
        wins = lr["crop_windows"] if lr else [[0, 0, 384, 384]]
        def crops(im):
            return [im[y:y + h, x:x + w] for x, y, w, h in wins]
        aV = view(a)
        peopleV = cv2.resize(people, (aV.shape[1], aV.shape[0])) if people is not None else None
        skyV = cv2.resize(sky, (aV.shape[1], aV.shape[0])) if sky is not None else None
        views, crs = {"A": aV}, {"A": crops(a)}
        for cid, f in (("B", "B"), ("G", "D")):
            p = os.path.join(labdir, "img", stem, f + ".jpg")
            if os.path.exists(p):
                im = load_rgb(p)
                if im.shape[:2] != aV.shape[:2]:
                    im = cv2.resize(im, (aV.shape[1], aV.shape[0]), interpolation=cv2.INTER_AREA)
                views[cid] = im
                crs[cid] = [load_rgb(os.path.join(labdir, "img", stem, f"{f}_crop{k}.jpg")) for k in range(len(wins))]
                rec["cands"][cid] = {"name": {"B": "LumaWorks beta.9", "G": "Luma Smart Auto (g2-balanced)"}[cid], "params": {}, "ms": None}
        for cid, name, fn in CANDS:
            t = time.time()
            y, params = fn(a)
            rec["cands"][cid] = {"name": name, "params": params, "ms": round((time.time() - t) * 1000)}
            views[cid], crs[cid] = view(y), crops(y)
        if "G" in views:
            t = time.time()
            j, params = cand_J(views["G"], aV, sc, skyV, peopleV)
            views["J"] = j
            if params["local"].startswith("accepted"):
                crs["J"] = [clahe_L(c, 1.5, 8, 0.15) for c in crs["G"]]
            else:
                crs["J"] = crs["G"]
            rec["cands"]["J"] = {"name": "Luma Smart Auto + gated local contrast", "params": params, "ms": round((time.time() - t) * 1000)}
        Image.fromarray(to8(aV)).save(os.path.join(d, "A.jpg"), quality=88)
        for k, c in enumerate(crs["A"]):
            Image.fromarray(to8(c)).save(os.path.join(d, f"A_crop{k}.jpg"), quality=90)
        for cid in views:
            if cid == "A": continue
            q = measures(aV, views[cid], peopleV)
            q.update(detail(crs["A"], crs[cid]))
            judge(q)
            rec["cands"][cid]["q"] = q
            Image.fromarray(to8(views[cid])).save(os.path.join(d, cid + ".jpg"), quality=88)
            for k, c in enumerate(crs[cid]):
                Image.fromarray(to8(c)).save(os.path.join(d, f"{cid}_crop{k}.jpg"), quality=90)
        rec["crop_reasons"] = lr["crop_reasons"] if lr else ["top-left"]
        if lr:
            rec["lab"] = {c["id"]: c["adjustments"] for c in lr["candidates"] if c["id"] in ("B", "D")}
        results.append(rec)
        v = " ".join(f"{c}{rec['cands'][c]['q']['verdict'][0]}" for c in rec["cands"])
        print(f"[{i+1}/{len(photos)}] {stem} {v} rss {resource.getrusage(resource.RUSAGE_SELF).ru_maxrss//1024} MB", flush=True)
    json.dump(results, open(os.path.join(out, "results.json"), "w"), indent=1)

if __name__ == "__main__":
    main()
