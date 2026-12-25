---
title: The encrypted mode
status: draft
last_reviewed: 2026-12-25
applies_to: [crates/fotela-store/src/sealed/, crates/fotela-store/src/waiting.rs, crates/fotela-core/src/instance.rs, crates/fotela/src/passphrase.rs]
---

# The encrypted mode

An encrypted data directory keeps everything a person put in it sealed, so that whoever holds the disk learns no picture, name or date from it. **The format ([encrypted-format](../reference/encrypted-format.md)) is a draft, version 0, until a cryptographer has reviewed it: keep no photo only there.** fotela says so each time it opens such a directory. How to make and open one is in [running fotela](../guides/running-fotela.md). This page is about the code; the bytes, the names, the folders and what the encryption does not hide are on that page.

## How it fits in

A data directory is plaintext or encrypted as a whole. `Stores::sealed` holds a `SealedStore` where a plaintext directory has a `PlainStore`; code above `fotela-store` sees the same traits and the same `Stores`. All cryptography is in `fotela-seal`, which does no IO; `fotela-store` decides which file is sealed under which name and does the IO.

| Part | Holds |
| --- | --- |
| `sealed/keys.rs`, `Keys` | The unlocked keyring, shared by every store and cache file of one process. `Keys::create` never writes over a keyring; `Keys::unlock` takes the passphrase or the recovery code |
| `sealed/folder.rs`, `Folder` | Files under a 64-character name, in folders of its first two characters. The place to put another kind of storage behind |
| `sealed/mod.rs`, `SealedStore` | Originals, sidecars, documents, derived files |
| `sealed/journal.rs` | The journal: the newest segment a file of records, the closed ones containers |
| `waiting.rs` | Staged files and uploads, plain or sealed |
| `vectors.rs` | The search tables, plain or sealed (one `Side` for each of a table's two files) |

The index, `db/index.db`, is not a sealed file but an encrypted database under the keyring's database key (`Keys::database_key`, `Stores::database_key`), see [the index](index.md#71-one-database-file).

`Stores::sessions_file` and `Stores::search_folder` give out `db/sessions.json` and `db/models/settings.json`, sealed under the system key when the store is.

## Opening one

`instance.json` says in the clear that the directory is encrypted. `Instance::open` then asks `Env::passphrase`, before it takes the lock, since a person may be slow to type; opens the keyring after it; and passes the one `Keys` to everything that opens files. The viewer and `verify` open their stores with `Stores::beside`, which shares it, so a library made by one is known to the others.

The command line answers `Env::passphrase` from the first line of standard input, for every command. There is no flag, no variable and no file for it: others on the computer can read the first two, and a file would lie beside what it opens. A wrong passphrase, or none, ends the command with exit code 2 before anything is changed, and `serve` before it listens. A command that reads a password too reads the passphrase first (`passphrase::asked`).

`Instance::set_passphrase` holds the lock alone and replaces `keys/keyring` as a whole, so a crash leaves the old one or the new one. Nothing else is written. **An old copy of the keyring still opens with the old passphrase**, and the keys in it have not changed.

A watched folder, an external library and a backup are refused as a request (`Instance::needs_plain`), which a server's writer survives.

## What differs from the plaintext store

- **An original's name comes from its content and from how often it was purged.** The caller passes that number in `NameHint::purged` and to `Stores::find_original`; the index counts it ([index](index.md)). So a photo imported again after a purge has a new name, and a delete carried out late does not reach it.
- **`commit` seals the staged file a second time.** While its bytes arrive their hash is not known, and the key of an original needs its name. The container is written into `.staging/`, flushed, and renamed to its place.
- **A file already at that place is read to its end first.** If it does not open, the new one takes its place: nothing else can have that name, so the old one is a damaged copy. If it opens, it is the same photo.
- **`stat` gives the length of the content** worked out from the file's length, without a key. It says nothing about damage; reading does.
- **Three things are refused** with `StoreError::Unsupported`: external libraries, the document `watch.json` of the watched folders, and the backup, whose cut works on plain files and is not built for this mode.
- **`instance.json` and `config.toml` are plain**, since they are read before there is a passphrase. Any other document at the top of the data directory but `backup.json` is refused, so that a new one cannot be left in the clear by mistake.

## Damage and crashes

| What is found | What the store does |
| --- | --- |
| A damaged original, sidecar or document | An error, never an empty answer. `StoreError::is_damage` tells it from a disk that fails: a document is then `Error::Damaged`, and a sidecar counts as one that does not parse, so `verify` reports it and the index is built from the others (`rebuild::read_sidecar`) |
| A damaged thumbnail or face file | It is removed and counts as absent, so it is made again |
| A search vector or its row that does not open | It is skipped, killed, and made again |
| A damaged `db/sessions.json` or search settings | Read as if there were none |
| The end of the newest segment torn by a crash | `journal_recover` cuts it off, as in plaintext; reading stops before it, and appending is refused until then |
| Damage anywhere else in the journal | An error, and nothing is cut off |
| The newest segment is closed and there is no next one | The machine stopped between the two steps. The next writer makes it |
| An upload whose last record is torn | It goes on from the offset it last told the client, which was flushed. A file that ends in half a record is not taken as whole |

## Tests

`crates/fotela-store/tests/sealed.rs` runs the suites of `conformance.rs` that the plaintext store passes, and the cases above. Two tests look at the disk itself:

- `no_file_and_no_name_on_the_disk_holds_a_word_that_was_stored` writes through every entry point of the store and searches every file and every name for a title, content hashes and a vector. A new way to write a file belongs in it.
- `the_second_implementation_opens_a_whole_data_directory` reads one with the Python script of `fotela-seal`. It needs `FOTELA_PYTHON`, and says NOT TESTED without it.

`crates/fotela-core/tests/encrypted.rs` and `crates/fotela/tests/encrypted.rs` do the same for a whole data directory and for the program. With `FOTELA_TEST_ENCRYPTED=1` the other integration tests make encrypted data directories ([testing](../guides/testing.md)).

## Not built

The decoders' temporary files, which are still plaintext ([heic](heic.md)), the backup, and originals kept in another storage than the local disk.
