# Findings — round 4 (3 Dec 2026): research round 3's borrowings, in the engine

## Changes (g2 profiles only; the LumaWorks profile stays bit-identical to beta.9)

- **White-balance confidence check** (`wb_suite.rs`): the planned Temp/Tint is checked against four
  independent estimators (protected Gray World, Shades of Gray, Gray Edge, White Patch). An axis that moves
  against their consensus is not moved. An axis that moves more than 1.5 × the consensus is limited to it. When the estimators disagree
  (agreement < 0.3: mixed light, dusk, night), the move is scaled down, to 0.35 at the least.
- **Dusk guard** (`smart_auto::dusk_guard`): if the scene map shows a twilight sky (median display level 22–150,
  covering ≥ 12 % of the frame) over a dark foreground (median ≤ 75), the plan may add at most +0.6 EV and the
  Dark-areas repair at most +0.5 EV (Shadows ≤ 25).
- **Storm skies**: a sky whose median sits more than 45 levels above its 10th percentile is treated as grey (no
  added saturation; it keeps the clarity and dehaze). A pale blue sky gets at most +12 saturation.

## Measured (same inspector as round 3, originals rendered by the lab so every candidate is compared like for like)

| | tuning (55): pass / warn / reject | held-out (18): pass / warn / reject | held-out median skin hue shift |
|---|---|---|---|
| LumaWorks beta.9 | 26 / 21 / 8 | 5 / 10 / 3 | 4.0° |
| Luma alpha.1 (round 2) | 33 / 21 / 1 | 7 / 11 / 0 | 4.0° |
| **Luma round 4** | **33 / 22 / 0** | **8 / 10 / 0** | **2.6°** |

Correction to round 3: there, the Python originals were decoded with PIL while B and G came from the lab's
renders, which slightly inflated B/G's clipping and hue figures. Measured like for like, G rejects 1 and B rejects 8
of the 55 tuning photos. The ranking and the conclusions about the OpenCV candidates are unchanged.

Looked at on the renders: d06 (blue hour) stays blue hour instead of daylight (+1.68 → +0.6 EV); h14 keeps its dusk
colours (Dark areas +1.10 → +0.50 EV); h02's skin is no longer pushed magenta (tint +11 → 0); the d05 storm loses its
extra sky saturation. The storm clouds are still a little cyan from global Vibrance, which is the next thing to fix.

## Next

- Global Vibrance on storm or overcast frames (d05).
- Auto-strength control, a correction summary and profile import/export in the app (addendum §11).
- IAT / IAT-FiveK as adjustment proposals, once running that repository's code is permitted.
- Camera originals for noise and sharpening work.
