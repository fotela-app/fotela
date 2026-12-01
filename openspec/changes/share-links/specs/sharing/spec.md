# Spec Delta

## Purpose

Letting someone without an account see an album through a link that can be limited and taken back.

## ADDED Requirements

### Requirement: A link shows its album to anyone who has it
A valid link SHALL show the album's assets, thumbnails and nothing else of the library, without a session.

#### Scenario: A browser that never logged in
- **WHEN** the link is opened in a fresh browser
- **THEN** the album is shown

#### Scenario: An asset outside the album
- **WHEN** the share port is asked for an asset not in the album
- **THEN** the answer is 404

### Requirement: A revoked or expired link shows nothing
After revocation or expiry every request with the link SHALL be answered 403, including for thumbnails already seen.

#### Scenario: Revoked while open
- **WHEN** a link is revoked while its page is open and the page reloads a thumbnail
- **THEN** the answer is 403

### Requirement: A password-protected link asks first
A link with a password SHALL show nothing before the password is given, and wrong attempts SHALL be rate limited.

#### Scenario: No password
- **WHEN** the link is opened without the password
- **THEN** only the password form is shown

### Requirement: The share port exposes nothing else
No management, timeline, write or login route SHALL be reachable on the share listener.

#### Scenario: Probing the share port
- **WHEN** every management route is requested on the share port
- **THEN** all are 404

### Requirement: Views are on record
Each view through a link SHALL be recorded with the link, the time and the remote address.

#### Scenario: Who saw it
- **WHEN** an album is viewed twice through a link
- **THEN** the audit lists two views with their times

### Requirement: The token is not stored
The data directory SHALL hold only a hash of each link's token.

#### Scenario: Searching the disk
- **WHEN** a link is created and the data directory searched for its token
- **THEN** it is not found
