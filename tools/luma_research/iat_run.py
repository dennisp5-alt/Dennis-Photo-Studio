"""IAT (Illumination-Adaptive Transformer, Apache-2.0, Univ. of Tokyo) inference for the Luma research lab.

Weights are loaded tensors-only (weights_only=True). Returns the enhanced image and the global branch's
gamma and 3x3 colour matrix (the part that maps onto editable controls).
"""
import sys, os
import numpy as np
import torch

HERE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "iat")
sys.path.insert(0, os.path.join(HERE, "shim"))
sys.path.insert(0, HERE)
from model.IAT_main import IAT  # noqa: E402

torch.set_num_threads(2)
_models = {}


def load(name):
    if name not in _models:
        f = {"exposure": "best_Epoch_exposure.pth", "fivek": "MIT_5K.pth"}[name]
        sd = torch.load(os.path.join(HERE, f), map_location="cpu", weights_only=True)
        m = IAT()
        m.load_state_dict(sd, strict=True)
        m.eval()
        _models[name] = m
    return _models[name]


@torch.no_grad()
def run(rgb01, name="exposure", canvas=1024):
    """rgb01: HxWx3 float sRGB in [0,1]. The global branch sees the image fitted into `canvas` (as Paris does);
    the local branch runs on the same proxy and its maps are upsampled to full size."""
    m = load(name)
    h, w, _ = rgb01.shape
    s = canvas / max(h, w)
    t = torch.from_numpy(np.ascontiguousarray(rgb01.transpose(2, 0, 1))).float().unsqueeze(0)
    small = torch.nn.functional.interpolate(t, size=(max(8, round(h * s)), max(8, round(w * s))), mode="area")
    mul, add = m.local_net(small)
    gamma, color = m.global_net(small)
    mul = torch.nn.functional.interpolate(mul, size=(h, w), mode="bilinear", align_corners=False)
    add = torch.nn.functional.interpolate(add, size=(h, w), mode="bilinear", align_corners=False)
    hi = (t * mul + add).permute(0, 2, 3, 1)[0]
    ccm = color[0]
    out = torch.tensordot(hi, ccm, dims=[[-1], [-1]]).clamp(min=1e-6) ** gamma[0]
    return out.clamp(0, 1).numpy(), float(gamma[0].mean()), ccm.numpy()
