# Design

## Context

Checked against the code on 2026-11-26:

- `Viewer::open` (`fotela-core/src/view.rs`) takes the shared lock through `Instance::open_read_only`, keeps one read-only index connection behind a mutex, and refuses to open when the index is behind. `Instance::open` takes the exclusive lock and recovers (which can rebuild the index and finish an interrupted purge by deleting files).
- `Instance::submit(slug, op, op_id, actor)` (`ops.rs`): looks the `op_id` up in the index, validates against the index, appends one record with one flush, deletes files for a purge, applies the record in a transaction, seals the segment when it is full. `op_id` must be a ULID. Idempotency keys are kept for the last `Tuning::op_window` records (100,000).
- `MetaStore::journal_append` already takes a slice of records and flushes once. After a failed append the store forgets its cached tail; the torn tail is truncated only by `Instance::recover`.
- `Instance` holds a `RefCell` and one index connection: it can move to a thread but cannot be shared between threads.
- The index is opened in WAL mode, so a read-only connection reads while another writes and sees each commit.
- `Op::parse` returns `Ok(None)` for an unknown operation name and a format error for a bad shape; `serve.rs` maps only `Error::Rejected` to 400.
- `time_zone::run` takes a zone and an optional range of dates, never a list of assets, and submits two records per asset, each with its own flush.
- No requirement in the main specs says `serve` is read-only; `originals` says serving an original writes nothing, which stays true.

## Goals / Non-Goals

**Goals:**

- A running server is the single writer, and live index == rebuilt index keeps holding (the `equivalence` test).
- Every crash point around a grouped flush is self-healing or reported by `verify`.
- One submission path: the command line and the server go through the same code.

**Non-Goals:**

- Accounts, and listening anywhere but loopback (`accounts-and-auth`).
- Upload and import through HTTP.
- Multi-select, album pages, any control posting to the generic route (`web-organise`).
- `asset.purge` over HTTP; the collector (`trash-and-gc`).
- New journal operations.

## Settled with the user (2026-11-26)

- `serve` may write the journal; the read-only rule is replaced.
- `verify` and `status` are refused while `serve` runs, with a message that names `serve`.
- The write route refuses `asset.purge`.
- Grouping has no timer.
- (Defaults stated to the user, not objected to) The zone picker is in this change, by range of dates only. The generic route's actor is `web`; the picker's records carry `time-zone` like the command line's.

## Decisions

**1. The server is the writer.** `serve` opens with `Instance::open`. Rejected: keeping the shared lock and taking the exclusive one per write (other readers would block it, and recovery could never run). Consequences: start-up may take as long as a rebuild and prints what recovery did; a second `serve`, and `verify` and `status`, are refused. The "in use" message gains one clause, the same for every holder since the lock does not say who holds it: "a running `fotela serve` holds it for as long as it runs". (Writing the holder into the lock file was rejected: on Windows a locked file cannot be read by the process that was refused.)

**2. Grouped submission is the one path** (`Instance::submit_group`, `ops.rs`; leader's work). For one library and a list of (operation, optional `op_id`, actor):

1. Open one index transaction.
2. For each item in order: reject an `op_id` that is not a ULID; an `op_id` already in the index or earlier in this group is a duplicate and gets the earlier `seq`; validate against the transaction's state, so an item sees the items before it; fill in a purge's content hashes; give it the next `seq` and apply its record with `fotela_index::apply_record`. A rejected item has written nothing and takes no `seq`.
3. Append all accepted records with one `journal_append`. If that fails, roll the transaction back and return the error.
4. Delete the files of purged assets (as today, after the append).
5. Prune idempotency keys, commit, seal the segment if it is full.

A group that would overfill the journal's current segment is recorded in parts, one transaction and one append per segment it spans, so segments end where one-by-one submission would end them.

`Instance::submit` calls this with one item. A crash before step 3 leaves nothing; a crash between 3 and 5 leaves records the next start replays (`applied_seq` is behind), exactly the case `op.appended` tests today. Applying inside the transaction before the append is safe because nothing is visible to readers, or durable, until the commit, which comes after the append. Rejected: validating every item against the committed index only (an `album.add` after its `album.create` in the same group would be refused, and the same `op_id` twice would be recorded twice).

**3. One writer thread** (`fotela-core/src/writer.rs`). It owns the `Instance`. A request sends (library, operation, `op_id`, actor) over a channel and waits. The thread takes one request, then everything else already queued (up to 1,024), calls `submit_group` once per library, and answers each request with its own result. No waiting for more: the grouping comes from requests arriving while a flush is in progress. The thread also runs a closure given `&Instance` (used by the zone route), in order with the rest.

**4. Fail-stop.** If `submit_group` returns anything but a rejection of one item (the journal could not be written, the index could not commit, the journal moved underneath), the writer answers the waiting requests with an error, refuses everything after, and `serve` exits with status 1 after printing the error. The next start recovers. Rejected: carrying on, since the in-memory journal position and the index may then disagree with the disk, which only `recover` reconciles.

**5. A viewer beside the writer.** `Viewer::beside(&Instance)` opens its own store handle and read-only index connection and takes no lock (the process holds the exclusive one). `Viewer::open` stays as it is for callers that are not the writer; its tests keep their meaning.

**6. The routes.**

- `POST /api/libraries/<slug>/ops`, body `{"op_id": "<ULID>", "op": "<name>", "args": {...}}`, answer `{"seq": n, "op_id": "...", "duplicate": false}`. 400 for a body that is not that shape, an unknown operation name, `asset.purge`, a missing or malformed `op_id`, an unknown library, and anything `validate_op` rejects; nothing is recorded.
- `GET /api/time-zones`: the zone names of the database compiled into fotela.
- `GET /api/libraries/<slug>/time-zone`: the months (by UTC date, as `--from`/`--to` compare) that have flagged assets, with counts.
- `POST /api/libraries/<slug>/time-zone`, body `{"zone", "from", "to", "apply"}`: runs `time_zone::run` on the writer thread and answers with its report. `apply` false is the dry run the page shows first.
- A layer in front of every request that is not GET or HEAD: 403 unless `Origin` is `http://127.0.0.1:<port>` or `http://localhost:<port>` and `X-Fotela-Request: 1` is present; 415 unless `Content-Type` is `application/json`.

**7. `time_zone::run` submits in groups** of up to 500 records, so a month of thousands of assets is a handful of flushes; the records, their order and the report are what they are today.

**8. The page.** A "Time zones" tab that is shown only when the library has flagged assets: months with counts, a zone field fed from `/api/time-zones`, from and to dates filled in from the chosen month, "Preview" (the dry-run count) and "Apply". Still three static files, no inline script or style; the CSP is unchanged (`connect-src 'self'` already covers the posts).

## Risks / Trade-offs

- Grouping must not become a second ingest path: there is one function, `submit` is its one-item case, and `equivalence` gains random groups.
- Idempotency is bounded by `op_window`: a retry later than 100,000 records after the original is recorded again. The spec says so.
- `serve` now deletes files at start when it finishes an interrupted purge, as every writer does.
- A zone run holds the writer thread for its whole length; other writes wait behind it.
- The generic route has no caller in the page yet (out of scope above); it is covered by tests against the real binary.
- The route trusts whoever passes the origin, header and `Host` checks on the loopback interface. That is the same trust the read routes have today, extended to writing everything except purge.
