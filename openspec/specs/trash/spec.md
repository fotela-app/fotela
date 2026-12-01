# trash Specification

## Purpose

How an asset is deleted, kept for a while, restored or finally removed, and what is on record about it.

## Requirements

### Requirement: Deleting moves an asset to the trash and removes no file
Trashing an asset SHALL record `asset.trash` and SHALL NOT remove or change its original, sidecar or thumbnails.

#### Scenario: An asset is trashed
- **WHEN** `fotela trash add` names an asset
- **THEN** it is absent from the timeline, and every file of it is unchanged on disk

#### Scenario: An unknown asset among several
- **WHEN** `fotela trash add` or `fotela restore` names two assets and one does not exist
- **THEN** it is refused naming that one, and nothing is recorded

### Requirement: A trashed asset can be restored
Restoring a trashed asset SHALL return it to where it was, with its tags, albums and edits.

#### Scenario: Restore
- **WHEN** a trashed asset is restored
- **THEN** the timeline and its albums show it as before

### Requirement: The trash is emptied only after the retention
Emptying SHALL purge only assets that are in the trash, and have been for at least the time asked for, 30 days unless another is given, at the moment each is purged.

#### Scenario: One day in the trash
- **WHEN** the trash is emptied with the default retention
- **THEN** an asset trashed yesterday is untouched

#### Scenario: Restored while it is being emptied
- **WHEN** an asset is restored after the emptying listed it and before its turn
- **THEN** it is not purged, and the run says it was kept

### Requirement: After emptying nothing of the asset is left
Purging SHALL remove the asset's originals, sidecars and the thumbnails in this instance's cache, in every size and version.

#### Scenario: Thirty-one days
- **WHEN** an asset with thumbnails of both sizes has been in the trash for 31 days and the trash is emptied
- **THEN** its originals, sidecar and thumbnails are gone and `verify --full` is clean

#### Scenario: The thumbnails of another library
- **WHEN** another library has the same content
- **THEN** that library's original and thumbnails are untouched

#### Scenario: An external library
- **WHEN** an external asset's time is over and the trash is emptied
- **THEN** fotela's own record and thumbnails of it are gone and the file in the folder is untouched

### Requirement: Nothing is purged without being asked
`fotela trash empty` SHALL remove nothing without `--apply`, and `serve` SHALL empty no trash unless it was started with `--empty-trash`.

#### Scenario: A dry run
- **WHEN** `fotela trash empty` runs
- **THEN** it lists the assets and bytes, and the data directory is unchanged

#### Scenario: A server without the flag
- **WHEN** `serve` runs without `--empty-trash` past the time of an expired asset
- **THEN** the asset is still in the trash

#### Scenario: A server with the flag
- **WHEN** `serve --empty-trash` runs and an asset's time is over
- **THEN** it is purged, and other requests are answered meanwhile

### Requirement: A file that cannot be removed stops nothing
When an original cannot be removed, the purge SHALL complete without it, the server SHALL keep serving and writing, and the data directory SHALL open again; the file SHALL be reported and tried again at the next emptying.

#### Scenario: A folder that refuses
- **WHEN** one of three expired assets is in a folder whose files cannot be removed and the trash is emptied
- **THEN** the three are gone from the library, the report names the file, and a change made afterwards is recorded

#### Scenario: Killed, then refused at the start
- **WHEN** the process is killed after the purge is recorded and its file cannot be removed at the next start
- **THEN** the start succeeds and says what is left

#### Scenario: Once it can be removed
- **WHEN** the folder allows it again and the trash is emptied
- **THEN** the file is gone and `verify --full` is clean

### Requirement: A leftover that was imported again is kept
A retry SHALL NOT remove a file that an asset of the library refers to, or whose content is not the one recorded.

#### Scenario: The same photo imported again
- **WHEN** a leftover's content is imported again before the next emptying
- **THEN** the emptying keeps the file, and the new asset is intact

### Requirement: An interrupted purge heals
A run killed at any point SHALL leave a state that the next start completes, and SHALL leave no asset in the index that a rebuild would not have.

#### Scenario: Killed between blob and sidecar
- **WHEN** the process is killed at `purge.blob_deleted` during an emptying
- **THEN** the next start finishes that purge, and the rest are still in the trash or purged

### Requirement: Every emptying is on record
Each run that has something to purge SHALL write, before it removes anything, what it intends, and at its end what it purged, what it kept and what it could not remove. A finished record SHALL never change.

#### Scenario: After a run
- **WHEN** a run purged three assets
- **THEN** its record names the three, who ran it and both times

#### Scenario: The record cannot be written
- **WHEN** the record of the intention cannot be written
- **THEN** nothing is purged

#### Scenario: A run that died
- **WHEN** the process is killed during a run
- **THEN** the record shows no end, and stays

### Requirement: Importing trashed content restores it
`fotela import` of content that is in the trash SHALL restore its asset and say so; `scan` SHALL NOT restore.

#### Scenario: Import again
- **WHEN** a trashed photo is imported again
- **THEN** the same asset is in the timeline, and the report counts one restored

#### Scenario: Content that is not in the trash
- **WHEN** a photo the library shows is imported again
- **THEN** it is a duplicate and the journal is unchanged

#### Scenario: A scan
- **WHEN** an external asset is trashed and the library is scanned
- **THEN** it is still in the trash

### Requirement: The trash can be read
Whoever may read a library SHALL be able to list its trash, newest first, with the time each asset was trashed and the time it is kept until, and to see the thumbnails; originals in the trash SHALL stay unavailable.

#### Scenario: A reader lists the trash
- **WHEN** a member with a reader grant asks for the trash
- **THEN** the trashed assets are listed, and their thumbnails are answered when asked for as trash

#### Scenario: A library not granted
- **WHEN** a member asks for the trash of a library they were not granted
- **THEN** the answer is 404, as for a library that does not exist

#### Scenario: Asked for as an ordinary thumbnail
- **WHEN** a trashed asset's thumbnail is asked for without saying it is trash, or its original is
- **THEN** the answer is 404

#### Scenario: An asset that is not in the trash
- **WHEN** a thumbnail is asked for as trash and the asset is in the timeline
- **THEN** the answer is 404

### Requirement: The page trashes and restores
The page SHALL let whoever may write move the open picture to the trash and undo it, and SHALL show the trash with a way to restore each asset. It SHALL offer no way to delete for good.

#### Scenario: From the viewer and back
- **WHEN** a writer moves the open picture to the trash, opens the trash and restores it
- **THEN** the picture is in the timeline where it was

#### Scenario: A reader
- **WHEN** a reader opens a picture and the trash
- **THEN** neither trashing nor restoring is offered
