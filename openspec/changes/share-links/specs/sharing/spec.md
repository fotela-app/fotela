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

### Requirement: A link never lets anyone add
A link SHALL grant reading only. No request on the share listener SHALL add an asset to an album, change it, or grant anybody access to it, and a link SHALL never place an album in the account of a person who holds no grant (D23 S5; iOS 27 links grant adding by default, and Google Photos' link makes a holder a collaborator when "Collaborate" is on).

#### Scenario: A write attempt through a link
- **WHEN** a holder of a valid link sends the album add, remove or rename, or asks to join the album
- **THEN** the answer is 403 and nothing is written, whatever other links and grants exist

#### Scenario: A forwarded link
- **WHEN** a link is forwarded to a person who has no grant on the library
- **THEN** that person sees the album and does not appear in the library's accounts

### Requirement: What a link serves is the original
The assets a link serves for download SHALL be the originals byte for byte, with no resizing, re-encoding or re-timing, and the link's page SHALL say plainly when a limit applies instead of applying it silently (D23 S2; iCloud reduces everything in a shared album to 2048 pixels on the long edge and video to 15 minutes at 720p, and Google Photos hands back compressed copies, which are the most repeated complaints in both communities).

#### Scenario: The same asset twice
- **WHEN** one asset is downloaded through a link and through the library by an account that may read it
- **THEN** the two files have the same bytes and the same hash

### Requirement: A link's album can be taken whole
A link holder SHALL be able to take the whole album in one action, and what they get SHALL include what every contributor added to it, not only the assets of the account that made the album (D23 S3; with Google Photos, "Save all" and Takeout both drop what other people contributed, and with iCloud an album is saved one photo at a time).

#### Scenario: An album with two contributors
- **WHEN** an album holding assets from two accounts is taken through its link
- **THEN** the count matches the album and no contributor's asset is missing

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
