---
title: The encrypted mode's format
status: draft
last_reviewed: 2026-12-01
applies_to: []
---

# The encrypted mode's format

## Appendix A: Format specification of the encrypted mode (to be built in P5)

**This specification has not been reviewed by a cryptography expert.** Before it is built, at
least two things must be done: cross-check the test vectors against an independent
implementation, and have someone who knows the field read it.

### A.1 Keys

The key hierarchy of plan §3.8 still holds; this section only adds how keys are derived. Every
derivation uses BLAKE3's `derive_key` mode with a fixed context string:

| Derived key | Input key material | Context string |
|---|---|---|
| File key | Library DEK ‖ file salt | `fotela v1 file key` |
| Blob naming key `K_name` | Library DEK | `fotela v1 blob name` |
| Database key | System key SK | `fotela v1 index db` |
| System file key | SK ‖ file salt | `fotela v1 system file key` |

`blob_id = BLAKE3 keyed_hash(K_name, plaintext)`, the first 32 bytes, in hexadecimal.

### A.2 The container

```
Offset  Length  Content
0       6       magic "FOTELA"
6       1       format version = 1
7       1       kind: 1 original, 2 sidecar, 3 derived file, 4 system document, 5 journal segment
8       16      library_id (zeros for a system document)
24      1       base-2 logarithm of the chunk size = 20 (1 MiB)
25      16      file salt (random)
41      7       nonce prefix (random)
48      16      reserved, zeros
64      …       ciphertext chunks
```

- AEAD: ChaCha20-Poly1305. Each ciphertext chunk = plaintext chunk + a 16-byte tag.
- The nonce (12 bytes) = 7-byte prefix ‖ 4-byte big-endian chunk number ‖ 1-byte last-chunk flag
  (1 for the last chunk, 0 for every other). This is the layout of the common STREAM
  construction. **When building it, prefer RustCrypto's existing STREAM implementation; its exact
  crate name and the details of its layout are still to be checked again.** Where they differ,
  the existing implementation wins and this table is revised.
- The AAD of every chunk is the whole 64-byte file header.
- An empty file still has a last chunk (plaintext length 0).
- Range reads: chunk *i* is at offset `64 + i × (2^20 + 16)`. The plaintext length follows from
  the file size.

Tampering that can be detected: chunks reordered (the number does not match), truncation (no
chunk carries the last-chunk flag), chunks swapped between files (the file key differs), a
changed file header (the AAD does not match).

### A.3 The journal in encrypted mode

A container cannot be appended to once it is sealed as a whole, so the current segment uses a
record format:

```
Segment header (64 bytes, as in A.2, kind = 5)
Repeated: 4-byte big-endian length ‖ ciphertext (plaintext record + 16-byte tag)
```

The nonce of each record = 7-byte prefix ‖ 4-byte big-endian record number (within the segment,
from 0) ‖ 0. AAD = the segment header. The plaintext is the same JSON line as in §5.4. Once a
segment is sealed it is checked the same way as in plaintext mode (the hash is recorded in the
next segment's header, computed over the ciphertext).

### A.4 Test vectors

They are produced with the P5 implementation and kept in the repository. P0 delivers only this
specification, not the vectors. They use a fixed DEK, salt and prefix, and cover these plaintext
lengths: 0, 1, 2^20 − 1, 2^20, 2^20 + 1, 3 × 2^20. Each vector is made by the Rust
implementation, and then decrypted and compared by an independent implementation as a script (in
another language, with other libraries).

---
