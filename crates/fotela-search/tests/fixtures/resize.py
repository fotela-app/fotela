"""Makes the resize fixtures: torchvision's uint8 antialiased bicubic, as
transformers' Gemma 4 image processor calls it. Run from this folder with
torch and torchvision installed (scripts/search-pack/requirements.txt):

    python -I resize.py
"""
import torch
import torchvision.transforms.v2.functional as F


def pattern(w, h):
    t = torch.empty(3, h, w, dtype=torch.uint8)
    for y in range(h):
        for x in range(w):
            for c in range(3):
                t[c, y, x] = (x * 7 + y * 13 + c * 61 + (x * y) % 17 * 5) % 256
    return t


for (w, h, ow, oh) in [(97, 61, 48, 32), (40, 30, 96, 48)]:
    out = F.resize(pattern(w, h), [oh, ow], interpolation=F.InterpolationMode.BICUBIC, antialias=True)
    with open(f"resize-{w}x{h}-{ow}x{oh}.rgb", "wb") as f:
        f.write(out.permute(1, 2, 0).contiguous().numpy().tobytes())
