# fotela-search

The helper program behind fotela's search. It turns a photo or a search text
into a vector, so that fotela can rank photos by how well they match a
description. fotela starts it, sends it requests, and ends it when it has been
idle; people never run it themselves.

It is a program of its own so that the neural-network runtime (tract) is never
linked into fotela, and a crash or a memory spike while a model runs ends this
process only.

## Model packs

The packs the helper knows are listed in the helper itself (`src/pack.rs`), with
each file's SHA-256 and size and where it is published: a helper on another
computer downloads and checks a pack on its own. `--models <dir>` names the
folder packs are installed in, one folder each (`<dir>/eg2/`); `installed.json`
is written into it last, naming a hash of the files' names, SHA-256s and sizes,
so a folder that was not fully installed, or holds other files, is not used. A
new pipeline or new parameters for the same files keep it installed.

The identity is the pack's id and the first eight hex digits of BLAKE3 over the
helper's pipeline name and the pack's entry (its family, length, files with
their hashes and sizes, and the family's parameters; not its name, licence or
addresses): vectors of two identities are never compared.

The one family is `eg2`, EmbeddingGemma 2 (Apache-2.0, with the Gemma
Prohibited Use Policy): Google's published photo encoder and a backbone that
photos and queries share, made by `scripts/build-search-pack.sh`. A token's
embedding is read from the token table's file, not held in memory.

## Contract

`fotela-search serve --models <dir> [--low-priority]` answers requests on stdin
until it ends. Each request is one line of JSON, followed by `bytes` bytes when
it says so; each answer is one line of JSON.

| Request | Answer |
| --- | --- |
| `{"hello": 1}` | `{"helper": "<version>", "pipeline": "...", "packs": [{"id", "name", "family", "dim", "licence", "size", "identity", "installed"}]}` |
| `{"load": "eg2"}` | `{"identity": "eg2-6fdcc303", "dim": 512}`; the pack in use is let go first |
| `{"remove": "eg2"}` | `{"removed": true}`, or `false` when it was not installed; the pack is let go first when it is in use. The folder is moved aside, then removed |
| `{"photo": [w, h], "bytes": w*h*3}` then the pixels (upright RGB, rows top to bottom; each side 1 to 4096) | `{"identity": ..., "vector": [...]}`, of unit length |
| `{"text": "..."}` (1 to 4096 bytes) | the same |
| `{"threads": n}` | `{"threads": n}`: the matrix products use `n` threads from the next request on |

A request that fails is answered `{"error": "..."}` and the helper goes on. A
request it cannot read ends it with exit status 1 and one line on stderr.
`--low-priority` lowers its CPU priority to the lowest (nice 19) before it loads
anything; on Windows fotela starts it in the idle priority class instead. How
much of the time it is busy is fotela's to decide: it waits between photos,
so a query never waits behind a pause.

`fotela-search install --models <dir> <file>...` installs the pack whose files
are given (found by their names): each is copied into a staging folder and
checked against its SHA-256 as it is copied, and the folder is renamed into
place only when all match. It prints `{"installed": "eg2", "identity": ...}`.

`fotela-search --version` prints the version.

## Measured (M5, 2026-12-17)

Loaded in 1.1 s; one photo in 425 ms on one thread, 351 ms on four; 2.2 GB at most for photos and
queries together. Query vectors equal to PyTorch's (cosine 1.0); photo vectors
equal to the bake-off's (`docs/plans/research_notes/photo-search-bakeoff.md`).
