# backup Specification

## Purpose

Keeping a second copy of the durable set in a folder, and getting a working library back from it.

## Requirements

### Requirement: A backup holds everything needed and nothing else
A backup SHALL contain every original a sidecar names, every sidecar, the journal, the documents under `meta/`, and `instance.json`, `config.toml` and `watch.json`, and SHALL NOT contain the index, derived files, staging, locks or `backup.json`.

#### Scenario: After a backup
- **WHEN** a data directory is backed up and the backup is restored
- **THEN** those files equal the source's by hash, except `watch.json`, which has another name, and nothing else was restored

#### Scenario: An import during the backup
- **WHEN** photos are imported by the server while it backs up
- **THEN** the restored copy passes `verify --full`

### Requirement: A backup does not stop the server
A backup started in the server SHALL leave requests and changes answered while it runs, and emptying the trash SHALL wait until it has ended.

#### Scenario: A change during a backup
- **WHEN** a favourite is set while a backup runs
- **THEN** it is recorded at once

#### Scenario: The timer during a backup
- **WHEN** the trash is due to be emptied while a backup runs
- **THEN** nothing is purged before the backup has ended

### Requirement: A backup is incremental
A backup SHALL NOT read or store again an original that the previous backup holds and that has not changed.

#### Scenario: Three new photos
- **WHEN** three photos are imported after a backup and a second one is made
- **THEN** the second reads the contents of three originals

### Requirement: A restore gives back a working library
Restoring to an empty or new folder SHALL give a data directory on which `verify --full` is clean and whose index equals the source's as of the backup; any other target SHALL be refused.

#### Scenario: Restore to a new place
- **WHEN** a backup is restored and opened
- **THEN** the timeline, tags, albums, trash and accounts equal the source's

#### Scenario: A folder with something in it
- **WHEN** the target is not empty
- **THEN** the command exits 2 and changes nothing

### Requirement: A restored copy watches nothing and backs up nowhere
A restore SHALL set the watched folders aside and SHALL NOT carry over where the source is backed up.

#### Scenario: A drill beside the original
- **WHEN** a restored copy is served while the original's watched folders hold new files
- **THEN** the copy imports none, removes none, and has no backup folder

### Requirement: An interrupted backup costs nothing
A backup stopped at any point SHALL leave every earlier backup restorable, SHALL NOT be listed itself, and SHALL NOT prevent the next one.

#### Scenario: Killed mid-copy
- **WHEN** fotela and restic are killed during a backup and another is started
- **THEN** it completes, and the earlier backup restores

### Requirement: The last good copy is not lost with the source
When an original of one of fotela's own libraries is missing or its bytes differ from its sidecar's hash, or metadata the last complete backup holds (a sidecar, a sealed journal segment, a library) is gone, without a recorded purge, a backup SHALL be reported as incomplete naming it. While the newest backup is incomplete, neither the last complete backup nor any made after it SHALL be prunable; when none is complete, none SHALL be.

#### Scenario: A vanished original
- **WHEN** an original is removed outside fotela, backups are made for 40 days and the backup is pruned
- **THEN** the original can still be restored

#### Scenario: A second loss while the first is not mended
- **WHEN** one original is damaged, a photo is imported and backed up, that photo's original then vanishes, backups are made for 40 days and the backup is pruned
- **THEN** the photo can still be restored

#### Scenario: A damaged original
- **WHEN** one byte of an original is changed and a backup is made
- **THEN** it is reported as incomplete naming the asset, and the good bytes can be restored

#### Scenario: A vanished sidecar
- **WHEN** a sidecar is removed outside fotela and a backup is made
- **THEN** it is reported as incomplete naming the sidecar, and the next one is too, until the sidecar is there again or the person accepts the loss for one backup

#### Scenario: A purged photo
- **WHEN** a photo is purged through fotela
- **THEN** the next backup is complete

### Requirement: Old backups leave only when asked
Pruning SHALL be a dry run unless applied, SHALL remove only backups more than 30 days older than the newest, and SHALL keep the newest one and the newest complete one. Nothing else SHALL remove a backup.

#### Scenario: Purged yesterday
- **WHEN** a photo purged after the last backup is followed by a backup and an applied prune
- **THEN** the photo can still be restored

#### Scenario: Without apply
- **WHEN** `backup prune` runs without `--apply`
- **THEN** it says what would go and nothing changes

### Requirement: A backup can be checked without the source
`backup verify` SHALL need neither the data directory nor a stopped server, and with `--full` SHALL read every stored byte and exit 1 when any is wrong.

#### Scenario: One flipped byte
- **WHEN** one byte of a stored file is changed
- **THEN** `backup verify --full` exits 1

### Requirement: Where a backup goes is guarded
Setting the folder on the page SHALL need an administrator and that account's password, and SHALL be refused when nobody logs in. The folder SHALL exist and be empty or hold this instance's backup, and SHALL NOT overlap the data directory, the cache, an external library or a watched folder.

#### Scenario: A wrong password
- **WHEN** an administrator's session sends a folder with a wrong password
- **THEN** it is refused, counted by the login throttle, and nothing is written

#### Scenario: Another instance's backup
- **WHEN** the folder holds another instance's backup
- **THEN** it is refused and unchanged

#### Scenario: A server without accounts
- **WHEN** no account exists, or `--no-login` was given
- **THEN** the page cannot set the folder

### Requirement: A missing target is never replaced
A backup SHALL stop with an error when the recorded backup is not in its folder.

#### Scenario: The share is not mounted
- **WHEN** the mount point is an empty folder
- **THEN** the backup fails naming the folder, and nothing is written into it

### Requirement: A backup password is optional and never shown
A backup SHALL be made with or without a password, as chosen when it is set up. A password SHALL NOT appear on a command line, in output, or in any answer.

#### Scenario: With a password
- **WHEN** a backup with a password is restored without it
- **THEN** it is refused; with it, it is restored

#### Scenario: Asking for the status
- **WHEN** an administrator reads the backup's status
- **THEN** it says whether there is a password and not what it is

### Requirement: External libraries are included only when asked
By default a backup SHALL hold only the metadata of an external library and SHALL say that its files are not covered. With the option it SHALL hold the files their sidecars name. The library's folder SHALL never be written to.

#### Scenario: By default
- **WHEN** a data directory with an external library is backed up
- **THEN** none of that library's files is in the backup, and the report says so

#### Scenario: With the option
- **WHEN** the option is on and the backup is restored with `--external-to`
- **THEN** the files are there under the library's slug, and the library's own folder is as it was

### Requirement: Only administrators see or start backups
The status, the folder and the start of a backup SHALL be answered to administrators only, and a second start while one runs SHALL be refused.

#### Scenario: A member
- **WHEN** a member asks for any of the three
- **THEN** it is refused as every administrator's route is

### Requirement: The last backup is visible
The page SHALL show an administrator when the last backup was made, whether it was complete, what was wrong, and the progress of one that runs.

#### Scenario: A failed backup
- **WHEN** a backup fails
- **THEN** the page says so and why until one succeeds
