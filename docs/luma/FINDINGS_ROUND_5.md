# Findings — round 5 (3 Dec 2026): Dennis's phone report on alpha.2

Dennis's screenshots showed two photos (storm cloud at sunset, park pond) coming out over-processed: neon greens,
an over-saturated sky, a flattened HDR look and crunchy grass. The lab reproduced the phone result almost exactly
(both photos were cropped from the screenshots into a `phone-report` set).

## Causes

- **Shadow lifts stacked up**: the Dark-areas repair (up to +1.1 EV, Shadows +45) on top of global Shadows +18 and
  Highlights −26. Global contrast fell to × 0.85. Across the library, 16 photos lost more than 10 % of their
  contrast, and one lost 40 % (kodim20).
- **Vibrance was set from mean colourfulness**, so a pale sky pulled the mean down while the already-vivid
  greens of a Samsung JPEG still got Vibrance +27.
- **Bright hazy skies** were darkened to grey by the sky mask (−0.5 EV) and highlight pulls.
- **Repeated Auto compounded**: the tone stage, Auto Repair's detection and the round-2/4 guards all measured the
  photo *with Smart Auto's previous result in it*. A second tap produced a different edit.

## Changes (g2 profiles; the LumaWorks profile is unchanged and stays bit-identical to beta.9 on a fresh photo)

- Final inspection adds a **contrast floor** (OKLab lightness spread ≥ 0.93 × the original's). The least needed of
  these is taken back: global Shadows, Highlights pulls, the Dark-areas repair, and the sky mask's darkening,
  highlight pulls and dehaze. A little Contrast is added if needed.
- **Colour limit**: the vivid end of the chroma distribution (95th percentile) may grow at most × 1.08 (unless the
  photo is dull) and the mean × 1.18. Vibrance, Saturation and positive mask Saturation are scaled back to meet it.
- **Dark-areas repair** at most +0.7 EV in any scene; a pale sky's added saturation at most +6.
- **No capture sharpening** when the file is already sharpened (edge overshoot measured at native resolution > 0.62).
- **Reference settings**: every stage plans from the photo with Smart Auto's earlier work removed, so tapping Auto
  again gives the same edit (engine test).
- **Auto strength** (0–1.5) in `develop.auto`, scaling Smart Auto's global and mask moves from the reference. In the
  app it is under the undo menu as *Auto strength: Gentle / Normal / Strong* (0.6 / 1.0 / 1.3). Tapping it steps
  the strength and re-runs Auto.

## Measured (same inspector, lab-rendered originals)

| | tuning (55): pass / warn / reject | held-out (18): pass / warn / reject | held-out ΔE | Dennis's two photos: colour × |
|---|---|---|---|---|
| LumaWorks beta.9 | 26 / 21 / 8 | 5 / 10 / 3 | 4.1 | 1.17 |
| Luma alpha.2 | 33 / 22 / 0 | 8 / 10 / 0 | 4.1 | 1.20 |
| **Luma round 5** | **35 / 19 / 1** | **11 / 7 / 0** | **3.0** | **1.15** |

(The one rejection is f15, the moon: its noise is × 1.61 against a limit of 1.6, about the same as in alpha.2.) The photos are still clearly edited (ΔE 3 is a
visible change). On the renders: the storm-cloud field keeps its depth, the pond's greens are rich rather than
neon, and kodim20's warm hazy sky stays warm instead of turning grey.
