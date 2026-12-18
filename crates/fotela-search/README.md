# fotela-search

The helper program behind fotela's search. It turns a photo or a search text
into a vector, so that fotela can rank photos by how well they match a
description. fotela starts it, sends it requests, and ends it when it has been
idle. People run it themselves only on another computer, for a fotela whose
own computer is too small for the model (below).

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

After a new pipeline the one before is kept for one release (`pack::PREVIOUS`,
matched with its code in `family.rs`), so that fotela searches under the old
identity while it makes the new vectors.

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
| `{"hello": 1}` | `{"helper": "<version>", "pipeline": "...", "memory": <bytes>, "packs": [{"id", "name", "family", "dim", "licence", "size", "identity", "previous", "installed"}]}`: `memory` is the computer's (its container's limit when less); `previous`, the pack's identities under the pipelines kept from before |
| `{"load": "eg2"}` | `{"identity": "eg2-6fdcc303", "dim": 512}`; the pack in use is let go first |
| `{"load": "eg2", "identity": "…"}` | the same under one of `previous` (or its own identity); another is refused |
| `{"remove": "eg2"}` | `{"removed": true}`, or `false` when it was not installed; the pack is let go first when it is in use. The folder is moved aside, then removed |
| `{"photo": [w, h], "bytes": w*h*3}` then the pixels (upright RGB, rows top to bottom; each side 1 to 4096) | `{"identity": ..., "vector": [...]}`, of unit length |
| `{"text": "..."}` (1 to 4096 bytes) | the same |
| `{"threads": n}` | `{"threads": n}`: the matrix products use `n` threads from the next request on |
| `{"download": "eg2"}` | `{"progress": {"done", "total"}}` lines (bytes, about every second), then `{"downloaded": "eg2", "identity": ...}`: the pack downloaded from its fixed addresses and installed as `install` does. Ending the session cancels it |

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

`fotela-search download --models <dir> <id>` downloads the pack's files from
the addresses listed in the helper (a release of `fotela-app/fotela` on GitHub)
and installs them the same way, saying how far it has come on stderr. It
connects only over HTTPS, redirects included, and checks the certificates
against the computer's own store (on Linux, its CA certificates, which a slim
container must have installed); each file's SHA-256 decides what is installed.
`HTTPS_PROXY` and `NO_PROXY` are honoured. It gives up after 30 s without a
connection or 60 s without a byte; an interrupted download starts again from
the beginning. Nothing else in the helper connects anywhere.

## On another computer

`fotela-search serve --listen <address> --models <dir>` is the same helper for
a fotela on another computer, over TLS 1.3 (`src/listen.rs`):

- At its first start it makes a key, a self-signed certificate and a token in
  `<dir>/remote/` (readable by their owner only) and prints, on stdout, the
  address it listens on and its pairing code: `fs1.<token>.<SHA-256 of the
  certificate>`. `fotela-search pair --models <dir>` prints the code again;
  `--reset` makes a new token, which unpairs every fotela that had the old one
  at once (the token is read again for each connection).
- fotela checks the certificate by its SHA-256 and the handshake's signature
  with it; no certificate authority is involved.
- On each connection the first line must be `{"token", "low_priority"}`, sent
  within 10 seconds of connecting, handshake included; the token is compared in
  constant time and nothing else is read before it. It is answered
  `{"paired": "fotela-search <version>"}`, or `{"error": ...}` and the
  connection is closed.
- Then the front runs `fotela-search serve --models <dir>` (with
  `--low-priority` when asked) for that connection and passes requests and
  answers as above. A closed connection ends that process, giving its memory
  back; a request it cannot read ends that connection, answered
  `{"error": "fotela-search failed on this request"}`, never the front.
- At most four connections at once (a model switch holds two); one more is
  closed at once. A connection with no request for an hour is closed.

`fotela-search --version` prints the version.

## Measured (M5, 2026-12-17)

Loaded in 1.1 s; one photo in 425 ms on one thread, 351 ms on four; 2.2 GB at most for photos and
queries together. Query vectors equal to PyTorch's (cosine 1.0); photo vectors
equal to the bake-off's (`docs/plans/research_notes/photo-search-bakeoff.md`).
