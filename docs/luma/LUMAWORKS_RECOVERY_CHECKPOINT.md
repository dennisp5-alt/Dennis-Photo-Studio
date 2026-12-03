# LumaWorks recovery checkpoint — 3 December 2026

Luma Photography (Generation 2) starts from this exact LumaWorks state. LumaWorks itself is not
changed by Luma Photography work: its branch, releases and app stay as they are, and its Smart
Auto is Luma Photography's unchanged comparison baseline ("candidate B").

| | |
|---|---|
| Working branch | `experiment/lumaworks-v0.6.33-auto-repair` |
| Frozen copy | `checkpoint/lumaworks-v0.6.33-beta.9-20261203` (never to be moved) |
| Commit | `e38ad6a3f6fd6966343939eb1649adbf1dc9ce26` |
| Version | 0.6.33-beta.9, versionCode 63309 |
| App | "LumaWorks Auto Fix", applicationId `com.dennis.lumaworks.autofix.v0632` |
| Code namespace | `ai.storyteller.lightcraft` |
| Release | pre-release `lumaworks-v0.6.33-beta.9`: `LumaWorks-0.6.33-beta.9-arm64.apk` |
| APK SHA-256 | `eaef063bcd0a7dcca3449161cb81343539ef448739183159fd9b3e06903d5ab4` |
| Previous (last checked on the phone) | beta.8, `b1e6440`, APK SHA-256 `b50f4b86bff339c81ac5f2a99266f160892e032cfdcb4474b86baa10b90b46d7` |

Bundled models (SHA-256): `segformer_b0_ade.onnx` 3e5c18a4be395f16646438d54c42377ddc202edfa33d5eced0c9506de75c44c2,
`u2netp_salient.onnx` 309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8,
`modnet_portrait.onnx` 07c308cf0fc7e6e8b2065a12ed7fc07e1de8febb7dc7839d7b7f15dd66584df9.

Build configuration: Rust 1.99.0 (`rust-toolchain.toml`), Android compileSdk 37 / targetSdk 36 /
minSdk 29, platform `android-37.0`, NDK 29.0.14206865, cargo-ndk 4.1.2, Java 21 (Temurin), ABI
arm64-v8a. Workflow `.github/workflows/dps-v0633-lumaworks-auto-repair.yml` ("Run workflow" on the
checkpoint branch rebuilds this APK and publishes it as a pre-release). Notes:
`docs/DPS_V0633_AUTO_REPAIR.md`.

Restore: install the release APK, or check out the checkpoint branch and run that workflow.

Note: the repository is public. People-free test photographs already in
`crates/pipeline/tests/photos` stay (Dennis, 3 Dec 2026); new personal photographs for Luma
Photography research are kept out of git (see `docs/luma/RESEARCH_LAB.md`).
