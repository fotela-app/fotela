# Known search vectors

What each search pack must give for the photos and texts of `KNOWN` in
`src/search.rs` before fotela uses it: one file per pack identity, written by
the helper on the machine the pack was made on. A pack is used only when every
vector it gives is within a cosine of 0.999 of these (the matrix kernels differ
a little between processors) and each photo is nearer its own text than the
other's.

The photos are `../faces/apollo11.jpg` and `../faces/williams-2004.jpg`
(public domain, see `../faces/README.md`), decoded as fotela decodes a JPEG.

| File | Written |
| --- | --- |
| `eg2q8-86e5e51a.json` | 2026-12-26, macOS 27 on an M5, tract 0.23.12: at least 0.9999 with those of `eg2-6fdcc303` |
| `eg2-6fdcc303.json` | 2026-12-17, macOS 27 on an M5, fotela-search 0.x with tract 0.23.11 |

To write one again, with the pack installed:

```sh
FOTELA_SEARCH_DIR=$PWD/target/release FOTELA_SEARCH_MODELS=<models folder> FOTELA_SEARCH_PACK=eg2 \
  cargo test -p fotela-media --lib search::tests::write_the_known_vectors -- --ignored
```

With EmbeddingGemma 2, in both packs, the cosines of each photo with "three men" and "a woman
astronaut in front of a flag" are 0.743 and 0.652 for the Apollo 11 crew, and
0.596 and 0.798 for Sunita Williams.
