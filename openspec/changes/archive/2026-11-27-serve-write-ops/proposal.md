# Proposal

> Drafted 2026-11-26 with the rest of the plan; revised the same day after the premise was checked against the code and the user settled the open questions (design.md, "Settled with the user").

## Why

`fotela serve` is read-only: it holds the shared lock, opens the index read-only, and every writing command exits with "in use" while it runs. Everything a person decides (tags, albums, favourites, field edits, trash) already has a journal operation and `Instance::submit`, but only `fotela debug op` reaches them. HANDOFF names the first thing waiting on this: choosing a time zone in the page for assets tagged `time zone unknown` (design 20.6). P2's organising, P1's accounts and trash, and the watch folder all need a `serve` that can write the journal.

## What Changes

- `serve` opens the data directory as the writer (`Instance::open`: exclusive lock, recovery on start) instead of through `Viewer::open`. One writer thread owns the `Instance`; read requests use a read-only index connection of their own (design 2.2; the index is already in WAL mode).
- Grouped submission in `fotela-core`: several operations are validated in order, each seeing the ones before it, appended to the journal with one flush and applied in one index transaction. `Instance::submit` becomes a group of one, so there is one submission path, not two.
- No timer: the writer thread flushes the first operation at once and puts whatever queued up during that flush into the next one. (Design 6.5 said "within 5 ms"; that wording is replaced.)
- A write route on the same loopback listener: `POST /api/libraries/<slug>/ops` takes one journal operation with a client-chosen `op_id` (a ULID) and answers with the record's `seq` once the record is flushed. It accepts every existing operation except `asset.purge`. The actor is `web`.
- Cross-site protection on every request that is not GET or HEAD: `Origin` must be the server's own, a custom header must be present, the body must be JSON; the `Host` check stays.
- The server stops itself when the journal or the index fails after an operation was accepted, so that the next start runs recovery, instead of carrying on in a state recovery has not seen.
- First use in the page: a time-zone picker. It lists the months that have assets tagged `time zone unknown`, takes an IANA zone and a range of dates, shows the count a dry run gives and applies it, through its own route that runs the code of `fotela time-zone` (actor `time-zone`). That code moves to grouped submission: today it flushes twice per asset.
- The rule "`serve` stays read-only" is replaced by "`serve` writes the journal only through `Instance::submit` and its grouped form, and thumbnails under `derived/`" in CLAUDE.md, HANDOFF, design 16 and `openspec/config.yaml`.
- While `serve` runs, every other command that opens the data directory, now including `verify` and `status`, exits with "in use"; the message says a running `fotela serve` holds the directory for as long as it runs.

Out of scope:

- Accounts, and listening anywhere but loopback (`accounts-and-auth`).
- Upload and import through HTTP.
- Multi-select, album pages, and any control in the page that posts to the generic route (`web-organise`). In this change the generic route is exercised by tests against the real binary; its first caller in the page comes with `web-organise`.
- Choosing a zone for a selection of assets (there is no selection yet; `web-organise`).
- `asset.purge` over HTTP, and the collector (`trash-and-gc`).
- Handing a command-line writer's work to the running server.
- New journal operations.

design.md section 11 (the frozen on-disk format): not touched. Only existing operations are recorded, as the records `Instance::submit` writes today; grouping changes how many records one flush carries, never their bytes.

Standing rules this comes near, and how they were settled (user, 2026-11-26):

- `serve` stops being read-only: approved; the rule is replaced as above.
- `verify` and `status` are refused while `serve` runs: accepted. The scheduled scrub of `export-restore-and-scrub` gives checking back.
- `asset.purge` is refused by the route.

## Capabilities

### New Capabilities

- `write-api`: how a running server records what a person decides, as journal operations.

### Modified Capabilities

- `time-zone`: a zone can be chosen in the page.

## Impact

- `crates/fotela-core`: `ops.rs` (grouped submission), a new `writer.rs` (the writer thread), `view.rs` (a viewer beside a writer), `time_zone.rs` (grouped, months, zone names), `instance.rs` (the "in use" wording), `failpoint.rs`.
- `crates/fotela/src/serve.rs`, `main.rs`, `web/`: the write routes, the guard, the zone picker.
- Tests: `fotela-core/tests/equivalence.rs` gains groups; `crates/fotela/tests/serve.rs` has two tests whose meaning flips (serving no longer keeps the index untouched, and a missing index is rebuilt at start instead of refused); `crash.rs` gains cases around the grouped flush; new tests for the routes.
- CLAUDE.md, HANDOFF, design 2.2, 6.5, 16 and a new section; `openspec/config.yaml`.
