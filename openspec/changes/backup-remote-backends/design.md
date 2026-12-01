# Design

## Context

After `backup-local-directory` there is a manifest, incremental push, verify, prune and restore over a small backend trait. After `encrypted-store` there is the container and key derivation.

## Goals / Non-Goals

**Goals:**

- P6's remote criteria, including one real drill with the passphrase stored apart.
- No backend-specific logic above the trait.

**Non-Goals:**

- Scheduling (`export-restore-and-scrub`).
- Versioned snapshots or point-in-time restore.
- Cloud provider SDKs beyond what S3-compatible needs.

## Decisions

**1. Encrypt on push, name by keyed hash** (plan 3.14).

**2. rsync-over-ssh by running the system's `ssh`**, or a library: decided in phase 2 against "users install nothing".

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- Does "users install nothing" allow depending on the system's `ssh`/`rsync` for that backend?
- Main backend, bucket provider, and prices (plan marks them to be re-checked).
