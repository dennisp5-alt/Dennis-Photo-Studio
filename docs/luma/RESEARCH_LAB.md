# Luma Photography Research Lab (`crates/luma-lab`)

Native Rust photographic evaluation. It runs **the app's own code** on a library of photographs —
decoder (`lightcraft_engine::files::load_bytes`: ICC-aware, EXIF-oriented, linear Rec.2020), Smart
Auto plan (`lightcraft_pipeline::smart_auto::plan`, as `develop.auto` runs it, on the 2560 px preview
with native pixels for Auto Detail) and renderer (whole views, and native-resolution windows via
`PixelWindow`, as the app's zoomed view renders them) — for several candidates at once, inspects the
results and writes reports with the real rendered photographs.

## Run

```sh
# model sidecars once per photo (same ONNX models as the app; unzip them from an APK's assets/)
python3 -I tools/scene_labels.py MODELS/segformer_b0_ade.onnx LIB/*.jpg   # <stem>.scene
python3 -I tools/subject_maps.py MODELS LIB/*.jpg                          # .subject .subjectsrc .sky

cargo run --release -p luma-lab -- run --library LIB/library.json --out OUT \
    [--candidates B,D,F] [--profile my.json]... [--set dev|validation|edited|all] \
    [--only d07,e01] [--edge 1200] [--crop 384] [--no-mobile]

cargo run --release -p luma-lab -- profiles --out profiles/   # built-in profiles as JSON
```

`library.json` (kept **out of git** — the repository is public and the photographs are personal):

```json
{"name": "…", "photos": [
  {"file": "d07.jpg", "set": "dev", "provenance": "camera-original",
   "tags": ["overcast", "backlit"], "people": false, "note": ""}]}
```
Sets: `dev` (tune against), `validation` (check against), `heldout` (only for final evaluation —
never looked at while tuning), `edited` (previously edited photographs, kept apart from originals).
A folder without a manifest is read as one `dev` set.

## Candidates (round 1)

| id | what | profile |
|---|---|---|
| A | original | — |
| B | LumaWorks Smart Auto, unchanged (baseline) | `lumaworks-0.6.33-beta.9` |
| C | G2 technical correction only (exposure, highlight/shadow placement, WB, Auto Repair, NR, capture sharpening; no contrast, colour, texture or regional enhancement) | `g2-correct` |
| D | G2 correction + balanced enhancement | `g2-balanced` |
| E | G2 correction + advanced enhancement | `g2-advanced` |
| F | D + experimental multiscale depth (edge-aware Laplacian pyramid on OKLab L; lab-only) | `g2-balanced` + `ms-v1` |
| G | AI-assisted — not yet (see FINDINGS_ROUND_1.md) | |
| P1… | any `--profile file.json` | yours |

Profiles (`crates/pipeline/src/auto_profile.rs`) are data only: schema-versioned, unknown fields
rejected, every number clamped to safe bounds, fingerprinted for reproducibility. The engine's
`develop.auto` accepts the same `profile` (a built-in id or an object), so the app can try a profile
without a new APK.

## Outputs

- `experiment.json` — id (time + commit), candidates with profile fingerprints, decoder/model notes,
  render sizes, total time, peak memory.
- `results.json`, `results.csv` — per photograph × candidate: adjustments (global sliders and every
  mask), inspector measurements and verdict, plan and render times.
- `index.html`, `photos/<stem>.html`, `ab.html` — linked report (images in `img/`).
- `mobile-<set>[-n].html`, `mobile-ab.html` — the same, self-contained (images embedded) for a phone.
- Per photograph: candidate views, two native-resolution crops (most detailed area; subject, or the
  darkest area with detail), RGB+luma histograms, region map (D), analysis (WB estimator suite and
  agreement, exposure key, noise with/without foliage, camera sharpening index).

## The inspector (`metrics.rs`)

Each candidate against the original render, in OKLab: lightness shift and percentiles, new white /
black clipping, chroma-weighted hue shift, skin hue shift (photographs with people), chroma ratio,
colourfulness, global contrast, fine-detail energy (crunch), medium-scale energy (local contrast),
the same beside strong edges (halos), and noise on flat areas of the native crops.

Round-1 hard rejections: new white clipping > 0.6 %, new black clipping > 1.2 %, skin hue > 5°,
hue > 8°, halos × 1.8, fine detail × 1.9, noise × 1.6. Warnings at gentler levels. These flag
photographs to look at; they do not replace looking.

## Blind A/B

`mobile-ab.html`: pairs B–D, D–E, D–F, C–D per photograph, sides random, algorithm hidden. Picks stay
in the phone's browser; **Results** shows the tally and a JSON blob to copy back into the chat.

## Known limits (round 1)

- Segmentation sidecars come from Python ONNX Runtime with the same models; the app's guided edge
  refinement is not reproduced (mask edges are softer).
- Chat-uploaded photographs are ~3.7 MP with EXIF stripped: "native resolution" means the file's,
  not the camera's. Camera originals (full-size JPEG/HEIC with EXIF) are needed for real noise and
  detail work.
- Rendering is the CPU pipeline; the phone may render on the GPU path.
- ~11 s per photograph for six candidates on two cores; ~300 MB peak.
