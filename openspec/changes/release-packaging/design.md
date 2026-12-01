# Design

## Context

The two bundle scripts build from source into `target/release/fotela-heif/` and `fotela-video/` and end with a dependency check. `fotela-raw` is built by `cargo build` beside `fotela`. CI has no HEIC or video decoder, so those tests prove nothing there today.

## Goals / Non-Goals

**Goals:**

- Plan P7's first half: a download that works.
- CI finally exercises HEIC and video on every platform, through the packages.

**Non-Goals:**

- Service installers, Homebrew, Scoop, Docker (`service-and-distribution`).
- Auto-update.
- The encrypted-mode feature's packaging (decided in `encrypted-instance`).

## Decisions

**1. Build on the target, never cross-compile** (plan 3.10).

**2. The package is the unit of test**: decoder tests run against the unpacked archive.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- Windows toolchain for libheif and ffmpeg.
- Minimum glibc for Linux packages; a musl build?
- Version numbering and what a release is (tags, changelog).

## Risks / Trade-offs

- Risk 4: HEIC on Windows may take half the phase. Start with a spike on Windows before committing to the rest.
