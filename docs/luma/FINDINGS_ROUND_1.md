# Findings — Research Lab round 1 (3 Dec 2026)

Library: 68 photographs (32 dev, 23 validation, 13 previously edited; kept private, not in git).
Inputs are chat uploads (~3.7 MP, no EXIF) and the 17 Kodak test images (560 px copies), so
"native resolution" is the file's, not the camera's. Run: 68 × 6 candidates in 596 s, peak 344 MB.
Commit: luma-photography/main. The inspector's verdicts flag photographs to look at; every
finding below was checked on the rendered views and native crops.

## Round 1 — unedited photographs (dev + validation, 55)

| | pass | warn | reject | median noise × | fine detail × | chroma × | contrast × |
|---|---|---|---|---|---|---|---|
| B LumaWorks beta.9 | 18 | 21 | 16 | 1.28 | 1.23 | 1.16 | 1.03 |
| C G2 correction | 33 | 11 | 11 | 1.03 | 1.04 | 1.00 | 1.00 |
| D G2 balanced | 22 | 20 | 13 | 1.25 | 1.20 | 1.15 | 1.03 |
| E G2 advanced | 16 | 24 | 15 | 1.29 | 1.25 | 1.16 | 1.03 |
| F D + multiscale | 19 | 20 | 16 | 1.28 | 1.21 | 1.15 | 1.04 |

Rejections were almost entirely **new white clipping** (10 of B's 16, 10 of C's 11) and **noise
amplification** (4 of B's). One skin-hue rejection (Kodak portrait, B) and one hue rejection
(kodim21 — the sunset hue moved 8° by white balance, in B and C alike).

## What the photographs show

1. **The global tone stage clips, even with no enhancement.** C (correction only) adds 0.6–1.4 %
   new white clipping on 10 photographs: saturated petals (d10), sunset glow (f19), street lights at
   night (e09), bright water. The production guard allows 1.5 % new highlight clipping; a careful
   editor allows almost none outside specular light. Responsible: `auto::smart_auto_tone_report_*`
   guard constants and its Whites move (+25 on d10 in C).
2. **Sky highlight recovery is correction, not enhancement.** d06 (blue hour, +1.68 EV): C clips
   10.9 % of the sky (blue channel) because the profile switched the sky mask off; B and D don't,
   because the sky mask's −15 highlights holds it. Profile P1 (correction + sky highlights only):
   d06 clipping 10.9 % → 0.09 %, rejects 11 → 9, nothing else changed.
3. **Blue hour is brightened toward daylight.** d06 gets +1.68 EV. It still reads as dusk, but the
   mood is lighter than the scene; there is no dusk/blue-hour protection in the exposure stage.
4. **Stacked local contrast raises noise and crunch.** D vs C: flat-area noise × 1.25 vs × 1.03,
   × 1.6–1.9 on haze (e04), night/moon (f15), soft telephoto (d02). Texture/Clarity is applied
   globally by Auto Effects *and* topped up on the subject (clarity sits at its 11 cap on most
   photographs), and the finish's Whites stretch adds the rest. Profile P2 ("g2-balanced-quiet":
   half texture, 0.6 clarity, subject totals 10, whites cap 25): rejects 13 → 8, noise rejects 4 → 1,
   chroma unchanged (× 1.16), and the views still read clearly as edited (e04 dehaze and colour,
   flowers, landscapes). The noise median moved only 1.25 → 1.21 — the remaining rise is mostly the
   Whites/contrast stretch, which needs a noise-aware rule rather than a smaller constant.
5. **Sharpening on already-processed phone files.** Auto Detail adds 8–12 sharpening to nearly
   everything; on f15 (Samsung moon) and d06 it builds a visible halo on edges in C alone
   (halo × 1.3). The camera's own sharpening index does not predict this; the native-crop halo
   measure does.
6. **Multiscale depth (F) did not earn its place.** No visible gain over D at view size, slightly
   more rejections (halo/fine detail). Parked.
7. **Advanced (E)** is more colourful (colour warnings 9 vs 1) with no other gain; keep as a user
   choice, not a default.
8. **White balance.** The estimator suite agrees with production on daylight scenes; it disagrees on
   sunsets and night (agreement < 0.3), exactly where production's rules protect the light. No
   wrong-cast failures seen in round 1; kodim21's 8° hue move is the one to revisit.

## Decisions for round 2

- **Adopt P1 into g2-correct** (sky highlight recovery is part of correction).
- **Adopt P2's values as the g2-balanced starting point.**
- **Profile-controlled clipping limits** for the tone stage (new highlight clipping ≤ 0.3 % outside
  light sources; saturated colours measured per channel), defaulting to beta.9's 1.5 % for the
  LumaWorks profile so it stays bit-identical.
- **Noise-aware enhancement:** scale Texture, Clarity and the Whites stretch by flat-area noise
  measured *after* the planned shadow/exposure lift.
- **Blue-hour / dusk protection** in the exposure stage.
- **Sharpening gated by a native-resolution halo test** (render a detail window with and without;
  back off when edge overshoot grows).
- **Final inspection inside the plan:** run the inspector's clipping/hue/noise checks on the planned
  result and refine the responsible stage (the lab already has the measures).
- **Candidate G (AI-assisted)** waits for camera originals and an on-device model budget.

## What's needed from Dennis

- **Camera originals** — 30–50 unedited photographs straight from the phone (full size, EXIF
  intact, HEIC or RAW where available), sent as files, not through chat image upload. Some will be
  a held-out set nobody tunes against. Without them, noise and sharpening work stays guesswork.
- **Blind A/B picks** from `mobile-ab.html` (Results → copy the JSON back).
