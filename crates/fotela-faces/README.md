# fotela-faces

A small separate program that finds the faces in a picture and describes each
one as a vector, so that fotela can group photos of the same person. fotela
never links the neural-network runtime (`tract`): it runs this program as a
child process, so a crash or a memory spike while a model runs ends this
process, not fotela.

fotela finds it next to its own executable, or in the folder named by the
`FOTELA_FACES_DIR` environment variable (and only there when that is set),
never on `PATH`. The models are in the folder `fotela-face-models/` beside it
(`scripts/fetch-face-models.sh`). Before using a model, fotela checks it on
known photographs (`crates/fotela-media/src/faces.rs`). See
`docs/architecture/faces.md`.

## Interface

- `fotela-faces detect --models <dir> --model sface|edgeface [--min-score <s>]`:
  reads one binary PPM (P6, 8 bits per channel, RGB, at most 4096 pixels on
  each side) from stdin and writes one JSON object, one line, to stdout.
  `--more-models <dir>`, here and with `serve`, names a second folder, looked in
  for `edgeface_base.onnx` only, when it is not in the first: where fotela puts
  one an administrator downloaded.
- `fotela-faces serve --models <dir>`: answers requests on stdin, one after
  the other, until stdin ends (then it exits 0). This is how fotela runs it:
  the models are read and their plans built once, not once per picture.
- `fotela-faces --version`: prints `fotela-faces <version>` and exits 0.
- Anything else prints a usage line to stderr and exits 2.

```json
{"model": "sface-d7911c85",
 "faces": [{"box": [x, y, width, height],
            "landmarks": [[x, y], [x, y], [x, y], [x, y], [x, y]],
            "score": 0.93,
            "vector": [0.012, -0.087, ...]}]}
```

- `model` is the model's name and a version: the first 8 hex digits of a
  BLAKE3 hash over the pipeline's name (`PIPELINE` in `src/models.rs`), the
  detector file and the recognition model file. Another model file, or a
  change to the decoding, alignment or input scaling, gives another version.
- `box` and `landmarks` are in the picture's pixels. The landmarks are the eye
  on the picture's left, the other eye, the tip of the nose, the mouth corner
  on the picture's left and the other corner.
- `score` is the detector's confidence, at least `--min-score` (default 0.6).
  Faces are listed best first.
- `vector` has unit length: 128 numbers for SFace, 512 for EdgeFace.
  Vectors of different versions are never compared.

Model files, looked up in `--models` by these names only:

| File | What | Licence |
| --- | --- | --- |
| `face_detection_yunet_2026may.onnx` | YuNet: finds faces and five landmarks | MIT |
| `face_recognition_sface_2021dec.onnx` | SFace: the default recognition model | Apache-2.0 |
| `edgeface_base.onnx` | EdgeFace-base: more accurate | CC BY-NC-SA 4.0: personal, non-commercial use only |

A missing file fails only a request that needs it: without
`edgeface_base.onnx`, `--model sface` still works.

### `serve`

Each request is one line of JSON followed by exactly `bytes` bytes of PPM:

```json
{"detect": "sface", "bytes": 1234567}
{"detect": "sface", "min_score": 0.8, "bytes": 1234567}
{"describe": "edgeface", "landmarks": [[[x, y], [x, y], [x, y], [x, y], [x, y]]], "bytes": 1234567}
```

Each answer is one line of JSON, in the order of the requests:

- to `detect`, the object `detect` writes;
- to `describe`, `{"model": "<name>-<8 hex>", "vectors": [[...], ...]}`: one
  vector per entry of `landmarks`, in its order, the face cut out from those
  five points exactly as `detect` cuts out a face it found there. fotela uses
  it for a face found small in a preview, described again from a larger copy;
- to a request that failed (a picture that is not a PPM, a missing model file,
  landmarks that cannot be aligned), `{"error": "<one sentence>"}`. The
  program goes on with the next request.

A line that is not a request, one longer than 1 MiB, or a picture cut short
leaves no way to find the next request: the program writes one line on
stderr and exits 1.

The detector needs a plan for each picture size (a plan for any size runs about
three times slower). `serve` keeps the plans of the 8 sizes used last, so a
library's previews, which come in a few shapes, reuse them.

Exit codes of `detect`: 0 success, 1 the picture could not be read, a model
file is missing or broken, or the answer could not be written (one line
starting `fotela-faces: ` on stderr, nothing on stdout), 2 usage error.

The program reads stdin and the model files and nothing else, and opens no
network connection. It runs single-threaded.

## How it works

1. YuNet runs on the whole picture, padded with black at the right and bottom
   to a multiple of 32, as BGR values 0 to 255 (`src/yunet.rs`). Its twelve
   outputs are decoded and overlapping detections dropped as OpenCV's
   `FaceDetectorYN` does.
2. Each face is cut out upright: the similarity (turn, uniform scale, shift)
   that best moves its five landmarks onto a fixed 112 x 112 template, and a
   bilinear resampling with black outside the picture (`src/align.rs`).
3. The recognition model describes the crop: SFace takes RGB 0 to 255, EdgeFace
   RGB scaled to -1 to 1. The vector is scaled to unit length
   (`src/models.rs`).

Checked against OpenCV and onnxruntime on 2026-12-05 on seven photographs
(1 to 17 faces each): the same faces, boxes and landmarks within 0.0001
pixels, and every vector's cosine to the reference at least 0.999999, for both
recognition models.

## Trying it by hand

```sh
cargo build --release -p fotela-faces
scripts/fetch-face-models.sh target/release
target/release/fotela-faces --version
target/release/fotela-faces detect --models target/release/fotela-face-models --model sface < picture.ppm
```

## Licence

The source is AGPL-3.0-only, like the rest of fotela. The model files are not
part of the program; each comes with its licence in
`fotela-face-models/licenses/`.
