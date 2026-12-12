# LumaWorks v0.6.33 — Auto Repair (handoff / resume notes)

Branch: `experiment/lumaworks-v0.6.33-auto-repair` (from v0.6.32-beta.6 `3ea5261`).
App: "LumaWorks Auto Fix", `com.dennis.lumaworks.autofix.v0632`, 0.6.33-beta.1 (63301),
so it installs over the v0.6.32 betas.
CI: `.github/workflows/dps-v0633-lumaworks-auto-repair.yml`. A push runs the wiring audit,
the Auto Repair A/B (→ branch `eval/lumaworks-v0633-auto-repair`) and the pipeline tests;
Run workflow also builds the ARM64 APK and publishes it as a GitHub pre-release
(`lumaworks-v0.6.33-beta.1`, direct download link).

## What it does
Smart Auto sets the whole photo. Auto Repair then finds defective *areas* and repairs each with
its own ordinary mask named `Auto Repair · …` (an Object segmentation: 128×128 logits over the
oriented, uncropped image, which the renderer samples like Select Subject's). Each mask is
visible and editable in Masking; running again replaces the earlier repair masks (never the
person's own masks). One-tap Smart Auto runs it in the same undo step (`develop.auto
{repair?: true}`); `develop.autoRepair` runs it alone (Masking › Create new mask › Auto Repair).

Code: `crates/pipeline/src/defect_repair.rs` (detection is pure and unit-tested; tuning renders
224 px proxies like `mask_auto`). Analysis render: current settings with geometry reset and the
crop off, so render pixels map straight to normalized oriented coordinates (`Frame::norm_to_out`
does the mapping; tested on a Rotate90 photo).

### Defects
- **Blown highlights**: 8-connected areas with a channel ≥ 250, ≥ 0.2 % of the frame, whose
  surrounding ring has median luma ≥ 60 (lamps, Moon, fire in the dark are skipped); none if
  > 40 % of the frame is clipped (high key / snow / backdrop). Map = area grown 2 % of the long
  edge over the bright shoulder (luma 150–225). Repair: local Highlights to −85 until clip
  ≤ 1.2 % and p99 ≤ 248, never darkening the area's median by more than 28 levels; Whites to −30
  if still clipping.
- **Dark areas**: in photos with p90 ≥ 150 (not low key / night: median < 50 and p90 < 140),
  regions ≥ 2.5 % of the frame with local lightness < 62 and texture to show. Lightness is
  max(luma, 0.75·max channel), so a saturated red hat is not "dark". Skipped: silhouettes
  (near black, featureless); **dark things in good light** — any pixel ≥ 175 (or > 1 % ≥ 175)
  inside the area's footprint (the area with its holes) means speculars/foam/catchlights, i.e.
  the thing's own colour; **areas with skin tones** (≥ 10 % skin-coloured pixels in face-sized
  blobs) — from pixels alone a person in shade and a darker-skinned person in good light look
  alike, and lifting only skin pixels left a blotchy face (tried, rejected). People are left to
  Smart Auto and Auto on Select Subject. A Select Subject mask, if present, gets the full repair
  and the rest of a dark area 55 %. Repair: local Exposure toward min(rest median − 45, 88),
  at most 1.1 EV × (1 − 0.5·noise score), no new clipping > 1.5 %; Shadows up to +45 if p10 < 28.
- **Noisy shadows**: Immerkær noise estimate on the full preview (32 px tiles at shadow levels
  14–100, at most 1600 tiles, 30th percentile so texture doesn't count), score = max(smooth(1, 4,
  σ_luma), 0.8·smooth(1.5, 6, σ_chroma)). It caps the dark-area lift, adds local Noise
  (12 + 48·score, scaled by the lift) to dark-area repairs, and when Smart Auto/the person already
  lifted shadows (exposure > 0.35, Shadows > 20, curve shadows/darks > 8) and score ≥ 0.25, makes
  its own shadow mask with Noise 10 + 45·score.
- Frame-wide guard: all repairs together may add ≤ 0.6 % new white and black clipping; otherwise
  every repair's Amount is scaled down by the same share.

## Tested offline (2 Dec 2026)
17 Kodak photos + three damaged copies each (backlit: foreground −2 EV under a +1 EV sky; blown
+1.6 EV; dark −1.8 EV with noise): no repairs on clean portraits (kodim04, kodim15), clouds
recovered (kodim16, kodim03), backlit foregrounds lifted ~+1 EV, noisy shadows found (score
0.73–0.98) with local NR, about 0.2–0.4 s per photo on the desktop at the 1600 px test size.

## Next steps
1. Dennis tests on his S23 Ultra photos (backlit, bright skies, night). Tune thresholds from that.
2. Backlit people: use the app's person matte (MODNet, Kotlin `PortraitMatter`) to lift a whole
   person evenly and gently when the scene is clearly backlit — same treatment for every skin tone.
3. More defects from the plan: local colour casts, haze in distant areas, purple fringing on
   high-contrast edges, banding in smooth skies, Samsung over-sharpening halos.
4. A debug overlay switch that tints every repair mask at once (the A/B tool already draws it).

## beta.2 (2 Dec 2026)
Dennis tested beta.1 ("a few little issues but in general great") and asked for Effects and
Detail to be automatic again. One-tap Smart Auto (`develop.auto`) now also runs the Auto Effects
(texture, clarity) and Auto Detail (noise reduction, sharpening) analyses, in the same undo step
(`{effects?, detail?}` default true; Detail analyses native pixels up to 24 MP, as its button
does). Auto Repair sees the photo with them applied, and its local Noise is eased by up to half
when global luminance NR is on. Smart Auto's message now leads with the repairs ("Repaired
highlights, noise") because the two-line message cut them off, then tone, then Effects/Detail.

## beta.3 (2 Dec 2026): blue shade and haze
Dennis asked to add plan items 4 and 5 (local colour casts, haze). Both are deliberately strict —
on the 17 clean test photos they now find nothing; on damaged copies they find 4/17 shade and
3/17 haze (the synthetic damage is crude; real-photo tuning is next).
- **Blue shade** (`cool_cast`): 16-tile grid; per tile the mean lean (log R−B, log G−(R+B)/2) of
  near-grey pixels (luma 22–190, sat < 0.40, not skin). Reference = true grey if ≥ 30 % of
  tiles are already grey, else the median. A cast tile leans ≥ 0.12 blue and ≥ 2.5× more blue
  than green/magenta; unreadable tiles join when ≥ 2 neighbours are cast. Group ≥ 8 % of tiles,
  ≤ 60 %; it must be ≥ 0.7 stop darker than the reference tiles (different light), hold many
  colours (lean σ ≥ 0.12; one painted teal shutter is rejected) and be blue outright (mean lean
  ≤ −0.05, not just less warm than a beige wall). Repair: local Temp up to +60 until the lean
  is ≤ 35 % of what it was. Warm casts and green/magenta were tried and dropped: on the test set
  they were brown rock, wood and painted surfaces far more often than light.
- **Haze**: tiles with dark channel (5th pct of min RGB) ≥ 60, spread < 80, fine detail ≥ 1.3,
  saturation < 0.20, luma 60–210. Needs ≥ 20 % clear tiles (dark channel < 45) and ≥ 5 % sky
  tiles (smooth or very bright); the hazy group must lie above the clear tiles' median row,
  touch sky, be ≥ 25 levels more veiled than the clear parts and ≥ 10 levels darker than the sky
  it meets (clouds were the main false positive). Repair: local Dehaze up to 40 until the area's
  p10 comes half way to the clear parts', never darkening it by > 25 levels.

## beta.4 (2 Dec 2026): finer detection grid
Dennis ("the system works pretty well") asked for more tiles. Analysis renders 224 → 288 px,
shade/haze grid 16 → 24 tiles per long edge, stored repair masks 128 → 160 per side, noise tiles
measured 1600 → 3000. Masks follow areas more tightly; detection counts on the test set are about
the same (backlit 8/17, shade 4/17, haze 2/17, still nothing on the clean photos) and Auto Repair
takes ~1.7× as long (≈ 0.37 s per photo on the desktop test). Two fixes the finer grid needed:
sky tiles are now "very smooth (σ < 4) or smooth with little fine detail" (edge bleed from the
land below made small sky tiles look textured), and a dark area with skin tones *around* it (≥ 5 %
within 4 % of the long edge) is left alone like one with skin inside it — at the finer grid the
dark hair of the kodim15 portrait split from the face and was being lifted.

## beta.5 (2 Dec 2026): tuned on Dennis's own S23 Ultra photos
Dennis sent 15 of his photos. On them beta.4 made 5 bad repairs out of 6 dark-area/shade
repairs: it lifted a night sky and a black shirt behind two people (touch footy at night), dark
storm clouds and a dark roof (two storm shots), the hair beside a face (selfie — the skin
detector missed pale skin, so the people rule never fired), and "warmed" a night sky and a
lorikeet in a dark tree as blue shade. Fixes:
- Dark areas: a smooth dark area across the top of the frame is sky (night/storm) and is kept;
  an area of one dark material (colour variety < 0.15: roof, hair, black shirt, storm cloud) is
  its own colour and is kept; skin detection widened to pale skin (r−g ≥ 8, r−b ≥ 20, hue 6–45°,
  sat 0.14–0.70); skin tones touching an area (≥ 1 % of the frame within reach) leave it alone.
- Blue shade: the area must be reasonably lit (median luma ≥ 45) and not a smooth area across
  the top (sky).
After: on his photos, only the backlit brick houses and bushes under a bright overcast sky, the
trunk beside the lorikeet and a small spot-lit hedge at night get dark-area lifts; nothing on the
storm, night-portrait, selfie, portrait, flower, cat or cloud shots. Sample set: still nothing on
the clean photos; backlit recall on the synthetic copies fell to 2/17 (they're crude — real
photos matter more).
His 10 photos without people are in `crates/pipeline/tests/photos` (resized to 1280 px) with
regression tests in `crates/pipeline/tests/s23_photos.rs`, and CI renders them to
`eval/out/s23`. Photos with people (family, including children) are deliberately not committed.

## beta.6 (2 Dec 2026): the scene model tells Auto Repair what things are
Dennis asked whether pixel rules were the best way; the answer was to use the on-device scene
model LumaWorks already ships (SegFormer-B0, ADE20K, `segformer_b0_ade.onnx`, until now only for
Select Sky/Subject). One-tap Smart Auto and Auto Repair now run it first
(`SemanticMasker.sceneLabels`: the uncropped, oriented photo stretched to 512×512, best class
per cell of the 128×128 output) and send `{"scene": {"side": 128, "labels": [...]}}` with
`develop.auto` / `develop.autoRepair`. Rust maps classes to groups (`Group::of_ade`: sky, person,
vegetation, building, ground, water, terrain) and samples them per analysis pixel through
`Frame::out_to_norm`. Without labels (model missing, error) everything falls back to beta.5.
With labels:
- Dark areas never include sky or water, and stay clear of people (person pixels + 2 % margin);
  the skin-colour guesses are not used.
- **Backlit people** (new, `backlit_people`): a person component ≥ 1 % of the frame at least
  1.5 stops darker than the ring around them, where ≥ 25 % of that ring is near-white (≥ 235: a
  sky or window at the edge of clipping). The decision rests on the light behind them, never on
  skin colour, and the repair lifts the whole person evenly (≤ 0.7 EV, Shadows ≤ 25, rim light
  protected) — same for every skin tone. A person against a pale wall or at night is kept.
- Blue shade ignores tiles that are mostly sky or water; haze uses the map's sky and only looks at
  hills, trees and buildings.
Results: Dennis's 15 photos unchanged from beta.5 (the night portrait now reads "people darker
than a background that is not a light source: kept"). Sample set: backlit damaged copies found
2 → 12 of 17; on the clean photos new repairs are shade under the plane (kodim20), the shaded
street (kodim08, blue shade), the dirt under the bikes (kodim05) — dark river water was being
lifted until water was excluded. Labels for the S23 test photos are committed beside them
(`*.scene`, made by `tools/scene_labels.py` exactly as the app makes them); `s23_photos` tests
check every photo both with and without labels. To get the model locally: download the beta APK
from the release (REST API) and unzip `assets/segformer_b0_ade.onnx` (huggingface is blocked in
the sandbox).

## beta.7 — Dennis's next 33 photos

Run on 14 + 19 more of Dennis's photos (people-free ones committed to `tests/photos`, photos
with people kept out of the repo). Three wrong calls fixed:
- **Night with a lit foreground** (scooter on flash-lit grass under black sky): the night guard
  only looked at the whole frame's median, so the dark trees were lifted +1 EV. Now if the top
  tenth of the frame is ≥ 18 % pure black (< 12) and its 95th percentile < 80, dark areas are
  kept as night. Only that photo meets it across all 80 test photos.
- **Texture read as noise** (grass at sunset, koala fur): the noise estimate took the 30th
  percentile of shadow tiles, which on a field is all grass, roofs and fences. Noise is a floor
  under every tile, so it now reads the 15th percentile, and with the scene map foliage tiles
  are not measured at all (`estimate_noise_where`, tile centres mapped through the user's
  orientation to the map). Every damaged `_darknoisy` copy still scores 0.55–1.0.
- Noise repairs (Noisy shadows, and NR added to a dark-area lift) now need a score ≥ 0.30
  (was 0.25 / 0.12): below that the grain is ~2 levels, invisible even after a lift.
Not changed, on purpose: dark out-of-focus backgrounds behind a flower or bird are still lifted
gently — tested a sharpness rule, but the shaded overcast driveway (a real repair) measures the
same as bokeh, so no safe line exists from pixels alone. Without the scene model the noise
estimate still reads dense grass as noise (fallback path only).

## beta.8 — adaptive Smart Auto (subject, background, sky) and a visible finish

Dennis asked for each photo to come out "corrected and enhanced enough one knows it's edited",
Lightroom-like. Instead of more pixel rules, Smart Auto now works by region, as Lightroom's
Adaptive presets do, and the whole one-tap plan lives in one place:
`crates/pipeline/src/smart_auto.rs` (`plan()` → `Plan::apply()`), called by `develop.auto` and by
the test harness (`examples/smart_auto_compare.rs`), so what is tested is what ships.

Order: global tone + WB (unchanged) → **finish** → Auto Effects / Auto Detail → Auto Repair →
**Smart Auto · Subject / Background / Sky** masks, each tuned by the existing per-mask Auto
(`mask_auto`), all one undo step; earlier Smart Auto masks are replaced, the person's kept.
- **Finish** (`finish_look`): measured on 256 px renders. Whites until p99 ≈ 238, blacks until
  p02 ≈ 10 (only with real darks), contrast until p05..p95 ≥ 175, vibrance to ≥ +12 % colour
  (0.21..0.34) — each only as far as needed, never > +0.4–0.8 % new clipping. Skipped for night /
  low-key (p50 < 60 or p95 < 120); B&W gets no colour. Most of Dennis's own (already edited)
  photos hit the targets and are barely touched; flat camera JPEGs and the Kodak set get a clearly
  finished look.
- **Subject**: the app's Select Subject result (`subject: {side, data, source}`), only for a
  person or a salient object covering 6–85 % of the frame, not mostly inside the sky (clouds were
  being picked). Objects: ±0.4..0.8 EV, texture ≥ 12, clarity ≥ 10, colour only if colourful.
  **People are never brightened through their mask** (exposure ≤ 0, shadows ≤ 0) — a darker
  skin tone must not read as "underexposed"; lifting people stays with global exposure and the
  light-based backlit-people repair. Auto Repair's dark-area lift is 20 % outside the subject
  (was 55 %), so dark bokeh behind a flower or bird is left alone.
- **Background**: not subject and not sky (probabilities multiplied); at most −0.35 EV, never
  desaturated.
- **Sky** (`sky: {side, data}`, Select Sky): blue → Highlights ≤ −15, Saturation ≥ 12, Dehaze ≥ 6;
  grey/stormy → Highlights ≤ −25, Dehaze ≥ 10, Clarity ≥ 8; sunset kept; night (median < 70) → no
  mask at all.
App: `SemanticMasker.segment` now reports `source` (person / object / scene); `applySmartAuto`
runs Select Subject (1024 px, true aspect) and Select Sky (512²) exactly as the Masking buttons do
and sends both; the toast names the tuned regions. Locally: `tools/subject_maps.py MODELDIR
photos…` mirrors the app's choice (MODNet / U2-Netp / SegFormer, models unzipped from the APK)
and writes `.subject`, `.sky`, `.subjectsrc`; the regression photos carry them at 128 px.
Evaluated on 80 photos (Dennis's 48 + Kodak 17 + regression set); ~1–1.3 s per photo on two
desktop cores for the whole plan (before the models).

## beta.9 — toned down after Dennis's phone check; Gallery keeps its place

On the phone beta.8 looked overdone (portrait hair darkened and crunchy, deep-blue sky pushed
electric, shadows crushed, HDR crunch on the proteas and the pond). The harness reproduces the
phone exactly (same numbers); the 520 px review sheets had hidden it — judge at full size now
(`SA_FULL=1` writes `<name>_full_orig/new.jpg` at 1600 px). Changes in `smart_auto.rs`:
- finish: whites to p99 ≈ 232 (total ≤ 40), blacks only when p02 > 24, to ≈ 16, total ≥ −35 and
  **never on a portrait** (person subject > 25 %: hair keeps its detail), contrast spread 165
  (finish ≤ +15 total), vibrance ≈ +10 % colour, ≤ +15 (≤ +8 on portraits), none at chroma ≥ 0.24.
- subject texture/clarity only top up to ~18 in all with Auto Effects (people: clarity ≤ 10 in
  all), never stacked on it.
- sky: a deep blue sky (chroma ≥ 0.22) gets no colour and no dehaze, only highlight recovery;
  a washed blue gets Saturation 10.
App: the phone Gallery tab's scroll state now lives in `LightcraftRoot` like the library grid's,
so coming back from the editor lands where you left off.

## v0.6.34 fixes (branch `experiment/lumaworks-v0.6.34-night-repeat-fixes`, 12 Dec 2026)

From the beta.9 review. No APK built, nothing merged; the v0.6.33 workflow does not run on this
branch.
- **One reading of the light** (`crates/pipeline/src/light_level.rs`): night / low-key, dim
  (dusk, twilight) or day, read once on the *unedited* photo. Smart Auto holds night photos to
  +0.3 EV (Shadows ≤ 10, vibrance ≤ 8, texture ≤ 10, clarity ≤ 6, no finish) and dim ones to
  +0.7 EV; Auto Repair never lifts dark areas or warms "shade" in a photo that was night as
  shot, however bright the tone before it made it. beta.9: moon +1.30 EV (blotchy sky), night
  driveway +1.12 EV then a +1.1 EV dark-area repair (lilac sky), pond +1.75 EV.
- **Second tap**: `plan()` analyses the edit with everything Smart Auto owns put back to
  neutral (its sliders, its own masks, Effects/Detail when it sets them). beta.9 changed 11 of
  the 20 regression photos on a second tap; now none.
- **Sky colour**: a washed blue sky gets exactly Saturation +10 (the per-mask Auto had pushed
  +23–25, which tinted storm cloud teal); grey cloud gets none.
- **Final colour check** (`colour_check`): after every mask, the strongest colours (95th
  percentile of midtone chroma) may rise ≤ 25 % over the photo as shot (dim 20 %, night 10 %);
  past that Smart Auto's added vibrance/saturation, global and in its masks, is scaled back.
- Tests in `tests/s23_photos.rs`: night photos are not turned into day, dusk is lifted gently,
  a second tap changes nothing, strong colours stay within the limit, skies get at most +10.

Regression photos (20), beta.9 → v0.6.34: night/low-key exposure moon +1.30 → +0.30, driveway
+1.12 → +0.30 (and no dark-area repair), night park +0.64 → +0.30, duck +0.72 → +0.30; pond
+1.75 → +0.70; second tap changes 11/20 → 0/20; 14 daylight photos unchanged except the
colour check easing cumulus antenna, park sunset and the storm sky's saturation.
