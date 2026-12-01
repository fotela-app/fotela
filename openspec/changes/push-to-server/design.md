# Design

## Context

`upload-api` is built (design.md section 30): `POST /api/v1/libraries/{slug}/uploads`, `HEAD`/`PATCH`/`DELETE /api/v1/uploads/{id}` and `POST …/has`, with device tokens from `listen-and-device-tokens`. `import` walks a folder into units of one directory and stem (`collect`, `fotela-core/src/import.rs:162`) and pairs inside a unit what is new to the library (`pair`, `import.rs:653`). The binary has an HTTP server and no HTTP client or TLS.

An upload in staging is `u-<id>.upload` (the bytes) and `u-<id>.json` (`UploadState`: account, name, length, stated and final hash, group, offset). Both are plaintext today. A complete upload is imported from where it lies, without a copy.

## Goals / Non-Goals

**Goals:**

- A home computer feeds an encrypted VPS without plaintext ever resting there.
- `push` adds no second way in: it is one more client of `upload-api`.

**Non-Goals:**

- The upload routes (`upload-api`), the page's upload screen, the phone apps.
- Syncing deletions or edits.
- Server-to-server replication.
- TLS in `serve`.

## Decisions

**1. Ask before sending**: the client hashes locally, asks `has` in lists of at most 1,000, and sends only what is missing, always stating `Fotela-Content-Hash`.

**2. The client runs import's own walk, sniffing and pairing rule**, so that push and import cannot drift apart. It decides after `has`: a half whose partner the library already has is sent unmarked, which is what `import` gives (two assets; `fotela repair --pair-live-photos` joins them).

**3. A group key is never reused by a new upload.** The server pairs any two complete uploads of one account and library with the same key, whatever they contain (`partner`, `fotela-core/src/upload/mod.rs:383`). If a second run sent a held picture again under the same key, picture would pair with picture and the video would wait 24 hours and be imported alone. So a run that does not continue the earlier uploads draws fresh keys; the earlier half is found to be a duplicate when it is swept.

**4. A resumable upload is created so that its address is known before the bytes are sent.** Without a `104` the address arrives only with the final answer, too late for an upload that was cut. An empty `POST` with `Upload-Complete: ?0` and `Upload-Length`, then `PATCH`, gives the address in an ordinary `201` (read from the code, `create_inner` and `receive` in `crates/fotela/src/upload.rs`; no test sends an empty one yet). That header also makes the server send a `104`, which nginx takes for the final answer, so behind nginx only a plain `POST` (not resumable) works.

**5. Credentials go only to the address given**: `https`, or `http` to a loopback address; no redirect to another origin is followed. Plain `http` to any other address is refused, inside a tunnel such as Tailscale too (the user's choice, 2026-11-30).

**6. What the library allows is read from `GET /api/v1/libraries`** (`level`, and `uploads`, which is false for an external library), before anything is hashed. `has` does not say: it answers for an external library too. A library that does not exist and one the account was not granted look the same, as everywhere.

**7. An interrupted push resumes in a later run** (the user's choice, 2026-11-30), so the client keeps on disk, per unfinished upload, its address and enough to tell that the file is still the one it began with (the content hash). What is kept is a hint: when it is missing, the whole file is sent, and the server's hash check stands behind it either way. No route lists an account's unfinished uploads, and none is added.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- Where on disk the client keeps its token and the addresses of unfinished uploads (a per-user folder, files readable only by the owner?), and how the token is set up (a `fotela push login` that takes the password on standard input, or a token in an environment variable).
- Is a push behind nginx worth a plain-`POST` fallback, or is it "use Caddy", as for phones?
- Which HTTP client, which TLS (rustls expected) and whose root certificates: the system's, so that a private authority works, or bundled ones. New licences in `deny.toml` are the user's decision.
- **Encrypted staging.** Continuing an upload may overwrite bytes past the recorded offset, and after a crash the same block positions are written again, possibly with other bytes: a nonce must not be reused under the same key. Fresh keys per continued stretch avoid that but do not give the single container of appendix A.2, which has one salt and one prefix, so the import would have to encrypt again into a final container (bytes written twice). For the cryptographic review that `encrypted-store` needs anyway.

Answered since this was first written:

- Authentication: a device token (`listen-and-device-tokens`).
- The resumable-upload protocol, and a client that does not speak it: `upload-api`.
- Whether a writer learns which hashes a library has: yes, `has` (`upload-api`).
- Apple's `BackgroundUploadURLBase`: the iOS trial of `upload-api`; it does not concern `push`.

## Risks / Trade-offs

- Files are read twice (hash, then send); a file that changes in between is refused by the server's hash check and reported as failed.
- Push and import differ where the interface differs: purged content is not sent, trashed content is not sent and stays in the trash (`import` restores it, change `trash-and-gc`), and only exactly two halves can be marked.
- A push killed between the halves and not run again within 24 hours leaves the picture imported alone; `fotela repair --pair-live-photos` joins the two.
