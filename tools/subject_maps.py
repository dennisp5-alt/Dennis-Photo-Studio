#!/usr/bin/env python3
"""Select Subject / Select Sky maps for test photos, made the way the Android app makes them.

    python3 -I subject_maps.py MODELDIR photo.jpg...   ->  photo.subject, photo.sky

MODELDIR holds segformer_b0_ade.onnx, u2netp_salient.onnx and modnet_portrait.onnx (unzip them
from a LumaWorks APK's assets/). Each output is a square grid of probabilities (u8 0..255, side =
sqrt(length)) over the uncropped photo stretched to a square — the frame stored masks use. A
`photo.subjectsrc` says where the subject came from (person / object / scene). A missing file means the app would find no subject / no sky. The app's guided edge refinement is
not reproduced: edges here are softer, which only matters for the look of a mask edge.

Mirrors SemanticMasker.segment: people → MODNet matte kept to where the scene model saw people;
other subjects → U2-Netp saliency unless it is only part of an object the scene model outlined;
otherwise the most central scene class that is not scenery.
"""
import sys, os
import numpy as np
from PIL import Image
import onnxruntime as ort

SKY, PERSON, ANIMAL = 2, 12, 126
EXCLUDED = {0, 1, 2, 3, 5, 6, 8, 9, 11, 13, 21, 26, 29, 46, 52, 54}
MEAN = np.array([0.485, 0.456, 0.406], np.float32)
STD = np.array([0.229, 0.224, 0.225], np.float32)


def norm(im):
    a = np.asarray(im, np.float32) / 255.0
    return ((a - MEAN) / STD).transpose(2, 0, 1)[None]


def resize(plane, w, h):
    return np.asarray(Image.fromarray(plane.astype(np.float32), mode="F").resize((w, h), Image.BILINEAR))


def segformer(sess, im, letterbox):
    if letterbox:
        W, H = im.size
        if W >= H:
            w, h = 512, max(1, min(512, round(H * 512 / W)))
        else:
            h, w = 512, max(1, min(512, round(W * 512 / H)))
        sq = Image.new("RGB", (512, 512), (0x77, 0x77, 0x77))
        left, top = (512 - w) // 2, (512 - h) // 2
        sq.paste(im.resize((w, h), Image.BILINEAR), (left, top))
    else:
        sq, left, top, w, h = im.resize((512, 512), Image.BILINEAR), 0, 0, 512, 512
    out = sess.run(None, {"pixel_values": norm(sq)})[0][0]  # 150 x 128 x 128
    side = out.shape[1]
    # crop the photo's part of the grid and stretch it back over a side x side square
    x0, x1 = left * side / 512, (left + w) * side / 512
    y0, y1 = top * side / 512, (top + h) * side / 512
    xs = np.clip(x0 + (np.arange(side) + 0.5) * (x1 - x0) / side - 0.5, 0, side - 1)
    ys = np.clip(y0 + (np.arange(side) + 0.5) * (y1 - y0) / side - 0.5, 0, side - 1)
    xi, yi = np.floor(xs).astype(int), np.floor(ys).astype(int)
    xj, yj = np.minimum(xi + 1, side - 1), np.minimum(yi + 1, side - 1)
    tx, ty = (xs - xi)[None, None, :], (ys - yi)[None, :, None]
    top_ = out[:, yi][:, :, xi] * (1 - tx) + out[:, yi][:, :, xj] * tx
    bot_ = out[:, yj][:, :, xi] * (1 - tx) + out[:, yj][:, :, xj] * tx
    return top_ * (1 - ty) + bot_ * ty


def margins(scores, label):
    other = np.delete(scores, label, axis=0).max(axis=0)
    return np.clip(scores[label] - other, -12, 12)


def subject(models, im):
    scores = segformer(models["seg"], im, True)
    side = scores.shape[1]
    best = scores.argmax(0)
    counts = np.bincount(best.ravel(), minlength=150)
    c = best[side // 5: 4 * side // 5, side // 4: 3 * side // 4]
    centre = np.bincount(c.ravel(), minlength=150)
    if counts[PERSON] >= side * side / 250:
        legacy = PERSON
    else:
        cand = [k for k in range(150) if k not in EXCLUDED and counts[k] < side * side * 0.8]
        k = max(cand, key=lambda k: centre[k])
        legacy = k if centre[k] > side * side / 180 else None
    label = None
    if legacy is not None:
        total = side * side
        mv, mc = max(16, total / 450), max(6, total / 1600)
        cands = [k for k in (PERSON, ANIMAL) if counts[k] >= mv and centre[k] >= mc]
        label = legacy if not cands else cands[0] if len(cands) == 1 else (
            ANIMAL if centre[ANIMAL] > centre[PERSON] * 1.6 else PERSON)
        if counts[label] < side * side / 500:
            label = None
    m = margins(scores, label) if label is not None else None
    if label == PERSON:
        W, H = im.size
        s = 512 / min(W, H)
        mw, mh = max(32, round(W * s) // 32 * 32), max(32, round(H * s) // 32 * 32)
        a = np.asarray(im.resize((mw, mh), Image.BILINEAR), np.float32) / 127.5 - 1
        alpha = np.clip(models["matte"].run(None, {models["matte"].get_inputs()[0].name: a.transpose(2, 0, 1)[None]})[0][0, 0], 0, 1)
        person = (m > 0).sum()
        al = resize(alpha, side, side)
        if person >= side * side / 12 and (al[m > 0] > 0.5).sum() >= person * 0.75:
            support = (m > -2).astype(np.float32)
            from scipy.ndimage import maximum_filter, uniform_filter
            support = uniform_filter(uniform_filter(maximum_filter(support, 7), 3), 3)
            return resize(alpha, 512, 512) * resize(support, 512, 512), "person matte"
        return 1 / (1 + np.exp(-m)), "person (scene)"
    sal = models["sal"].run(None, {models["sal"].get_inputs()[0].name: norm(im.resize((320, 320), Image.BILINEAR))})[0][0, 0]
    lo, hi = sal.min(), sal.max()
    salient = None
    if hi >= 0.5 and hi - lo > 1e-4:
        sal = np.clip((sal - lo) / (hi - lo), 0, 1)
        area = (sal > 0.5).mean()
        ok = 0.004 <= area <= 0.85
        if ok and m is not None and (m > 0).mean() > 0:
            mm = resize(m, 320, 320)
            inside = ((sal > 0.5) & (mm > 0)).sum()
            if inside >= (sal > 0.5).sum() * 0.6 and area * 4 < (m > 0).mean():
                ok = False
        salient = sal if ok else None
    if salient is not None:
        return salient, "salient object"
    if m is not None:
        return 1 / (1 + np.exp(-m)), f"scene class {label}"
    return None, "none"


def sky(models, im):
    scores = segformer(models["seg"], im, False)
    m = margins(scores, SKY)
    if ((scores.argmax(0) == SKY).sum()) < m.size / 500:
        return None
    return 1 / (1 + np.exp(-m))


def save(path, p):
    if p is None:
        if os.path.exists(path):
            os.remove(path)
        return
    side = p.shape[0]
    open(path, "wb").write((np.clip(p, 0, 1) * 255 + 0.5).astype(np.uint8).tobytes())


def main():
    d = sys.argv[1]
    opts = ort.SessionOptions()
    opts.intra_op_num_threads = 4
    models = {
        "seg": ort.InferenceSession(os.path.join(d, "segformer_b0_ade.onnx"), opts),
        "sal": ort.InferenceSession(os.path.join(d, "u2netp_salient.onnx"), opts),
        "matte": ort.InferenceSession(os.path.join(d, "modnet_portrait.onnx"), opts),
    }
    for path in sys.argv[2:]:
        from PIL import ImageOps
        im = ImageOps.exif_transpose(Image.open(path)).convert("RGB")
        p, how = subject(models, im)
        base = os.path.splitext(path)[0]
        save(base + ".subject", p)
        src = "person" if how.startswith("person") else "object" if how.startswith("salient") or how == "scene class 126" else "scene"
        if p is not None:
            open(base + ".subjectsrc", "w").write(src)
        save(base + ".sky", sky(models, im))
        cov = 0 if p is None else float((p > 0.5).mean())
        print(f"{os.path.basename(path)}: subject {how} {cov:.0%}, sky {'yes' if os.path.exists(base + '.sky') else 'no'}")


if __name__ == "__main__":
    main()
