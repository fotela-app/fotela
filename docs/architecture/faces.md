---
title: Faces
status: current
last_reviewed: 2026-12-05
applies_to: [crates/fotela-faces/, crates/fotela-media/src/faces.rs, crates/fotela-media/assets/faces/, scripts/fetch-face-models.sh, scripts/convert-edgeface.sh, scripts/face-models/]
---

# Faces

Faces are found and described by a separate program, `fotela-faces` (`crates/fotela-faces`),
which `cargo build` puts next to `fotela`. It is the only crate allowed to depend on the
neural-network runtime, `tract-onnx`, so a crash or a memory spike in a model ends that process
and never `serve`. Its model files are in the folder `fotela-face-models/` beside it, fetched or
converted by `scripts/fetch-face-models.sh`, never downloaded when fotela runs.
`fotela-media/src/faces.rs` looks for both only in `FOTELA_FACES_DIR` when that is set, otherwise
next to the executable, never on `PATH`. A model is used only after it passes a check on four
public-domain photographs. SFace, the default, must pass for faces to be offered at all; EdgeFace
is offered as well when its file is there and it passes. `FOTELA_TEST_FACES=included=works` makes
the face tests fail when the helper or either model is missing.

What is built so far is the helper and the call into it. Storing faces, grouping them into
people, the journal operations, `serve` and the page are not built yet.

## The helper

The program's contract (arguments, the JSON it writes, exit codes) is in
`crates/fotela-faces/README.md`. In short: a binary PPM goes in on standard input, and one JSON
object comes out on standard output with the model's version and, for each face, its box, five
landmarks, the detector's score and a unit vector. `fotela-media` pipes the picture through
`child::run`, the same code that runs `fotela-raw`, so nothing touches the disk.

The pipeline is OpenCV's, rewritten in Rust:

1. **Finding faces**: YuNet (`face_detection_yunet_2026may.onnx`) runs on the whole picture,
   padded to a multiple of 32. Its outputs are decoded and overlapping boxes dropped as OpenCV's
   `FaceDetectorYN` does (score threshold 0.6, overlap 0.3, at most 5000).
2. **Cutting each face out upright**: the similarity that moves the five landmarks closest to a
   fixed 112 × 112 template (closed-form least squares, Umeyama without reflection), then a
   bilinear resampling.
3. **Describing it**: SFace (128 numbers) or EdgeFace-base (512 numbers), scaled to unit length.
   Two faces are compared by the dot product of their vectors.

It was checked against OpenCV and onnxruntime on 2026-12-05, on seven photographs with 1 to 17
faces each: the same faces, boxes and landmarks within 0.0001 pixels, scores within 1e-7, and every
vector's cosine to the reference's at least 0.999999, for both recognition models.

`tract-onnx` is pinned to 0.23.11, which needs Rust 1.91, so `fotela-faces` declares
`rust-version = "1.91"` while the rest of the workspace stays at 1.89. Version 0.22.1, which
builds on 1.89, ran the recognition models 3.3 times slower and gave wrong EdgeFace vectors
(cosine 0.70 to the reference) when the batch size was left symbolic.

## Where the files are

| Path | What |
| --- | --- |
| `target/<profile>/fotela-faces` | The program, built by cargo like `fotela-raw` |
| `target/<profile>/fotela-face-models/` | The three model files, `MANIFEST.txt` and `licenses/` |

The models are in a folder of their own, not in a `fotela-faces/` folder like `fotela-heif/` and
`fotela-video/`, because cargo already puts the program at `target/<profile>/fotela-faces`.
`FOTELA_FACES_DIR` names the folder holding both, as `FOTELA_RAW_DIR` does for `fotela-raw`.
When it is set and not empty it is the only place looked in (pointing it at an empty folder is how
"no faces" is arranged); otherwise it is the executable's folder after symbolic links, with
cargo's `deps/` and `build/<package>/<hash>/out/` taken as `target/<profile>/`
(`raw::helper_folder`, shared by both helpers).

`scripts/package-release.sh` does not ship the helper or the models yet; nor does the Docker
image.

## The models and their licences

| File | Model | Licence | Size | Where from |
| --- | --- | --- | --- | --- |
| `face_detection_yunet_2026may.onnx` | YuNet | MIT | 230 KB | OpenCV zoo, by pinned commit and SHA-256 |
| `face_recognition_sface_2021dec.onnx` | SFace | Apache-2.0 | 39 MB | OpenCV zoo, by pinned commit and SHA-256 |
| `edgeface_base.onnx` | EdgeFace-base (Idiap) | CC BY-NC-SA 4.0 | 73 MB | Converted from the PyTorch checkpoint, pinned SHA-256 |

The pins are in `scripts/face-models/pins.sh`. EdgeFace's weights are for personal,
non-commercial use only (the user's decision of 2026-12-05 is to ship it as a separate file with
its licence and attribution, never inside a binary, and to label it so when an administrator
chooses it). `scripts/face-models/NOTICE-EdgeFace` gives the authors, the licence, a link and what
was changed; the fetch script copies it into `licenses/` only when EdgeFace is installed. The
model files are data the helper reads, not Rust dependencies, so `cargo deny` does not see them
(see [dependencies](../reference/dependencies.md)).

`scripts/fetch-face-models.sh <dir>` installs into `<dir>/fotela-face-models/`. It downloads YuNet
and SFace from the OpenCV zoo's git-lfs media URLs at a pinned commit, and EdgeFace from a
`fotela-app` GitHub release. Every file is checked against its SHA-256 before it is put in place;
a wrong file is deleted and the script fails. The release asset does not exist yet (publishing it
is the user's step): until it does, the script says so, installs YuNet and SFace, and exits 0,
because SFace alone is a working install. A file already there with the right hash is not fetched
again.

`scripts/convert-edgeface.sh <dir>` makes the EdgeFace file from source instead. It downloads
Idiap's repository at a pinned commit, checks the checkpoint's SHA-256, creates a Python 3.12
environment with `uv` from the frozen `scripts/face-models/requirements.txt`, exports the ONNX
file (`scripts/face-models/export_edgeface.py`, which also compares it with PyTorch on random
faces) and checks it against the same pinned SHA-256, then runs the fetch script. On 2026-12-05
the export gave the pinned file byte for byte, and its outputs matched PyTorch's to a cosine of
0.99999988 at worst. Only the maintainer needs `uv`; users never install Python or PyTorch.

## The version of a vector

Vectors of different models, or of the same model run differently, cannot be compared. The
helper names each answer `<model>-<8 hex digits>`, for example `sface-d7911c85`: the start of a
BLAKE3 hash over the pipeline's name (`PIPELINE` in `crates/fotela-faces/src/models.rs`), the
detector file's hash and the recognition file's hash. Another model file gives another version on
its own; a change to decoding, alignment or input scaling must change `PIPELINE`. The current
versions are `sface-d7911c85` and `edgeface-233ad9e1`.

`fotela-media` refuses an answer whose version is not the asked model's name followed by eight
lowercase hex digits, and a `FaceEngine` refuses an answer whose version differs from the one that
passed its check (the files changed while fotela ran).

## The check before use

`FaceHelper::check` runs a model on the photographs in `KNOWN_FACES`
(`crates/fotela-media/assets/faces/`, with their sources in its `README.md`): Sunita Williams in
2004 and in 2018, Peggy Whitson in 2001, and the Apollo 11 crew (three faces). All are NASA
photographs in the public domain, at most 640 pixels on the long edge and 100,000 bytes. A model
passes when:

- it finds exactly as many faces in each photograph as there are, each overlapping the known box
  by at least 0.7 (intersection over union), so that small differences between processors do not
  matter but a face found in the wrong place does;
- the two photographs of Sunita Williams, fourteen years apart, are more alike than any two
  different people by at least 0.2 (`KNOWN_MARGIN`). Two faces in one photograph count as
  different people.

Measured on 2026-12-05: SFace 0.625 for the same person against 0.250 at most for different
people; EdgeFace 0.685 against 0.146.

`FaceHelper::works` checks every model and returns a `FaceEngine` with the ones that passed, SFace
first, or an error when SFace fails. `face_engine()` does this once per process; it takes about
1.3 seconds with both models (eight runs of the helper). Nothing calls it yet outside the tests.

The answer is also checked at the boundary on every call: each vector must have the model's
length, unit length within 0.001 and finite numbers, and each score must be between 0 and 1.

## Time and memory

Measured on 2026-12-05 on an Apple M5 Mac, release build, one helper run per picture (the start,
reading and hashing the model files, building the plans, and the run):

| Picture | Faces | SFace | EdgeFace |
| --- | --- | --- | --- |
| `williams-2004.jpg`, 512 × 640 | 1 | 110 ms | 143 ms |
| `williams-2018.jpg`, 480 × 640 | 1 | 106 ms | 142 ms |
| `whitson-2001.jpg`, 640 × 640 | 1 | 112 ms | 145 ms |
| `apollo11.jpg`, 640 × 503 | 3 | 127 ms | 159 ms |
| `apollo11.jpg` scaled to 1440 × 1132 | 3 | 170 ms | 240 ms |

Much of it is paid once per run: a 32 × 32 picture with no face takes 44 ms with SFace and 62 ms
with EdgeFace (reading and hashing both files for the version, and building and running the
detector; the recognition model is not built when there is no face), and starting the program
alone takes 3 ms. Peak memory is 200 MB (SFace) and 360 MB (EdgeFace) for a 640-pixel picture,
285 MB and 460 MB at 1440 pixels. The helper takes one picture per run. If a whole library turns
out too slow, a helper that takes many pictures per run would pay that cost once.

Linux and Windows have not been tried. The CI does not fetch the models, so there the face tests
report NOT TESTED.

## Tests

- `crates/fotela-faces`: unit tests of the PPM reader, YuNet's decoding and overlap removal, the
  similarity fit (against a numpy Umeyama reference) and the warp, all on synthetic input; and
  `tests/cli.rs`, which runs the program on usage errors, a missing detector, a missing EdgeFace
  file (only `--model edgeface` fails) and bad input.
- `crates/fotela-media/src/faces.rs`: reading and refusing answers, a missing helper, a picture
  too large, and stand-in helpers that fail, hang or answer for another version (Unix); and, with
  the real helper, the check, every known photograph, and SFace still offered when EdgeFace's file
  is missing.

`FOTELA_TEST_FACES` says what the environment has, as `FOTELA_TEST_VIDEO` does: a list of
`name=state`, where the name is `included` (the helper with both of its models), `sface` or
`edgeface`, and the state `works` or `refused`. A model said to work that does not pass fails the
tests; without the variable a model that does not pass prints NOT TESTED.

```sh
cargo build --release
scripts/fetch-face-models.sh target/release        # or scripts/convert-edgeface.sh target/release
FOTELA_FACES_DIR=$PWD/target/release FOTELA_TEST_FACES=included=works cargo test -p fotela-media faces
```

`FOTELA_FACES_DIR` must be an absolute path, because test programs run from their crate's folder.
