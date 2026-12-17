# fotela-search

The helper program behind fotela's search. It turns a photo or a search text
into a vector, so that fotela can rank photos by how well they match a
description. fotela starts it, sends it requests, and ends it when it has been
idle; people never run it themselves.

It is a program of its own so that the neural-network runtime (tract) is never
linked into fotela, and a crash or a memory spike while a model runs ends this
process only.

## The model pack

`--model <dir>` names a folder fotela installed: the model's files and a
`pack.json` fotela writes from the list of packs it knows. The manifest names
the pack's family (the code that runs it), the length of its vectors and the
family's parameters; the helper checks that each file it lists is there with
its size. The identity in every answer is the pack's id and the first eight hex
digits of BLAKE3 over the helper's pipeline name and the manifest's bytes:
vectors of two identities are never compared.

The one family is `eg2`, EmbeddingGemma 2 (Apache-2.0, with the Gemma
Prohibited Use Policy): Google's published photo encoder and a backbone that
photos and queries share, exported by `scripts/search-pack/export_eg2.py`. A
token's embedding is read from the token table's file, not held in memory.

## Contract

`fotela-search serve --model <dir> [--low-priority]` loads the pack and answers
requests on stdin until it ends. Each request is one line of JSON, followed by
`bytes` bytes when it says so; each answer is one line of JSON.

| Request | Answer |
| --- | --- |
| `{"hello": 1}` | `{"identity": "eg2-1a2b3c4d", "dim": 512, "name": "EmbeddingGemma 2"}` |
| `{"photo": [w, h], "bytes": w*h*3}` then the pixels (upright RGB, rows top to bottom; each side 1 to 4096) | `{"identity": ..., "vector": [...]}`, of unit length |
| `{"text": "..."}` (1 to 4096 bytes) | the same |
| `{"speed": {"threads": n, "busy": 0.5}}` | `{"speed": {...}}`: from now on the matrix products use `n` threads, and after each photo the helper waits so that it is busy only that share of the time |

A request that fails is answered `{"error": "..."}` and the helper goes on. A
request it cannot read ends it with exit status 1 and one line on stderr.
`--low-priority` lowers its CPU priority to the lowest (nice 19) before it loads
anything; on Windows fotela starts it in the idle priority class instead.

`fotela-search --version` prints the version.

## Measured (M5, 2026-12-17)

Loaded in 1.5 s; one photo in 444 ms on one thread; 2.2 GB at most for photos and
queries together. Query vectors equal to PyTorch's (cosine 1.0); photo vectors
equal to the bake-off's (`docs/plans/research_notes/photo-search-bakeoff.md`).
