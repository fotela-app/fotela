# Spec Delta

## Purpose

Reading an album back, changing it, and who may do so when a library has several people writing it — the household half of deal breaker B1 (plan D21, D22).

## ADDED Requirements

### Requirement: An album can be read back
The server SHALL return the albums of a library, each with its name, its cover asset and its asset count, and one album's assets in pages. (Built by `web-organise`, 2026-12-02: `GET /api/v1/libraries/{slug}/albums` and `GET …/assets?album=<id>`, ordered dated first by wall-clock capture time, then undated; this change keeps the requirement for the household cases below and checks the premise again at its phase 2.)

#### Scenario: An album made through the journal
- **WHEN** an album was created and assets were added to it through the existing operations
- **THEN** it appears in the list with the right count, and its timeline shows exactly those assets

#### Scenario: An empty album
- **WHEN** an album has no assets
- **THEN** it is listed with a count of zero and no cover, and asking for its timeline answers an empty page, not 404

#### Scenario: A cover that is no longer in the album
- **WHEN** the cover asset is removed from the album
- **THEN** the list shows the album with no cover until a new one is set, and the request succeeds

### Requirement: An album belongs to its library, not to the account that made it
Every account that may write a library SHALL be able to read and change every album in that library, whichever account created it, and the journal SHALL record which account sent each change.

#### Scenario: Two writers, one album
- **WHEN** one account creates an album and adds assets, and another account that may write the library renames it
- **THEN** both accounts see the renamed album, and the journal shows the second account as the author of the rename

#### Scenario: A reader account
- **WHEN** an account that may only read the library sends an album change
- **THEN** the answer is 403 and nothing is written

#### Scenario: An album of an ungranted library
- **WHEN** an account asks for an album of a library it has no grant on
- **THEN** the answer is 404, the same as an album that does not exist

### Requirement: A library can have more than one writer
A library SHALL accept any number of accounts holding the write level, and an account that may write SHALL be able to delete an asset uploaded by another account, with the change going to the shared trash and the journal naming the account that did it.

#### Scenario: Deleting someone else's upload
- **WHEN** an account trashes an asset that another account uploaded to the same library
- **THEN** the asset leaves the timeline for both, `verify` still passes, and the journal says who trashed it

#### Scenario: Undoing someone else's trash
- **WHEN** an asset another account trashed is restored
- **THEN** it comes back for every account that can see the library

#### Scenario: The owner
- **WHEN** the owner removes the write grant from an account
- **THEN** that account can no longer change the library or its albums, and its next read of them answers 404 for the library

### Requirement: Access is a level per person, not a switch per album
Every account SHALL hold its own level on the library, `read` or `write`; a level SHALL be granted explicitly and SHALL never follow from another grant; removal SHALL take effect on the next request, including through a link already held; and holding `write` SHALL NOT let an account grant it to anybody else unless the owner allows delegation.

#### Scenario: A reader, a writer and a removee
- **WHEN** three accounts hold `read`, `write` and `read` on one library, and the writer's grant is then removed
- **THEN** the reader lists and opens albums but cannot change them, the writer could change them before removal and cannot after, and each refused request answers 403

#### Scenario: Handing a level on
- **WHEN** an account holding `write` tries to grant `write` to another account while the owner allows no delegation
- **THEN** the answer is 403, and the owner sees no new grant

### Requirement: Two accounts see the same shared library
The list of albums, an album's timeline, the counts and the covers SHALL be the same for every account that may read the library, apart from what the account is not granted.

#### Scenario: Comparing two accounts
- **WHEN** two accounts that may read one library ask for its albums and for one album
- **THEN** the answers name the same albums, the same counts and the same covers in the same order
