# Research round 3 — established algorithms vs Luma Smart Auto (3 Dec 2026)

This round follows the *Simplified Auto Engine Research Addendum*: can established deterministic algorithms, or
small pretrained models, give professional automatic correction with less complexity than the parametric engine?

Library: 73 unedited photographs, 55 for tuning (dev + validation) and 18 held out. They are private and not in
git. Python/OpenCV research environment (`tools/luma_research/round3.py`). OpenCV is **not** added to the app. B and G are the Rust
Research Lab's renders of the app's own code. Every candidate is measured by the same inspector: OKLab clipping,
hue, skin hue (person mask), colour, contrast, ΔE on a 1200 px view, and fine detail, halos and noise on
native-resolution crops. Processing is float32 with a single 8-bit quantisation.

## Candidates

| id | method | settings |
|---|---|---|
| B | LumaWorks beta.9 Smart Auto | baseline |
| C / C2 | linked-channel percentile levels | 0.1/99.9 % (and 0.5/99.5); new clipping ≤ 0.1 pp; no stretch past black 0.06 / white 0.75 |
| D / D2 | OpenCV SimpleWB + LAB-L CLAHE | CLAHE 1.5, 8×8, blend 0.15 (0.35) |
| E / E2 | protected Gray World + LAB-L CLAHE | neutral pixels only (not clipped, dark or saturated, sat < 0.25); gains capped ±8 %, 35 % blend; CLAHE 1.5/8×8/0.15 (2.0/0.30) |
| F / F2 | controlled multiscale Retinex on luminance | 3 scales (1/4/12 % of the long edge); gain (target/illum)^0.35, limited to 0.7–2.2; soft shoulder (F2: α 0.5 + CLAHE 0.15) |
| G | Luma Smart Auto, g2-balanced (the current app) | profile |
| H | IAT / Open Photo AI Paris | **not run** (see below) |
| I | AutoLevels | **not run** (see below) |
| J | G + local CLAHE gated by the scene (skip for low-key, portrait, noisy, already-sharpened; off the sky), kept only if the inspector finds no extra harm | CLAHE 1.5/8×8/0.15 |

## Results

Tuning photos (55): pass / warn / reject, then medians.

| | p / w / r | ΔE | colour × | contrast × | noise × | halos × |
|---|---|---|---|---|---|---|
| B | 23 / 17 / 15 | 3.2 | 1.20 | 1.02 | 1.26 | 1.13 |
| **G** | **25 / 23 / 7** | 3.1 | 1.19 | 1.02 | 1.18 | 1.09 |
| J | 25 / 23 / 7 | 3.1 | 1.19 | 1.02 | 1.19 | 1.10 |
| C | 25 / 30 / 0 | 0.9 | 1.02 | 1.03 | 1.03 | 1.02 |
| C2 | 35 / 20 / 0 | 1.3 | 1.05 | 1.05 | 1.06 | 1.05 |
| D | 0 / 0 / 55 | 7.6 | 1.05 | 1.31 | 1.39 | 1.28 |
| E | 17 / 30 / 8 | 1.0 | 0.99 | 1.02 | 1.03 | 1.03 |
| E2 | 32 / 11 / 12 | 1.9 | 0.98 | 1.05 | 1.06 | 1.06 |
| F | 53 / 2 / 0 | 3.6 | 1.00 | **0.82** | 1.00 | 0.99 |
| F2 | 49 / 6 / 0 | 4.5 | 1.00 | 0.83 | 1.15 | 1.04 |

Held-out (18): B 1/8/9 · **G 1/13/4** · J 1/12/5 · C 9/9/0 · D 0/0/18 · E 10/6/2 · F 18/0/0 (contrast × 0.82).
C and E warnings are mostly "barely visible edit" (ΔE < 1): 30 and 29 of 55.

## What the photographs show

- **G is the strongest.** It is the only candidate that corrects and visibly enhances while staying within limits,
  and it is rejected about half as often as B. Its rejections: skin hue on portraits (white balance moves warm
  skin, shared with B), storm clouds turned teal (d05), and on the held-out photos dusk brightened toward evening light.
- **SimpleWB is unusable as a correction**: a per-channel stretch adds casts (dusk turns blue, portraits cold) and
  clips whites on every photograph. It stays a reference only.
- **Percentile levels and protected Gray World are safe but nearly invisible** on phone JPEGs, which already fill
  the range. Protected Gray World is valuable as a *white-balance confidence check*.
- **Retinex is never rejected but flattens** (contrast × 0.82, a greyish HDR-lite look). Its distinctive strength is
  dusk and backlit scenes: it opens the foreground without lifting the sky.
- **CLAHE adds nothing worth its risk.** The gate skipped it on 66 of 73 photographs: 28 already sharpened, 21
  portraits, 12 low-key, 5 noisy. Where it ran, the gain was not visible; at stronger settings it adds halos and noise.

## H — IAT / Paris (not run in this session)

- The source code says Paris is **IAT `best_Epoch_exposure.pth`**, with the dead (denormal) local transformer
  blocks folded. That file sits in `crates/opai/src/models/light_adjustment/paris/mod.rs` of open-photo-ai.
- The IAT weights and code are **Apache-2.0** (University of Tokyo) and ship in the GitHub repository. The
  repository also holds `MIT_5K.pth`, an IAT trained on the MIT-Adobe FiveK expert edits, which is worth testing.
- Open Photo AI's ONNX export is **AGPL-3.0**, and Hugging Face can't be reached from this session. Export ONNX
  ourselves from the Apache weights.
- The weights load safely tensor-only (`weights_only=True`, 161 tensors each). Running the model code itself was
  blocked by this session's safety policy for executing a third-party repository. A wrapper is ready
  (`tools/luma_research/iat_run.py`); it returns the image plus the global gamma and 3×3 colour matrix, so the
  proposal can be fitted to editable controls as §8 asks.

## I — AutoLevels, and Rio

- AutoLevels: the code is GPL-3.0. The real model (`free_xcittiny_wa14.onnx`, retroshine.eu) can't be reached from
  here, and the repository holds only a 3.7 KB test model. Not run; licence of the model unverified.
- Rio / Deep White-Balance: skipped because of the non-commercial, share-alike licence.

## Recommendation (round 4)

1. Keep **G** as the engine. Do not add OpenCV, SimpleWB, percentile levels or CLAHE to the app.
2. Borrow **protected Gray World as a confidence check** inside white balance: when it disagrees with the planned
   correction, reduce the correction. This targets the skin-hue failures.
3. Borrow **Retinex's illumination map** (Rust, quarter-size Gaussians) for a gated shadow lift on dusk and backlit
   photos, in place of global exposure and the Dark-areas repair. This targets dusk brightening.
4. Limit **sky colour on grey or storm skies** (the d05 teal).
5. Test **IAT exposure and IAT-FiveK** as *adjustment proposals* fitted to Exposure/curve/WB once it may run; ship
   only a self-exported ONNX of the Apache weights, and only if it beats G.
