---
title: The encrypted mode
status: draft
last_reviewed: 2026-12-30
applies_to: [crates/fotela-store/src/sealed/, crates/fotela-store/src/s3/health.rs, crates/fotela-store/src/waiting.rs, crates/fotela-core/src/instance.rs, crates/fotela/src/passphrase.rs, crates/fotela-media/src/scratch.rs]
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
| `sealed/backup.rs` | Where each file lies and how to open a copy of one, for [the backup](backup.md) (`Places`, which `PlainStore` has too) |
| `waiting.rs` | Staged files and uploads, plain or sealed |
| `vectors.rs` | The search tables, plain or sealed (one `Side` for each of a table's two files) |

The index, `db/index.db`, is not a sealed file but an encrypted database under the keyring's database key (`Keys::database_key`, `Stores::database_key`), see [the index](index.md#71-one-database-file).

`Stores::sessions_file`, `Stores::moving_file` and `Stores::search_folder` give out `db/sessions.json`, `db/moving.json` and `db/models/settings.json`, sealed under the system key when the store is. The files of [place names](place-names.md) in `db/places/`, borders and landmarks, stay plain: they are the same for everybody, and what was found for each photo is in the encrypted index. So does a downloaded face model in `db/face-models/` ([faces](faces.md#the-servers-model)).

## Opening one

`instance.json` says in the clear that the directory is encrypted. `Instance::open` then asks `Env::passphrase`, before it takes the lock, since a person may be slow to type; opens the keyring after it; and passes the one `Keys` to everything that opens files. The viewer and `verify` open their stores with `Stores::beside`, which shares it, so a library made by one is known to the others.

The command line answers `Env::passphrase` from the first line of standard input, for every command. There is no flag, no variable and no file for it: others on the computer can read the first two, and a file would lie beside what it opens. A wrong passphrase, or none, ends the command with exit code 2 before anything is changed, and `serve` before it listens. A command that reads a password too reads the passphrase first (`passphrase::asked`).

`Instance::set_passphrase` holds the lock alone and replaces `keys/keyring` as a whole, so a crash leaves the old one or the new one. Nothing else is written. **An old copy of the keyring still opens with the old passphrase**, and the keys in it have not changed. Backups made before hold such copies, and the command says so.

## What differs from the plaintext store

- **An original's name comes from its content and from how often it was purged.** The caller passes that number in `NameHint::purged` and to `Stores::find_original`; the index counts it ([index](index.md)). So a photo imported again after a purge has a new name, and a delete carried out late does not reach it.
- **`commit` seals the staged file a second time.** While its bytes arrive their hash is not known, and the key of an original needs its name. The container is written into `.staging/`, flushed, and renamed to its place.
- **A file already at that place is read to its end first.** If it does not open, the new one takes its place: nothing else can have that name, so the old one is a damaged copy. If it opens, it is the same photo.
- **`stat` gives the length of the content** worked out from the file's length, without a key. It says nothing about damage; reading does.
- **An external library is read as in plaintext** ([external libraries](external-libraries.md)): its originals stay readable in their folder, and everything fotela knows of them is sealed. It has no folder under `originals/`. A sidecar is named by `Scope::external_sidecar_id`, so a file that moved keeps its sidecar. Unlike a plaintext store, an error about one of its files does not name the file (`Stores::told`), since most errors end in the log. The report of a scan does, and is on the page only.
- **A watched folder works as in plaintext** ([watched folders](watched-folders.md)). `watch.json` is sealed, and what was seen in a folder is in the index. The files in the folder itself are readable until they are removed from it.
- **`instance.json` and `config.toml` are plain**, since they are read before there is a passphrase. Any other document at the top of the data directory but `backup.json`, `watch.json` and `watch.json.restored` is refused, so that a new one cannot be left in the clear by mistake.

## Originals in a storage

`SealedStore::with_storage` gives the store an S3-compatible storage (`crates/fotela-store/src/s3/`, [the client](storage.md#45-the-client-for-s3-compatible-storage)) for its originals. **Nobody can use it yet**: `[originals]` is refused (see below). Everything else, sidecars and journal included, stays in the data directory, and so do the files of external libraries.

- **An original is written to the data directory first, always.** `Stores::move_original` sends the sealed file as it lies there, and removes it here once the storage has it. When the answer is lost, or something has the name already, the file there is opened at its head and its end before the one here goes. Another file under that name is not replaced (`Moved::Differs`).
- **Whoever reads looks in the folder first and in the storage second** (`sealed/originals.rs`), so a move changes no locator, no sidecar and no row. In the storage an original is `<folder>/<library id>/<first two characters>/<name>`.
- **A `RemoteFile` reads like a file on a disk.** Opening one takes two requests, one for a small file. Reading on needs no further request; a jump of more than 1 MiB does. A connection that breaks is made anew once.
- **The writer thread never asks the storage**, because everybody's changes go through it and a storage may take a minute not to answer. `s3::forbid_on_this_thread` makes a request there fail, and panic in a debug build. What it has to know it gets from `Stores::known`: an original in the storage is taken to be right unless a read or a look found it missing or damaged since the start (`Known::Lost`).
- **Deleting leaves a note**, an empty file with the original's name in `originals/<library id>/.leaving/`. The original is gone for everybody from then on. `Stores::let_go` deletes it in the storage and then removes the note, so that a crash or a storage that is away only delays it. `BlobStore::restore`, which putting back from a backup uses ([backup §34.8](backup.md)), leaves the same note before it puts the good copy in the folder, and the damaged one is deleted before the good one is sent. A note that comes while the original is being sent wins (`Moved::Overtaken`). Only the mover calls `move_original` and `let_go`, one after the other. The note's removal is flushed before anything is sent: a note that came back after a power cut would delete the original that was put back.
- **What asks for many originals does so beside the writer.** `verify` compares lengths with one listing, asks again for a file the listing lacks (some storages list late), and warns `storage-unreachable` where it could not look. A watched folder with the delete switch keeps a file until its original was read back from the storage (`watch/remove.rs`, `NotReadBack`); while the storage is silent the file stays, and the status says why.
- **The mover** (`fotela-core/src/mover.rs`) is a thread of `serve`. It carries out the notes, then sends what waits, 64 at a time, the oldest first and those that failed last. It keeps no list: what lies in the folder is what has to go. It sends only what a row of the index names, because the upload sweep has yet to deal with any other. Sending and deleting pause apart from each other: briefly after a failure, and from the third in a row for a minute, doubling up to an hour (`originals_pause_ms`). `serve` does not wait for it when it stops.
- **A file in the storage that is not the original** (cut short, or its ends do not open) gives way once the copy here was read whole and has the right content: a note is left, and the original is sent anew. This counts as a failure, so a storage that damages every file is not asked without a pause. Damage in the middle of a file is not seen here.
- **An original is sent at once, and the one here goes later** (`Storage::sent`, `drop_sent`): once its thumbnails, faces and vectors are made (`Viewer::is_used_up`, with what is in use from `crates/fotela/src/wanted.rs`), after 24 hours at most, or when more than half of the limit is taken. Where no photo worker makes the thumbnails, the mover has them made then, so that a photo nobody has looked at yet is not fetched back for one. What was sent is only remembered: after a restart the mover asks the storage for a file that is older than the start before it sends it.
- **A backup copies these originals into the backup folder itself**, and restic is not given them. A restore puts them on the disk or into a storage ([backup §34.8](backup.md)).
- **A storage that is away is no fault of a photo.** An original that has to come from it is answered with 503, never 404; faces, search and photo workers leave the photo for later instead of passing it over, also when it broke off half-way, which a decoder cannot tell (`Stores::failed_reads`). While the storage keeps readers waiting, one at a time tries it and the others are told so at once (`Storage::may_be_asked`), because each holds a decoder or a connection. A thumbnail that was made is given without waiting for either.
- **Another face or search model has to look at every photo again**, so every original is fetched. `fetch_bytes`, in the answers about the library's faces and the search models, says about how much that is, and the page says it before the change.
- **What waits is limited** (`Storage::promise`): 10 GB, or a fifth of the room that would be free with nothing waiting where that is less, or `waiting_gb`. Room is promised before a file is received and given back once it waits, so that files that come together are counted together. While nothing waits any file is let in. What is put back from a backup lets everything else go first ([backup §34.8](backup.md)). Above the limit an upload is answered 503 with `Retry-After` and without `Fotela-Outcome`, a watched folder keeps its files and says why, and moving in from another service waits (a command, which has no mover beside it, ends). `fotela import` has no limit.
- **What waits is counted when somebody asks**, on Administration › System and in the [operator's `state`](operator-channel.md): the mover may stand in one long video for an hour. An original that has waited for more than an hour asks for attention, as does [a storage in trouble](#when-the-storage-does-not-work).
- **Only one data directory deletes in a folder of the storage** (`sealed/owner.rs`): a copy of a data directory would otherwise empty the original's trash there. The folder has records `<folder>/owner/1`, `owner/2` and so on, each made only where none is, and the newest names the owner by a random word that lies in `.fotela-lock/originals_owner` and in no backup. A folder without a record becomes the first server's. The mover asks before each round of deleting, once a minute during a long one, and about once a minute between the batches that it sends; `serve` does not start while the folder is another's, and ends when it is taken over, as after a lost lease. While the storage cannot say whose it is, `serve` runs and nothing is deleted, and nothing is sent either where that was never known. `fotela originals take-over` writes the next record, and so does a restore into the storage, before it sends anything. A data directory that was copied whole, with `.fotela-lock/`, has the word too: both are the owner then, so only one of them may go on. A server that was just replaced may still finish the deletes it had begun, of photos its own trash held for 30 days.
- **`instance.json` says `originals_elsewhere`** from the first time the directory is opened for writing with `[originals]`, before anything is moved. Without the table such a directory does not open, as every photo would look lost. A restore to the disk sets the table aside and takes the mark away; a restore into a storage writes the table and the mark. A directory without the mark that has photos already, in a library of fotela's own, does not open with the table either (`has_photos`): its photos would move without anybody having been asked. To move them, back the directory up and restore that backup into it ([backup §34.8](backup.md)).
- **`[originals]` in `config.toml`** (`endpoint`, `region`, `bucket`, `folder`, `key_file`, `waiting_gb`) is read when the store is opened. `key_file` is an absolute path, or exactly `originals-key`: the document of that name in the data directory, sealed under the system key, where a copy made from the page keeps the key that was typed ([backup §34.8](backup.md)). It is in no backup. Setting one up is in [the guide](../guides/originals-in-a-storage.md). With `FOTELA_DEBUG_ORIGINALS=at_once`, for tests, each original is moved before the call that wrote it returns, without the mover. The tests run that way with `FOTELA_TEST_ORIGINALS=1` (`--profile stored`), which runs the backup's tests too.
- **`StoreError::Unreachable` is neither missing nor damaged.** It is a refusal (`Error::is_refusal`): it does not stop the writer, and nothing may conclude from it that an original is gone.

### When the storage does not work

`fotela_store::s3::Health` remembers what became of every request, reads, stores and deletes apart, because a key may be allowed one and not another. The mover turns that into one `Trouble` with a fixed word for programs and a sentence for people.

| Word | When | What it says |
| --- | --- | --- |
| `no_answer` | no connection, no answer, or a 5xx, 408 or 429 | it does not answer |
| `key` | 401 or 403 | it refuses the key |
| `no_bucket` | `NoSuchBucket` | the bucket is not there |
| `full` | 507, or a code that names a quota | it is full |
| `clock` | `RequestTimeTooSkewed` | the time of this computer is wrong |
| `strange` | any other refusal, or an answer that is not S3's | the address or the region may be wrong |
| `takes_nothing` | three originals in a row were not stored and it did not say why | it answers and stores nothing |
| `deletes_nothing` | three deletes in a row failed | the key may lack the right to |
| `owner_unknown` | whose the folder is was asked three times in a row, and the storage answers other things | nothing is deleted there until it says |
| `not_read` | originals could not be read here three times in a row | look at the disk of this server |
| `often` | five troubles in a quarter of an hour, and one for ten requests or more | it fails often |
| `ended` | the mover's thread has ended | start the server again |

- **Away means that nothing can be read**: three reads in a row failed. It ends with the first that is answered. A storage that only stores or deletes nothing is not away, and photos open.
- **It is noticed before anybody wants a photo.** When nothing was read for a minute the mover asks for one byte of a file that is not there (`Client::greet`), and again every two seconds while it is not sure. That is one small request a minute from a server with nothing to do. After an outage what waits is sent at once and not at the end of its pause.

Where it is said:

| To | How |
| --- | --- |
| Everybody who is logged in | `storage_away` in `GET /api/v1/session`: a line under the top bar, that videos and full-size photos cannot be opened or downloaded for now. An administrator gets a link to Administration › System with it |
| Whoever opens a video | that it cannot be fetched now, with a button to try again, and not that the browser cannot play it. `/o/` answers 503 with the code `storage_away` |
| Whoever uploads on the page | why it waits, at the code `storage_behind` |
| An administrator | Administration › System: what is wrong, since when and what to check; the Overview names it, and there is a mark at System and at Administration in the sidebars |
| Whoever runs the server | `fotela operator state`; and the log, once when it begins and once when it is over, with the storage's own words |

A download that has begun can only break off: its status was sent before.

## What must not leave the process

| What | How it is kept in |
| --- | --- |
| The photo or video a decoder is given, and what it makes of it | The HEIC and video decoders read a file. For an original of an external library that is the file itself, since it is readable where it lies: ffmpeg gets the opened file as its standard input, the HEIC decoder a symbolic link (`BlobRead::plain_file`, `Stores::readable_at`, `fotela_media::InPlace`). Of any other video only [the parts the picture needs](video.md) are written, or nothing where ffmpeg can read it from its start; a HEIC photo is written whole. That happens on Linux in a folder in memory: `/dev/shm`, or `FOTELA_MEMORY_DIR`. `Instance::open` looks at what kind of file system that is and refuses to open on anything but `tmpfs` or `ramfs`. `fotela_media::decode_in` sets it once for the process. DNG photos, faces and search go through pipes and write nothing |
| The same on macOS | Not kept in. The file is in the temporary folder, on the disk, for as long as the decoder runs, and `serve` says so at each start. macOS is for trying the mode out |
| The log | A line names a library by its id (`Instance::log_name`, `App::log_name`) and holds no account name, file name or search. An error can name a file inside the data directory, whose name is sealed, and with it the folder the directory was put in, which whoever started fotela chose. The reason why moving in failed is on the page only, since it names files of the export. So is what went wrong with a backup, a scan, a new library or a change of the watched folders, which can name a folder (`BackupDesk::log`, `App::log`) |
| A core dump | Turned off before the passphrase is read (`passphrase::keep_memory_private`). On Linux other programs of the same user cannot read the process's memory either |
| Swap | Not kept in. `serve` warns at each start when Linux has swap that is not compressed memory. It cannot tell encrypted swap from plain, so it warns about both |

A file too large for the folder in memory gets no thumbnail: the page shows a placeholder, and nothing is recorded, so it gets one once there is room. **A new place that writes a photo to a file has to take its folder from `scratch`**, and a new line of the log has to go through `log_name`.

The lines a command prints on a terminal still name files and libraries. They are for the person who typed the passphrase.

## Damage and crashes

| What is found | What the store does |
| --- | --- |
| A damaged original, sidecar or document | An error, never an empty answer. `StoreError::is_damage` tells it from a disk that fails: a document is then `Error::Damaged`, and a sidecar counts as one that does not parse, so `verify` reports it and the index is built from the others (`rebuild::read_sidecar`) |
| A damaged thumbnail or face file | It is removed and counts as absent, so it is made again |
| A search vector or its row that does not open | It is skipped, killed, and made again |
| A damaged `db/sessions.json`, `db/moving.json` or search settings | Read as if there were none |
| The end of the newest segment torn by a crash | `journal_recover` cuts it off, as in plaintext; reading stops before it, and appending is refused until then |
| Damage anywhere else in the journal | An error, and nothing is cut off |
| A damaged copy of an original in a backup folder | `backup verify --full` puts it aside, and the next backup copies the original anew |
| A backup killed while it copies originals | No backup was made. The next one uses the copies; the folder is free again after ten minutes |
| A restore killed before `instance.json` | No data directory: restore again ([backup §34.8](backup.md)) |
| A restore killed after `instance.json` | A whole data directory without an index, which the next start builds |
| The newest segment is closed and there is no next one | The machine stopped between the two steps. The next writer makes it |
| An upload whose last record is torn | It goes on from the offset it last told the client, which was flushed. A file that ends in half a record is not taken as whole |

## Tests

`crates/fotela-store/tests/sealed.rs` runs the suites of `conformance.rs` that the plaintext store passes, and the cases above. Two tests look at the disk itself:

- `no_file_and_no_name_on_the_disk_holds_a_word_that_was_stored` writes through every entry point of the store and searches every file and every name for a title, content hashes and a vector. A new way to write a file belongs in it.
- `the_second_implementation_opens_a_whole_data_directory` reads one with the Python script of `fotela-seal`. It needs `FOTELA_PYTHON`, and says NOT TESTED without it.

`crates/fotela-core/tests/encrypted.rs` and `crates/fotela/tests/encrypted.rs` do the same for a whole data directory and for the program. `crates/fotela-core/tests/encrypted_backup.rs` brings everything out of a backup with restic alone and searches it for the words, the library's name, the passphrase and the marks of a JPEG. With `FOTELA_TEST_ENCRYPTED=1` the other integration tests make encrypted data directories ([testing](../guides/testing.md)).

Backing up and restoring originals in a storage, with a pretend one (`s3::pretend`) and restic, is tested in `crates/fotela-core/tests/stored_backup.rs` and `restore_to_storage.rs` (not on Windows) and in `crates/fotela/tests/backup_storage.rs` and `backup_storage_killed.rs`; the last kills the real program at the steps of a backup and a restore.

`the_log_names_no_library_file_person_or_search` uses a server whose libraries, files, tag, album, accounts, watched folders and external library all hold one word. Of the watched folders one is gone and the other has a file that cannot be read; the external library has one too, and then loses its folder. The test then damages every original and every file of `meta/` under it, asks for a photo, an album, a verify and a new account, and searches all it printed; the same on a plaintext directory must find the word. It does not cover the lines about faces, search and photo workers, which were only read. On Linux, `a_video_is_decoded_in_a_folder_that_is_kept_in_memory` puts a stand-in in place of the video decoder that writes down where it was sent, and `a_server_that_holds_the_keys_leaves_its_memory_to_nobody` asks the kernel about core dumps. HEIC and DNG are covered by the drill only.

A drill by hand on 2026-12-25, in a Linux container with the real HEIC, video and DNG decoders and a data directory on a disk image of its own:

- Every file any of the processes opened for writing was traced. Outside the data directory they were in `/dev/shm`, or `/dev/null`.
- The image, searched as raw bytes, held neither the word that was in every name, nor the passphrase, nor the recovery code. The same search found the word once a plain file was copied there.
- A copy of the data directory passed `verify --full` elsewhere with the passphrase, and again after `passphrase reset --recovery-code`.

A second drill the same day, with Debian's decoders, added a watched folder with the delete switch, an external library with a photo, a HEIC and a video, and a backup with a password in a folder outside the image:

- The image held none of the word, the passphrase, the recovery code and the backup's password. The log did not hold the word, and the external folder was as before.
- What restic gave out held the word only in the files of the external library. Its tags did not.
- The backup was restored with the passphrase of its day and passed `verify --full`, and it was restored with the recovery code. The passphrase set after the backup was refused, and nothing was made.

## Not built

- Turning a storage on from the page: it is a table in `config.toml` ([the guide](../guides/originals-in-a-storage.md), which also says what was tried with a real storage and what was not). Only a restore can write that table.
