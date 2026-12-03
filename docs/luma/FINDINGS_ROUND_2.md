# Findings — Research Lab round 2 (3 Dec 2026)

Library: 73 unedited photographs — 32 dev, 23 validation and **18 held-out** (a new batch from
Dennis, never looked at while tuning; chat uploads, 2212 px, no EXIF). Candidates: B LumaWorks
beta.9, C g2-correct, D g2-balanced (round-2 version).

## Changes tested

- **g2-correct** keeps the sky mask's highlight recovery (round 1: it is correction) and the final
  inspection.
- **g2-balanced** adopts round 1's P2 values (Texture × 0.5, Clarity × 0.6, subject totals 10,
  Whites cap 25) and adds:
  - **noise-aware local contrast** — Texture/Clarity (global and the subject's top-up) scale down
    to 0.4 as Auto Detail's noise estimate, plus 4 per EV of planned brightening, rises from 2 to 10;
  - **final inspection** (`smart_auto::final_guard`) — the whole plan rendered against the photo
    as it came in; new white clipping above 0.3 % is taken back through Whites, Highlights and up
    to 0.4 EV of the planned brightening, new black clipping above 0.4 % through Blacks/Shadows.
- The LumaWorks profile is unchanged (both new features off), still bit-identical to beta.9.

## Results

| | dev + validation (55): pass / warn / reject | held-out (18): pass / warn / reject | median noise × (dv / ho) |
|---|---|---|---|
| B beta.9 | 18 / 21 / **16** | 2 / 10 / **6** | 1.28 / 1.39 |
| C g2-correct | 36 / 18 / 1 | 10 / 7 / 1 | 1.02 / 1.11 |
| D g2-balanced | 29 / 24 / **2** | 4 / 13 / **1** | 1.18 / 1.27 |

Colour gain is kept (chroma × 1.15 / 1.22, same as beta.9): the photographs still read as edited.

Looked at on the renders: night shots (h17, h12, h16) keep their night instead of beta.9's
washed, day-like sky with blown street lights; landscapes keep their colour and dehaze.

## Still wrong (next round)

- **Dusk / blue hour** (h14, d06): Auto Repair's "Dark areas" lifts the foreground +1.1 EV and the
  global exposure +0.6 EV — the scene reads as evening light, not dusk. Needs a dusk guard in the
  exposure stage and in the dark-areas detector.
- **Indoor warm portraits** (h02): white balance moves skin hue 5° (also in C) — the warm light is
  part of the photo. Needs the WB estimator suite's agreement test and a skin-hue limit.
- **Colour on night/sunset skies** (+30–43 %): mostly the sky's own colour coming up with exposure;
  watch on the phone.
- Sharpening halos on already-processed phone files (round 1) — not addressed yet.

## Decision

D is validated progress over the LumaWorks baseline on both the tuning photos and the held-out
batch, so the first Luma Photography APK (2.0.0-alpha.1) uses `g2-balanced`.
