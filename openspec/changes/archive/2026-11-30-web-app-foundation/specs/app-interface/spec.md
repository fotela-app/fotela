# Spec Delta

## REMOVED Requirements

### Requirement: The unversioned routes keep answering
**Reason**: they were kept for the page that shipped before; the new page uses the version 1 addresses, and nothing else was ever released that used the old ones (the user, 2026-11-30).
**Migration**: `/api/session`, `/api/libraries`, `/api/timeline?library=<slug>`, `/api/libraries/<slug>/ops` and `/api/devices` are under `/api/v1/`, the timeline as `/api/v1/libraries/<slug>/timeline`. Their answers are objects, leave out what is unknown, and a page says `more`.

## ADDED Requirements

### Requirement: What has a version 1 address has no other
A route with a version 1 address SHALL NOT also be answered at an unversioned one. Setting up, accounts, the password, time zones and watched folders have unversioned addresses only and are outside the promise of version 1.

#### Scenario: An old address
- **WHEN** the timeline, the session, the libraries, the devices or the operations are asked for at their old address, with a session, a device token or neither
- **THEN** the answer is 404 and nothing is recorded
