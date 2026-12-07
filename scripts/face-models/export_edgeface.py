"""Export EdgeFace-base to ONNX and check onnxruntime against PyTorch.

Run by scripts/convert-edgeface.sh, in a virtual environment made from
requirements.txt beside this file:
    python -I export_edgeface.py --repo <edgeface checkout> --out <file.onnx> [--opset 17]

The same requirements give the same bytes on every run (checked 2026-12-04 on
macOS arm64, Python 3.12); the shell script checks the result's SHA-256.

Model contract of the exported file:
    input  "input"     float32 [batch, 3, 112, 112], RGB, (x/255 - 0.5) / 0.5, an aligned face
    output "embedding" float32 [batch, 512], not L2-normalised (normalise before cosine)

Exits 1 if any row's cosine (onnxruntime vs PyTorch) is below --min-cos.
"""
import argparse
import hashlib
import sys
from pathlib import Path

import numpy as np
import onnx
import onnxruntime as ort
import torch


def structured_inputs(rng):
    """Images in [-1, 1] that are not noise: flat fields, ramps, a checkerboard, a disc."""
    yy, xx = np.mgrid[0:112, 0:112].astype(np.float32) / 111.0
    flat_black = np.full((3, 112, 112), -1.0, np.float32)
    flat_grey = np.zeros((3, 112, 112), np.float32)
    ramp = np.stack([xx, yy, (xx + yy) / 2]) * 2 - 1
    checker = np.where(((np.arange(112)[:, None] // 8) + (np.arange(112)[None, :] // 8)) % 2 == 0, 0.8, -0.8)
    checker = np.broadcast_to(checker, (3, 112, 112)).astype(np.float32)
    disc = (((xx - 0.5) ** 2 + (yy - 0.45) ** 2) < 0.12).astype(np.float32)
    face_like = np.stack([disc * 0.6, disc * 0.2, disc * 0.0]) * 2 - 1 + rng.normal(0, 0.05, (3, 112, 112)).astype(np.float32)
    return np.stack([flat_black, flat_grey, ramp, checker, face_like]).astype(np.float32)


def cosine_rows(a, b):
    a = a / np.linalg.norm(a, axis=1, keepdims=True)
    b = b / np.linalg.norm(b, axis=1, keepdims=True)
    return (a * b).sum(axis=1)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--repo", required=True, type=Path, help="checkout of github.com/otroshi/edgeface")
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--opset", type=int, default=17)
    ap.add_argument("--min-cos", type=float, default=0.9999)
    args = ap.parse_args()

    sys.path.insert(0, str(args.repo.resolve()))
    from backbones import get_model  # the repo's own model code

    model = get_model("edgeface_base")
    state = torch.load(args.repo / "checkpoints" / "edgeface_base.pt", map_location="cpu", weights_only=True)
    model.load_state_dict(state, strict=True)
    model.eval()

    args.out.parent.mkdir(parents=True, exist_ok=True)
    dummy = torch.zeros(2, 3, 112, 112)
    with torch.no_grad():
        torch.onnx.export(
            model,
            (dummy,),
            str(args.out),
            input_names=["input"],
            output_names=["embedding"],
            dynamic_axes={"input": {0: "batch"}, "embedding": {0: "batch"}},
            opset_version=args.opset,
            do_constant_folding=True,
            dynamo=False,
        )
    m = onnx.load(str(args.out))
    onnx.checker.check_model(m, full_check=True)

    rng = np.random.default_rng(20261204)
    cases = {
        "normal(0,0.5) clipped, batch 1": np.clip(rng.normal(0, 0.5, (1, 3, 112, 112)), -1, 1),
        "uniform(-1,1), batch 7": rng.uniform(-1, 1, (7, 3, 112, 112)),
        "structured, batch 5": structured_inputs(rng),
        "uniform(-1,1), batch 16": rng.uniform(-1, 1, (16, 3, 112, 112)),
    }
    sess = ort.InferenceSession(str(args.out), providers=["CPUExecutionProvider"])
    worst = 1.0
    for name, x in cases.items():
        x = x.astype(np.float32)
        with torch.no_grad():
            ref = model(torch.from_numpy(x)).numpy()
        got = sess.run(["embedding"], {"input": x})[0]
        cos = cosine_rows(ref, got)
        worst = min(worst, float(cos.min()))
        print(f"{name:34s} shape {got.shape}  min cos {cos.min():.8f}  max abs diff {np.abs(ref - got).max():.3e}")

    data = args.out.read_bytes()
    print(f"wrote {args.out}  {len(data)} bytes  sha256 {hashlib.sha256(data).hexdigest()}")
    print(f"opset {[(o.domain or 'ai.onnx', o.version) for o in m.opset_import]}  torch {torch.__version__}  onnxruntime {ort.__version__}")
    print(f"worst row cosine {worst:.8f} (bar {args.min_cos})")
    sys.exit(0 if worst >= args.min_cos else 1)


if __name__ == "__main__":
    main()
