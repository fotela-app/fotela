# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Nothing here is approved for implementation: `/team-build import-immich` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

Plan P1b and D10: the user's main library is Immich until fotela's restore drill passes, so moving out of Immich with albums and people's names intact is the migration that matters. Plan 3.13: go through Immich's API, never its `library/` folder; read only, no sync. Criterion: 20,000 assets from Immich with albums and names kept; importing the same set three times leaves the count unchanged.

## What Changes

- `fotela import-immich --url <base> --library <slug> [--apply]`, with the API key read from an environment variable or a file, never from the command line.
- Enumerates assets by the locked version's API, downloads each original into the normal import pipeline (so naming, dedupe and write order are the existing ones), and records what a person gave in Immich as journal operations with actor `migrate:immich` (design 5.3 and 5.4; the Takeout pass that shipped uses the bare `takeout`): albums and membership, favourites, descriptions, people's names.
- Resumable: an `updatedAt` cursor plus content dedupe; a rerun downloads nothing it already has.
- The one outbound connection fotela ever makes on request: only to the address the user names, only while this command runs.

Out of scope:

- Writing anything to Immich; two-way sync.
- Reading Immich's database or folder.
- Face boxes becoming fotela faces (P4; names are kept as tags on the asset until then, plan 3.13).
- Immich's own ML results, shared links, users.

design.md section 11 (the frozen on-disk format): not touched: only existing operations are used (`album.*`, `favorite.set`, `field.set`, `tag.add`). The journal has no people operation, so names are recorded as tags on the asset until P4 (plan 3.13) and no operation is added; the form of the tag is an open question.

Needs the user's decision before it is built (standing rules it comes near):

- An HTTP client dependency (for example `ureq` with rustls): new crates, and their licences go through `cargo deny`.
- "Zero outbound connections by default" stays true, but this is the first code that can make one: confirm the wording of the promise.
- (Settled by the user on 2026-11-27) Immich v3.0.0 and up: not one locked version but a floor. The command is written and tested against the v3.0.0 OpenAPI, asks the server for its version first and refuses anything older; "the locked version" elsewhere in this change means v3.0.0. The v3.0.0 API has not been checked yet.

## Capabilities

### New Capabilities

- `immich-import`: reading a library out of an Immich server into fotela, once or repeatedly, without changing Immich.

## Impact

- `fotela-core/src/immich/`: API client for one version, planning, applying.
- `crates/fotela/src/main.rs`: the command.
- `Cargo.toml`, maybe `deny.toml`: an HTTP client.
- A test server in `testkit` that speaks the locked API from fixtures.
