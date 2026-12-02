# Scene labels for test photos, exactly as the app makes them: the photo stretched to 512x512,
# ImageNet normalisation, SegFormer-B0 ADE20K, argmax over 150 classes on the 128x128 output.
# usage: python3 -I scene_labels.py model.onnx photo.jpg [...]  -> writes photo.scene (128*128 bytes)
import sys, numpy as np, onnxruntime as ort
from PIL import Image
sess = ort.InferenceSession(sys.argv[1], providers=["CPUExecutionProvider"])
mean = np.array([0.485, 0.456, 0.406], np.float32); std = np.array([0.229, 0.224, 0.225], np.float32)
for p in sys.argv[2:]:
    im = Image.open(p).convert("RGB").resize((512, 512), Image.BILINEAR)
    x = ((np.asarray(im, np.float32) / 255.0 - mean) / std).transpose(2, 0, 1)[None]
    logits = sess.run(None, {"pixel_values": x})[0][0]
    lab = logits.argmax(0).astype(np.uint8)
    assert lab.shape == (128, 128)
    out = p.rsplit(".", 1)[0] + ".scene"
    lab.tofile(out)
    vals, counts = np.unique(lab, return_counts=True)
    top = sorted(zip(counts, vals), reverse=True)[:5]
    print(p.split("/")[-1], " ".join(f"{v}:{c*100//lab.size}%" for c, v in top))
