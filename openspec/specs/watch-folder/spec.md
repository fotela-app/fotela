# watch-folder Specification

## Purpose

Importing what appears in a folder without anyone asking.

## Requirements

### Requirement: Files dropped into a watched folder are imported
Every importable file placed in a watched folder SHALL become an asset of the folder's library without any command being run, while `fotela serve` or `fotela watch run` is running.

#### Scenario: A thousand files
- **WHEN** 1000 files are copied into the folder while the watcher runs
- **THEN** the library gains exactly the assets a single `fotela import` of that folder would give

#### Scenario: A picture and its video
- **WHEN** a picture and a short video with the same stem arrive in the same folder a few seconds apart
- **THEN** they become one asset with a live video, as `fotela import` would make them

#### Scenario: The server keeps writing
- **WHEN** a large batch is being imported by the watcher inside `fotela serve`
- **THEN** an operation submitted through the page is recorded without waiting for the whole batch

### Requirement: A file still being written is not imported
A file SHALL NOT be imported until two looks at least the settle period apart have found it with the same size and modification time, and SHALL NOT be imported while it has a temporary name.

#### Scenario: A slow copy
- **WHEN** a large file takes a minute to arrive
- **THEN** no asset exists for it until it is complete, and the asset's hash is that of the whole file

#### Scenario: An old modification time
- **WHEN** a file arrives carrying a modification time of last year and is still growing
- **THEN** it is not imported until it has stopped changing

#### Scenario: A temporary name
- **WHEN** a file named `.syncthing.IMG_1.jpg.tmp` or `IMG_1.jpg.part` sits in the folder
- **THEN** it is not imported and not listed as skipped

### Requirement: Nothing is imported twice
A file already in the library by content SHALL NOT create a second asset, across restarts and rescans. A file the watcher has imported, found in the library or skipped SHALL NOT be read again while its size and modification time are unchanged and the index is not rebuilt; a file that failed is tried again when it changes and at each start of the watcher.

#### Scenario: Restart and rescan
- **WHEN** the watcher is restarted and scans the folder again
- **THEN** the asset count is unchanged

#### Scenario: Killed in the middle
- **WHEN** the watcher is killed while importing and started again
- **THEN** every file ends up imported once

#### Scenario: After a rebuild
- **WHEN** the index is rebuilt and the watcher scans the folder again
- **THEN** the asset count is unchanged

### Requirement: Purged content does not come back
A file whose content was purged from the folder's library SHALL NOT be imported by the watcher; it SHALL be listed as skipped with that reason and left in place.

#### Scenario: A purged photo still in the folder
- **WHEN** an asset imported from a watched folder is purged, the index is rebuilt and the folder is scanned again
- **THEN** no asset is created for the file and it is listed as skipped

### Requirement: Source files are kept unless told otherwise
The watcher SHALL NOT create, change, rename or remove anything in the folder unless the folder has the delete-after-import switch. With the switch it SHALL remove a file only after the file's content is in a committed asset, the stored original has been read back and matches the file's hash, and the file is still the one that was read: reached without leaving the folder or passing a symbolic link, with the same size, modification time and content. It SHALL NOT remove directories.

#### Scenario: Default
- **WHEN** files are imported from a folder without the switch
- **THEN** the folder's names, sizes, modification times and bytes are as before

#### Scenario: With the switch
- **WHEN** a file is imported from a folder with the switch
- **THEN** the file is gone from the folder and the library holds its bytes

#### Scenario: With the switch, already in the library
- **WHEN** a file whose content the library already has arrives in a folder with the switch
- **THEN** it is removed after the stored original has been read back and matches

#### Scenario: With the switch, import fails or is skipped
- **WHEN** a file cannot be imported or is of a skipped type
- **THEN** it stays in the folder

#### Scenario: With the switch, the stored original is damaged
- **WHEN** the stored original read back does not match the file's hash
- **THEN** the file stays in the folder and is listed as failed

#### Scenario: Killed between commit and removal
- **WHEN** the watcher is killed after an asset is committed and before its source file is removed
- **THEN** after a restart the file is removed and there is still one asset

### Requirement: A missed notification only delays
A file whose notification was lost, or in a folder that cannot be watched for notifications, SHALL be imported by the next periodic scan.

#### Scenario: Files added while stopped
- **WHEN** files are added while the watcher is not running
- **THEN** they are imported after it starts

### Requirement: A folder that is not there stops nothing
An unreachable watched folder SHALL be reported as offline and SHALL NOT stop the watcher, the other folders, or the server's writes.

#### Scenario: The folder disappears and comes back
- **WHEN** a watched folder is renamed away while the server runs, an operation is submitted, and the folder is put back with a new file in it
- **THEN** the operation is recorded, the folder is reported offline in between, and the new file is imported afterwards

### Requirement: Watched folders are configured with the server stopped
`fotela watch add <dir> --library <slug> [--delete-after-import]`, `fotela watch list` and `fotela watch remove <dir>` SHALL manage the configuration, which is kept in the data directory. `watch add` SHALL refuse a folder that does not exist, that contains or lies inside the data directory, an external library's folder or another watched folder, and SHALL refuse an external library as the target.

#### Scenario: Overlapping the data directory
- **WHEN** `fotela watch add` is given the data directory or a folder inside it
- **THEN** it exits 2 and nothing is configured

#### Scenario: Removing a watch
- **WHEN** a folder is removed with `fotela watch remove`
- **THEN** the assets imported from it stay and the folder is no longer scanned

### Requirement: What could not be imported is visible
Files skipped or failed SHALL be listed with the reason by `fotela watch list` and, while the server runs, by `GET /api/watch`.

#### Scenario: An unrecognised RAW
- **WHEN** a file of a skipped type is dropped in
- **THEN** it is listed as skipped with its reason and left in place

#### Scenario: While the server runs
- **WHEN** `GET /api/watch` is requested
- **THEN** it answers each folder with its library, whether it is reachable, counts by outcome and the skipped and failed files

### Requirement: Only a newly seen file restores from the trash
A file that appears in a watched folder after the folder was first gone through completely SHALL restore the trashed asset with its content. A file met while the folder is gone through for the first time, after it was added or after the index was rebuilt, SHALL NOT.

#### Scenario: A photo dropped again
- **WHEN** a photo is trashed and a file with its content appears in the folder under a new name
- **THEN** the asset is restored

#### Scenario: After a rebuild
- **WHEN** a trashed photo's file is still in the folder, the index is rebuilt and the folder is gone through again
- **THEN** the asset is still in the trash

#### Scenario: Killed during the first pass
- **WHEN** the watcher is killed half way through the first pass after a rebuild and started again
- **THEN** no trashed asset was restored by the files of that pass

### Requirement: A file whose content is in the trash is kept
Even with the delete-after-import switch, the watcher SHALL NOT remove a file whose content is only in an asset that is in the trash; it SHALL list the file as skipped with that reason.

#### Scenario: With the switch, the content stays in the trash
- **WHEN** a file whose asset is in the trash, and is not restored by it, is met in a folder with the switch
- **THEN** it stays in the folder and is listed as skipped with that reason

#### Scenario: With the switch, the content is restored
- **WHEN** a newly seen file restores its asset in a folder with the switch
- **THEN** it is removed after the stored original has been read back and matches
