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

### Requirement: A link can be for one photo, a chosen set or an album
A link SHALL name either an album or a fixed set of one or more assets of one library, so that one photo can be shared without an album being made for it. A link for a set SHALL show exactly the assets chosen when it was made and nothing added later (D23 S5).

#### Scenario: One photo
- **WHEN** a link is made for one asset and opened in a fresh browser
- **THEN** that photo is shown, no album was created in the library, and a request for any other asset answers 404

#### Scenario: A chosen set
- **WHEN** a link is made for a selection of assets from several albums
- **THEN** it shows exactly those assets, and an asset later added to any of those albums is not shown

### Requirement: A link ends by itself unless told not to
A link SHALL be made with an end time 30 days after it is made unless the person making it chooses another; the person SHALL be able to set a different length, or no end, when the link is made; and a link with no end SHALL exist only when that was chosen explicitly (D23 S5).

#### Scenario: A link made without choosing
- **WHEN** a link is made with nothing said about how long it lasts
- **THEN** it ends 30 days after it was made, the page shows that time, and after it every request answers 403

#### Scenario: A length chosen when the link is made
- **WHEN** the person making a link sets it to last 7 days
- **THEN** it ends 7 days after it was made, and the list of links shows that time

#### Scenario: A link made to last
- **WHEN** the person making a link chooses that it never ends
- **THEN** it has no end time and the list of links says so

### Requirement: A live link's end can be changed
An account that may write the library SHALL be able to move a live link's end time later or earlier, or remove it, without the link's address changing. The change SHALL take effect on the next request. A link that was revoked or is past its end SHALL NOT be brought back; a new link is made instead (D23 S5).

#### Scenario: A link made to last longer
- **WHEN** a link ending tomorrow is changed to end in 30 days
- **THEN** the same address still works after tomorrow, and the list of links shows the new end

#### Scenario: A link cut short
- **WHEN** a live link's end is moved to a time already past
- **THEN** its next request answers 403

#### Scenario: An ended link
- **WHEN** a change of end time is sent for a link that is revoked or past its end
- **THEN** the change is refused and the link still answers 403

### Requirement: Every live link is listed
An account that may write the library SHALL be able to see every link that still works, each with what it shows, who made it, when it was made, when it ends and when it was last used, and to revoke any of them from there (D23 S5).

#### Scenario: Three links, one revoked, one ended
- **WHEN** three links were made, one was revoked and one is past its end
- **THEN** the list of live links holds exactly the third, with its last use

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
The assets a link serves for download SHALL be the originals byte for byte, with no resizing, re-encoding or re-timing, and the link's page SHALL say plainly when a limit applies instead of applying it silently. A JPEG copy MAY be offered beside the original; it SHALL be labelled as a copy and SHALL NOT be what the default action saves (D23 S2).

#### Scenario: The same asset twice
- **WHEN** one asset is downloaded through a link and through the library by an account that may read it
- **THEN** the two files have the same bytes and the same hash

#### Scenario: A HEIC original through a link
- **WHEN** a HEIC asset is saved through a link with the default action, and then with the copy
- **THEN** the first file is the HEIC original unchanged, and the second is a JPEG that the page named as a copy before it was saved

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
