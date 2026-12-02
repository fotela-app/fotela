# Proposal

> Changed 2026-12-01: backups exist (change `backup-local-directory`, design 34): `serve` makes one when an administrator asks. Scheduling them, alerts, and the 100 GB drill on a released archive are left for this change.

> Written 2026-11-26 as part of laying the remaining plan out as changes. Gated on 2026-11-30: plan D21 makes the restore drill the second gate for letting anyone else use the instance (survey §6, cause B3), and requires the drill to be run once on the **released archive**, not only in a build directory. Nothing here is approved for implementation: `/team-build export-restore-and-scrub` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

Plan P6 (ongoing): `verify`, `export`, `restore`, a scheduled scrub, upgrade and rollback, and a check that fotela sends nothing home. Criteria: a 100 GB library restores to usable in under 30 minutes from local disk or gigabit LAN; a restore drill for each mode; a week offline with nothing lost. The plan also says: until the restore drill passes, Immich stays the main library.

## What Changes

- `fotela export <dir> --library <slug>`: a plain folder tree anyone can use without fotela (originals by date, plus what a person decided as readable files); from an encrypted instance too. An export can also take one album whole, with what every account contributed to it (plan D23 S3, 2026-12-02): "Save all" and Takeout both drop other people's photos, and saving an album one photo at a time is the second most repeated complaint about iCloud Shared Albums.
- Scheduled scrub: `verify --full` in slices on a timer inside `serve`, with findings kept and shown; missing or changed originals raise an alert (plan risk 17).
- Scheduled backup push and backup verify.
- Upgrade and rollback: what a newer binary may do to a data directory, and that an older binary refuses or still works (sidecars keep unknown keys; the index is rebuilt on `SCHEMA_VERSION` change).
- A zero-telemetry test: the binary run through its commands under a network monitor makes no connection that was not asked for.
- The restore drills, written as a procedure and run.

Out of scope:

- New backup backends.
- Alert delivery beyond a hook (email or webhook).
- High availability.

design.md section 11 (the frozen on-disk format): not touched. The export tree is an output, not fotela's format; say so in its README file.

Needs the user's decision before it is built (standing rules it comes near):

- Where scrub findings are kept (a new durable file or the index only).
- The quarterly drill is a procedure for the user, not code.

## Capabilities

### New Capabilities

- `operations`: keeping a library healthy over years: checking, exporting, upgrading and proving it can be restored.

## Impact

- `fotela-core`: export, scrub scheduling, findings.
- `serve.rs`: timers, a health page.
- CI: the zero-telemetry test where the platform allows.
- A drill procedure in `docs/`.
