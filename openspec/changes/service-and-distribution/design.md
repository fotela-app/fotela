# Design

## Context

`serve` binds loopback only until `accounts-and-auth`; a container or a home server is only useful once it can listen elsewhere. Release archives come from `release-packaging`.

## Goals / Non-Goals

**Goals:**

- Plan P7's ten-minute criterion.

**Non-Goals:**

- A graphical installer.
- Auto-update.
- Running as root or as a system-wide service by default.

## Decisions

**1. User-level services by default**, so no administrator rights are needed and file ownership stays the user's.

**2. Package managers install the same archives**, never build from source on the user's machine.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- When the repository becomes public.
- Is a real Windows machine available for the ten-minute test?
