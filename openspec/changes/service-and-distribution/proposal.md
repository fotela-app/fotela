# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Nothing here is approved for implementation: `/team-build service-and-distribution` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

Plan P7's criterion: on a clean macOS, Ubuntu and Windows machine, from download to `fotela service start` in ten minutes. Plan 3.10: `fotela service install` writes a launchd plist, a systemd unit or a Windows service; packages come with a Homebrew formula, a Scoop manifest and a Docker image for Linux.

## What Changes

- `fotela service install|uninstall|start|stop|status`, running `serve` for a data directory as the current user (launchd agent, systemd user unit, Windows service).
- A Homebrew formula and a Scoop manifest that install the release archives (bundled decoders included).
- A Docker image (Linux) with the data directory as a volume, documented for Unraid.
- A quick-start that is timed on three clean machines.

Out of scope:

- A graphical installer.
- Auto-update.
- Running as root or as a system-wide service by default.

design.md section 11 (the frozen on-disk format): not touched.

Needs the user's decision before it is built (standing rules it comes near):

- `windows-service` and any other new dependency.
- Publishing: a Homebrew tap, a Scoop bucket and a container registry are public places; the repository is private today and D7 says open source. When does it open?

## Capabilities

### New Capabilities

- `service`: running fotela in the background from boot, installed in minutes.

## Impact

- `crates/fotela/src/service/` per platform.
- Formula, manifest, `Dockerfile`.
- README quick-start.
