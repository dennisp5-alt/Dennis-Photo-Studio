# Luma Photography — Generation 2

An experimental next-generation photographic editor built from LumaWorks 0.6.33-beta.9
(see `LUMAWORKS_RECOVERY_CHECKPOINT.md`). Not a replacement for LumaWorks; both install side by side.

**Correct accurately. Enhance professionally. Inspect intelligently. Preserve authenticity.**

## Identity (independent of LumaWorks)
- Branch line: `luma-photography/main` (Dennis chose a branch in Dennis-Photo-Studio for now,
  3 Dec 2026; it can move to its own repository later without history loss). Feature work:
  `luma-photography/<topic>`.
- App name "Luma Photography", applicationId `com.dennis.lumaphotography` (LumaWorks:
  `com.dennis.lumaworks.autofix.v0632`) — separate data, settings and catalog on the phone.
- Settings file `luma_photography_library`; exports to `Pictures/Luma Photography`; file provider
  `${applicationId}.files` (no clash).
- Launcher icon: golden-hour aperture on plum (`luma_aperture.xml`, `luma_back.xml`).
- Version sequence 2.0.0-alpha.N (versionCode 20000NN, above every LumaWorks code).

## Ground rules
- No APK per experiment. Research happens in the native Rust Research Lab (`crates/luma-lab`);
  an Android build only for photographically validated progress or device-specific checks.
- LumaWorks' Smart Auto stays callable unchanged (`lightcraft_pipeline::smart_auto`) as baseline B.
- Offline, non-destructive, editable adjustments, no generative reconstruction.
- Personal photographs are never committed (the repository is public); reports go to Dennis directly.

## Documents
- `ENGINE_AUDIT.md` — what the automatic engine does today, and what the desktop tools got wrong.
- `RESEARCH_LAB.md` — how to run experiments; candidates, profiles, outputs.
- `FINDINGS_ROUND_1.md` — results, regressions, next round.
