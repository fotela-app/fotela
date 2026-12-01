# Spec Delta

## ADDED Requirements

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
