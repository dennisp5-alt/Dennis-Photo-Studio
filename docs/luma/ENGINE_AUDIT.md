# Engine audit — automatic photographic decisions (3 Dec 2026)

Starting point: LumaWorks 0.6.33-beta.9 (`e38ad6a`). Scope: everything the one-tap Smart Auto
decides, the tools used to evaluate it on the desktop, and where those tools differed from the app.

## 1. What runs when Smart Auto is tapped

Android (`AppViewModel.applySmartAuto`) runs three ONNX models on the phone, then one engine
command; the command is a thin wrapper over one pipeline function.

| Step | Where | What it decides |
|---|---|---|
| Scene labels | Kotlin `SemanticMasker.sceneLabels` (SegFormer-B0 ADE20K, 512² stretched) | 150-class map → sky / person / vegetation / building / ground / water |
| Select Subject | Kotlin `SemanticMasker.segment("subject")` (MODNet matte for people, U2-Netp saliency for things, else a scene class; guided edge refinement) | subject mask + source (person / object / scene) |
| Select Sky | same, `"sky"` | sky mask |
| `develop.auto` | `crates/engine/src/cmd/develop.rs` | parses params, loads the 2560 px preview (and native pixels ≤ 24 MP for Auto Detail), calls the plan, applies it as one undo step |
| **plan** | `crates/pipeline/src/smart_auto.rs::plan` | everything below |

Inside `plan` (in order):

1. **White balance** — `auto::auto_wb_report_balanced`: the original near-neutral weighted average
   ("Classic" `auto_wb_classic`, still the inner estimator) plus decision rules (already neutral,
   warm light preserved, bright cool dominance…). One estimator family, rule-gated.
2. **Global tone** — `auto::smart_auto_tone_report_balanced_with_wb`: stage 1 exposure correction from
   scene-linear evidence on a 256 px proxy (median / p99.5 / p05 EV targets −0.45 / +2.20 / −2.50,
   protected scenes: firelight, white subject on dark, flat night, intentional darkness, isolated
   lights, high key); stage 2 the established v0.6.30 tone develop on a 512 px proxy; then a
   production quality guard (new highlight clipping ≤ **1.5 %**, new shadow clipping ≤ **2.0 %**,
   dark-region lift and edge-energy checks) that scales moves back.
3. **Scene dehaze** — `scene_auto::evaluate`.
4. **Finish** (beta.8/9) — `finish_look`: whites / blacks / contrast / vibrance moved by bisection on
   256 px renders toward display-referred targets, with clipping allowances.
5. **Auto Effects** — `auto::auto_effects`: Texture / Clarity from two detail scales on a 1024 px proxy.
6. **Auto Detail** — `auto::auto_detail`: luminance / colour NR from a global noise estimate;
   sharpening 0 / 8 / 12 by edge density, none when noisy or "already crisp".
7. **Auto Repair** — `defect_repair::auto_repair_with_scene`: local masks for blown highlights, dark
   areas, noisy shadows, blue shade, haze, backlit people (rule detectors on a 288 px render +
   scene map; each repair tuned by bisection; frame-wide clipping guard).
8. **Adaptive masks** — subject / background / sky Object masks tuned by `mask_auto` (per-region
   targets) with Smart Auto's finishing rules (people never brightened by their own mask, background
   ≥ −0.35 EV and never desaturated, deep-blue skies untouched in colour).

All of it is deterministic and offline; the only learned components are the three segmentation
models. Since 3 Dec 2026 the strengths and thresholds of steps 4–8 (and the tone stage's
enhancement switch) are in a versioned, validated profile (`auto_profile.rs`); the default profile
reproduces beta.9 exactly (verified bit-for-bit on 13 reference photographs).

## 2. Weaknesses found (evidence: phone results 3 Dec, lab round 1)

- **Measurement space.** Most decisions are made on 8-bit display renders at 192–512 px (luma
  percentiles, max−min chroma). Perceptual hue, chroma and lightness are not separated; a hue
  shift is never measured.
- **White balance is single-family.** Gray-World/Edge/White-Patch style estimators and their
  agreement are never consulted; confidence is rule-based, not evidence-based.
- **The tone guard allows more clipping than a careful editor would** (1.5 % highlights, 2.0 %
  shadows of new clipping). The lab sees 0.6–0.8 % new clipping coming from this stage on several
  photographs (sunset glow, overcast shadows) — even with every enhancement switched off.
- **Stacked local contrast.** Texture/Clarity (Auto Effects), subject Texture/Clarity, finish
  Contrast/Whites/Blacks and sharpening are decided separately; their sum is never inspected at
  native resolution. This produced the "crunchy" look on the phone in beta.8.
- **Noise vs texture.** Noise is a single global estimate; it was read from grass and fur (fixed
  for foliage with the scene map in beta.7). Noise is not re-evaluated after the planned shadow lift.
- **No final inspection.** Each stage guards itself; nothing evaluates the complete result
  (clipping, hue, halos, noise amplification, skin) and rejects or refines a specific stage.
- **Fixed thresholds** were scattered constants; now in profiles (steps 4–8), still constants in
  the tone, WB and repair modules.
- **Inputs available to the lab are not camera originals.** Photos sent through chat arrive
  resized to ~3.7 MP with EXIF stripped: no native-resolution detail, no camera metadata.

## 3. Evaluation tools — audit and corrections

| Tool | Problem | Correction |
|---|---|---|
| `pipeline/examples/photo_eval.rs` | ran `smart_auto_tone_report_balanced` — the **older tone routine without the planned white balance**, no finish, effects, detail or repair: not what the app does | now calls the production `smart_auto::plan` |
| `pipeline/examples/auto_repair_compare.rs` | its own Smart Auto replica skipped **Auto Effects and Auto Detail** | now uses the production plan (repair and adaptive off for its "Smart Auto" column) |
| `pipeline/examples/auto_compare.rs` | compares v0.6.30 with the current tone routine | historical comparison; kept, not a production evaluator |
| `pipeline/examples/smart_auto_compare.rs` | production plan, but decoded with the `image` crate + a hand-written sRGB→Rec.2020 matrix (no ICC, no EXIF orientation), fixed 1600 px instead of the app's 2560 px preview, Auto Detail on the preview | superseded by the Research Lab; kept for quick A/B |
| (all) | judged at 520 px — hid the crunch Dennis saw on the phone | the lab inspects native-resolution windows |

"Classic": the app's Classic Auto was removed in v0.6.x; the name survives only in
`auto_wb_classic`, which is still the core estimator inside production white balance.

## 4. Desktop (Research Lab) vs Android — remaining differences

| | Android | Research Lab |
|---|---|---|
| Decoding | `lightcraft_engine::files::load_bytes` | same function |
| Plan | `smart_auto::plan` via `develop.auto` | same function, same inputs |
| Preview / detail source | 2560 px / native ≤ 24 MP | same |
| Rendering | CPU pipeline, or `lightcraft-gpu` when a GPU adapter is used | CPU pipeline (GPU path is numerically close, not identical) |
| Segmentation | ONNX Runtime Android; bitmap from `renderCropView`; guided edge refinement | ONNX Runtime (Python) on the decoded file; **no guided refinement** (softer mask edges) |
| Inputs | camera originals with EXIF | chat uploads: ~3.7 MP, no EXIF (round 1) |
| Profile | default (beta.9) unless `profile` is passed | any profile |
