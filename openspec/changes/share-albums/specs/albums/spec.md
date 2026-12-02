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
- **WHEN** the album's first asset, its cover, is removed from the album
- **THEN** the list shows the next first asset as the cover, and no cover once the album is empty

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

### Requirement: Access is a level per person, on the library or on one album
Every account SHALL hold its own level on the library, `read` or `write`; a level SHALL be granted explicitly and SHALL never follow from another grant; removal SHALL take effect on the next request; and holding `write` SHALL NOT let an account grant it to anybody else unless the owner allows delegation (D23 S4).

#### Scenario: A reader and a writer
- **WHEN** two accounts hold `read` and `write` on one library
- **THEN** the reader lists and opens albums and its album changes answer 403, and the writer's changes are written

#### Scenario: A writer removed
- **WHEN** the writer's grant is removed
- **THEN** its next request about the library answers 404, the same as a library that does not exist

#### Scenario: Handing a level on
- **WHEN** an account holding `write` tries to grant `write` to another account while the owner allows no delegation
- **THEN** the answer is 403, and the owner sees no new grant

### Requirement: An album can be shown to an account outside the library
An album SHALL carry a switch, shared or not, and a list of accounts it is shown to, each named explicitly with the level `read`. An account so named, holding no grant on the library, SHALL be able to list that album among those shared with it, read its assets, thumbnails and originals, and nothing else of the library. The album and its assets SHALL stay in the library that holds them, and an album grant SHALL never become a grant on the library and SHALL NOT be handed on (D23 S4).

#### Scenario: One album shown to an outside account
- **WHEN** an album is shared and an account with no grant on the library is named on it
- **THEN** that account sees the album under what is shared with it, with the same assets, count and cover as a member sees

#### Scenario: The rest of the library
- **WHEN** that account asks for the library's timeline, another album, or an asset that is not in the shared album
- **THEN** each answer is 404, the same as for a library that does not exist

#### Scenario: A change through an album grant
- **WHEN** that account sends an album change or trashes one of the album's assets
- **THEN** the answer is 404, as for a library that does not exist, and nothing is written

#### Scenario: An asset taken out of the album
- **WHEN** a member removes an asset from the shared album
- **THEN** the outside account's next request for that asset, its thumbnail or its original answers 404

#### Scenario: One person removed
- **WHEN** one of two named accounts is removed from the album
- **THEN** that account's next request for the album answers 404 and the other account still reads it

#### Scenario: The switch turned off
- **WHEN** the album's sharing is switched off
- **THEN** every named account's next request answers 404, the list of accounts is kept, and switching it on again restores exactly those accounts

#### Scenario: The album deleted
- **WHEN** the shared album is deleted
- **THEN** no account outside the library can read any of its assets, and no grant on it remains

### Requirement: What is saved is the original
An account that may read an asset, through the library or through an album shown to it, SHALL be able to save the original byte for byte. A JPEG copy MAY be offered beside it; it SHALL be labelled as a copy and SHALL NOT be what the default action saves (D23 S2).

#### Scenario: The original through an album grant
- **WHEN** one asset is saved by a member of the library and by an account the album is shown to
- **THEN** the two files have the same bytes and the same hash

#### Scenario: A HEIC original
- **WHEN** a HEIC asset is saved with the default action, and then with the copy
- **THEN** the first file is the HEIC original unchanged, and the second is a full-size, upright JPEG that the page named as a copy before it was saved

#### Scenario: No copy where none is needed
- **WHEN** the asset is a JPEG or a video, or a HEIC with no decoder present
- **THEN** the asset's detail says no copy can be made, the page offers none, and asking for one answers 404

### Requirement: An album can be taken whole by an account that may read it
An account that may read an album, as a member of the library or because the album is shown to it, SHALL be able to take the whole album in one action, and what it gets SHALL be the originals of every asset in the album, whichever account added them (D23 S3).

#### Scenario: Two contributors, taken by a reader
- **WHEN** an album holding assets uploaded by two accounts is taken whole by a third account that may only read
- **THEN** the count matches the album, every file has the bytes of its original, and no contributor's asset is missing

#### Scenario: Taken through an album grant
- **WHEN** an account the album is shown to takes it whole
- **THEN** it gets the same files as a member, and nothing that is not in the album

### Requirement: Two accounts see the same shared library
The list of albums, an album's timeline, the counts and the covers SHALL be the same for every account that may read the library, apart from what the account is not granted.

#### Scenario: Comparing two accounts
- **WHEN** two accounts that may read one library ask for its albums and for one album
- **THEN** the answers name the same albums, the same counts and the same covers in the same order

### Requirement: Sharing an album is recorded in the journal
Switching an album's sharing on or off, naming an account on it and removing one SHALL each be a journal operation (`album.share`, `album.grant`, `album.revoke`) sent by an account that may write the library, naming that account as the actor; a grant SHALL name an existing, enabled account and the level `reader`; and deleting the album SHALL remove every grant on it.

#### Scenario: A grant to an unknown account
- **WHEN** a writer names on an album an account id that no enabled account has
- **THEN** the answer is 400 and nothing is written

#### Scenario: Another level
- **WHEN** a writer sends `album.grant` with a level other than `reader`
- **THEN** the answer is 400 and nothing is written

#### Scenario: An album id used again
- **WHEN** a shared album is deleted and an album with the same id is created later
- **THEN** the new album is shown to no account until a writer shares it again

#### Scenario: The index rebuilt
- **WHEN** the index is deleted and rebuilt
- **THEN** every album's switch, named accounts and last change are as they were

### Requirement: An account sees what is shared with it
An account SHALL be able to list the albums shown to it, across libraries, without learning anything else of the libraries that hold them; and an account that may write a library SHALL be able to choose, by name, the accounts to show an album to.

#### Scenario: Shared with me
- **WHEN** two albums of two libraries are shown to an account, and a third has sharing switched off
- **THEN** its list of albums shared with it holds the first two, each with its title, count and cover, and nothing about the libraries

#### Scenario: Choosing people
- **WHEN** a writer opens an album's sharing
- **THEN** it can choose among the names of the other enabled accounts, and no login, role or grant of theirs is sent to it

### Requirement: Members see who changed an album
The albums a member lists SHALL say whether each is shared, with whom by name, and who changed it last and when.

#### Scenario: A rename by another writer
- **WHEN** one writer renames an album another writer made
- **THEN** both see the album as last changed by the first writer, at the time of the rename
