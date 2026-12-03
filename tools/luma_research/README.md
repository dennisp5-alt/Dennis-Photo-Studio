# Luma research scripts (Python, desktop only — never shipped in the app)

- `round3.py LIBRARY LAB_RUN OUT` — runs candidates C–J (OpenCV / NumPy) on a private photo library, measures every
  candidate with one OKLab inspector (1200 px view + native crops), reusing the Rust Research Lab's B/G renders.
- `report3.py OUT` — self-contained mobile HTML reports (private: they embed the photographs).
- `iat_run.py` — IAT (Apache-2.0) inference wrapper; needs `iat/model` copied from
  github.com/cuiziteng/Illumination-Adaptive-Transformer (IAT_enhance/model) plus a small timm shim, and the
  `best_Epoch_exposure.pth` / `MIT_5K.pth` weights. Not yet run (see docs/luma/RESEARCH_ROUND_3_ALGORITHMS.md).

Requirements: `opencv-contrib-python-headless`, `numpy`, `pillow` (and `torch` for IAT).
