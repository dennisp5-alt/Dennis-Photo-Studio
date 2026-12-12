# Luma Photography — round 6 findings (Smart Auto, g2-balanced)

Branch `luma-photography/auto-fixes-round6`, off `luma-photography/main` @ 5c52109 (2.0.0-alpha.3).
Measured on the 20 S23 Ultra test photos at 1600 px, detail off, with the inspection's own 320 px
render. LumaWorks' profile is untouched: its plans on all 20 photos are byte-for-byte the same as
alpha.3's.

## What changed

1. **Auto strength runs before the final inspection.** The engine used to scale the finished plan
   (Gentle 0.6, Strong 1.3) after the contrast floor, colour limit and clipping checks, so Strong
   skipped them. `Options::strength` now scales inside `plan()`, then the dusk guard, the night cap
   and `final_guard` run on the scaled edit.
2. **Night guard (`AutoProfile::night`, g2 profiles only).** A frame whose median is ≤ 20 (low-key)
   or whose scene-map sky covers ≥ 12 % with a median ≤ 40 (night sky) keeps its darkness: global
   exposure lift ≤ +0.3 EV, Auto Repair · Dark ≤ +0.3 EV, Subject mask ≤ +0.3 EV. The plan reports
   it in `night` (and `develop.auto`'s inspection JSON).
3. **Smart Auto owns its Dehaze (`guard.own_dehaze`, g2 profiles only).** A Dehaze equal to what
   Smart Auto itself would set (at any app strength) is recognised as Auto's on the next tap, not as
   the person's setting, so a second tap plans from the original photo. Strength now scales Auto's
   Dehaze too. A Dehaze the person set stays exactly as set.
4. **Tests run the app's profile.** `tests/luma_photos.rs` runs g2-balanced: same edit on a repeat tap
   (all 20), Gentle/Normal/Strong Dehaze on the hazy ship, Strong inside the inspection limits, night
   and low-key photos capped, daylight/dusk/backlit not treated as night, rounds 1–5 decisions kept.

## Before → after (g2-balanced)

| Check | alpha.3 | round 6 |
|---|---|---|
| Strong breaks the colour limit | 15 of 20 | 2 of 20 |
| Normal breaks the colour limit | 5 of 20 | 2 of 20 |
| Strong adds white clipping past the allowance | 7 of 20 | 0 of 20 |
| Second tap changes the edit | 2 of 20 | 0 of 20 |
| Gentle Dehaze (overcast driveway / ship) | 6 / 12 (full) | 4 / 7 |
| Moon exposure | +1.30 EV | +0.30 EV (subject +0.30) |
| Night driveway | +1.02 EV, Dark +0.70 | +0.30 EV, Dark +0.30 |
| Night park / duck | +0.49 / +0.72 | +0.29 / +0.30 |

Still over the colour limit: dusk park pond (p95 0.151 vs 0.146) and park sunset grass (0.107 vs
0.100), both lifted +0.60 EV. The colour check only pulls back vibrance and saturation, and here the
brightening itself adds the colour. Next step if wanted: let `final_guard` trim exposure when the
colour excess comes from the lift.

Not checked yet: how the capped night edits look on the phone. The numbers say "darker", not "better".
