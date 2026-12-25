---
title: The encrypted mode's format
status: draft
last_reviewed: 2026-12-24
applies_to: [crates/fotela-seal/]
---

# The encrypted mode's format

## Appendix A: Format specification of the encrypted mode

**This specification has not been reviewed by a cryptographer, so its version is 0 and nobody should keep a photo in it.** The review comes before version 1; a fotela that writes version 1 refuses version 0. The code is `crates/fotela-seal`, and nothing in fotela uses it yet: `fotela init` makes plaintext data directories only.

What it is for: whoever runs the machine or the storage reads disks, snapshots and buckets, also at several points in time, and learns no picture, name or date from them. It is not against somebody who controls the running server.

**What it does not hide**: how many files there are, their exact sizes (which nearly identify a photo somebody already has), when each was written, and from each header the library's id and the kind of file.

**What it does not notice**: an older copy of a file or of the whole disk put back, a file removed, and records missing from the end of a file of records. So whoever has an older copy of `keys/keyring` and the passphrase of that time opens everything, also after the passphrase was changed.

All numbers are big-endian. `‖` joins bytes.

### A.1 Keys

| Key | What it is | Protected by |
|---|---|---|
| Master key `MK` | 32 random bytes, for one data directory | The passphrase, and separately the recovery code (A.4) |
| System key `SK` | 32 random bytes, for files that belong to no library | `MK` |
| Library key `DEK` | 32 random bytes, one for each library | `MK` |

From these, BLAKE3's `derive_key` mode makes the keys that are used. `K` is the `DEK` of the file's library, or `SK`.

| Derived key | Context string | Key material |
|---|---|---|
| File key | `fotela v1 file key` | `K` ‖ the file's salt (16) ‖ BLAKE3(kind (1) ‖ name) |
| Naming key `K_name` | `fotela v1 blob name` | `DEK` |
| Naming key `K_derived` | `fotela v1 derived name` | `DEK` |
| Header check | `fotela v1 header check` | the file key ‖ the header's first 48 bytes; the first 16 bytes of the result |
| Database key | `fotela v1 index db` | `SK` |

The `v1` in these texts is part of their names and does not follow the format's version.

**The name in the file key** ties a file to its place: two files of one library exchanged on the disk do not open. It is this text, in UTF-8, the same on every system:

| Kind | Name | Example |
|---|---|---|
| Original | its `blob_id` | `9f3c…` (64 characters) |
| Sidecar | the `blob_id` of the asset's primary original | `9f3c…` |
| Derived file | its kind ‖ `/` ‖ its `derived_id` | `256/0b71…` |
| Document of a library | its path inside the library's folder under `meta/` | `library.json`, `trash/01J….json` |
| Document of no library | its path inside the data directory (inside the cache folder for `db/`) | `meta/system/accounts.json`, `db/sessions.json` |
| Journal segment | `seg-` ‖ its first record's number, 12 digits | `seg-000000004097` |
| Upload | `u-` ‖ its id, with `.upload` for the bytes and `.json` for the state | `u-01J….upload` |

- `blob_id = keyed_hash(K_name, content_hash (32) ‖ n (4))`, 32 bytes in lowercase hexadecimal. `content_hash` is the BLAKE3 hash of the plaintext, and `n` is how many times this content was purged from the library before, 0 at first, counted from the journal by whoever calls the store. A purged name is therefore never used again, and a delete that a storage carries out late cannot hit the same photo imported anew.
- `derived_id = keyed_hash(K_derived, content_hash (32) ‖ the derived file's kind)`, written likewise.

The folders these files lie in are set down with the store, which is not built.

### A.2 The header and the two forms

Every sealed file begins with these 64 bytes:

```
Offset  Length  Content
0       6       magic "FOTELA"
6       1       format version = 0
7       1       kind: 1 original, 2 sidecar, 3 derived file, 4 document, 5 journal segment,
                6 upload, 7 kept for the vector table
8       16      library_id (zeros for a file that belongs to no library)
24      1       20: a container, with chunks of 2^20 bytes; 0: a file of records
25      16      file salt (random)
41      7       nonce prefix (random; zeros in a file of records)
48      16      header check (A.1)
```

A reader refuses any other value in the magic, version, kind and byte 24, and a kind or library other than the one it expects. **Then it makes the header check itself and compares.** So a wrong key or name is known before a chunk or a record is read. Without that, a journal of one record opened under a wrong key would look like a torn end (A.4) and be cut off.

**A container** is written whole: originals, sidecars, documents, derived files, sealed journal segments. Where one is replaced, as a document is, the new one is another file with another salt. **A file of records** grows or changes in place: the open journal segment, an upload being received. **The vector table's form is not fixed**: search opens every vector of a library, so it waits for a measurement.

### A.3 The container

After the header come the chunks: each is up to 2^20 bytes of plaintext, sealed, with its 16-byte tag.

- AEAD: ChaCha20-Poly1305 with the file key.
- Nonce (12 bytes) = nonce prefix (7) ‖ chunk number from 0 (4) ‖ 1 for the last chunk, 0 for every other (1). This is `StreamBE32` of the crate `aead-stream`, the STREAM construction.
- The AAD of every chunk is the whole header.
- Every chunk but the last is full. The last holds 1 to 2^20 bytes. Only an empty file has an empty chunk, and it has exactly that one. So a plaintext has one possible length on the disk, and a file of another length is damaged.
- Chunk *i* begins at `64 + i × (2^20 + 16)`, and any chunk opens without the others.
- **A reader opens the last chunk before it says how long the file is.** That is what notices a file cut off between two chunks. It may leave that out when it knows the length from elsewhere in the library, as a sidecar gives an original's.

Noticed: chunks reordered, repeated, removed or exchanged, a changed header, a file under another file's name.

### A.4 The file of records

After the header come the records:

```
Length  Content
4       length L of the sealed text, its tag included; 16 to 2^24 + 16
4       the first 4 bytes of BLAKE3(L (4))
24      nonce (random, new for every record that is written)
L       sealed text ‖ tag (16)
```

- AEAD: XChaCha20-Poly1305 with the file key.
- AAD = header (64) ‖ the record's number in the file, from 0 (8).
- **The end of a file that grows.** These are a record that was being written when the machine stopped, and are cut off, as a torn line of a plaintext journal is: fewer than 8 bytes; a sound length with fewer bytes after it than it says; nothing but zeros up to the end; and a last record that is as long as it says but does not open, since its length can reach the disk before its text. Anything else that does not open, a length outside its limits too, is damage, and nothing after it is removed. The 4 check bytes are there for this: without them one damaged length would make the rest of the journal look torn.

**Why the nonce is random.** The first draft used the record's number. A torn record is cut off and the next takes its number, and a restored copy goes on from an older end: both would seal two texts with one key and one nonce.

A record of the journal is the JSON line of §5.4 without its line end. When a segment is sealed it is written anew as a container that holds those lines as a plaintext segment has them, and the hash in the next segment's header is of the container's bytes.

### A.5 The keyring

`keys/keyring` holds the keys, each sealed under another. It is JSON, readable as it is, and is backed up with everything else. All byte strings are lowercase hexadecimal.

```json
{
  "v": 0,
  "passphrase": { "kdf": "argon2id", "m_kib": 65536, "t": 3, "p": 1, "salt": "…", "nonce": "…", "sealed": "…" },
  "recovery":   { "kdf": "argon2id", "m_kib": 65536, "t": 3, "p": 1, "salt": "…", "nonce": "…", "sealed": "…" },
  "system":     { "nonce": "…", "sealed": "…" },
  "libraries":  [ { "library_id": "…", "nonce": "…", "sealed": "…" } ]
}
```

- `passphrase` and `recovery` each hold `MK`, sealed under Argon2id (version 0x13, 32 bytes) of the passphrase or the recovery code with a random 16-byte salt. The numbers are recorded, so that later ones can differ. A reader refuses more than 1 GiB or 16 passes.
- `system` and `libraries` hold `SK` and the `DEK`s, sealed under `MK`.
- Every sealing is XChaCha20-Poly1305 with a random 24-byte nonce. AAD = `fotela v1 keyring` ‖ `/passphrase`, `/recovery`, `/system`, or `/library/` ‖ the library's id as text. So no entry can take another's place.
- Changing the passphrase replaces `passphrase` and touches no other file.

**The recovery code** is 128 random bits as 26 characters of Crockford's base 32, in groups: `XXXXX-XXXXX-XXXXX-XXXXX-XXXXXX`. A passphrase that fotela makes looks the same. Anything typed that reads as such a code, whatever its case, spaces and hyphens, and with `O` for 0 and `I` or `L` for 1, goes into Argon2id as the 26 capitals. Anything else is a passphrase of the person's own, and goes in as the bytes that were typed, without the line end. It has only the printable characters of ASCII: another keyboard may build `é` from other bytes, and would lock its owner out.

### A.6 Test vectors

`crates/fotela-seal/vectors/vectors.json`, with fixed keys, salts and nonces: containers of 0, 1, 2^20 − 1, 2^20, 2^20 + 1 and 3 × 2^20 bytes (the long ones as a digest), records, twelve files of records that a crash or damage left with what a reader makes of each, names, and a keyring with its passphrase and recovery code. The Rust tests make each one again byte for byte.

`crates/fotela-seal/vectors/open.py` is the independent implementation: Python, with OpenSSL's ChaCha20-Poly1305 and Argon2id and its own BLAKE3 and HChaCha20. It opens every vector and makes every one again. It is also the promise that a library can be read without fotela.
