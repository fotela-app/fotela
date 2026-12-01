# Spec Delta

## Purpose

Sending the photos in a folder on one computer to a library on a fotela server, with `fotela push`, over the upload interface the phone apps and the page also use.

## ADDED Requirements

### Requirement: A pushed folder becomes the assets importing it gives
`fotela push <dir>` SHALL choose files as `fotela import` does, and each file it sends SHALL become the same asset as importing it locally, except that the sidecar's `sources` kind is `upload`. Content the library has in its trash or has purged is not sent (below).

#### Scenario: Push versus import
- **WHEN** a folder whose files all have different contents is pushed to one empty library and imported into another
- **THEN** each file's original has the same relative path and bytes in both, and the sidecars differ only in `asset_id`, `imported_at` and `sources`

#### Scenario: Files import would not take
- **WHEN** the folder holds hidden files, symbolic links and files that are not photos or videos
- **THEN** none of their bytes is sent, and the files `import` reports as skipped are reported as skipped

### Requirement: Only what the library lacks is sent
A push SHALL hash each file locally, ask the server which contents the library lacks, and send only those, each content once.

#### Scenario: A second push
- **WHEN** the same folder is pushed twice
- **THEN** the second run sends no file's bytes and reports every file as a duplicate

#### Scenario: Two copies in the folder
- **WHEN** two files in the folder have the same contents, which the library lacks
- **THEN** one is sent, and the other is reported as a duplicate

#### Scenario: A large folder
- **WHEN** a folder of 2,500 files is pushed
- **THEN** no query names more than 1,000 hashes, and every file is accounted for in the report

### Requirement: A push leaves trashed content in the trash
A push SHALL NOT send content the server reports as trashed, SHALL report it as skipped with that reason, and SHALL NOT restore its asset.

#### Scenario: A photo in the trash
- **WHEN** a pushed photo is trashed in the library and the folder is pushed again
- **THEN** its bytes are not sent, it is reported as trashed, and it is still in the trash

### Requirement: A push never brings back purged content
A push SHALL NOT send content the server reports as purged, and SHALL report it as skipped with that reason.

#### Scenario: A photo purged on the server
- **WHEN** a pushed photo is purged from the library and the folder is pushed again
- **THEN** its bytes are not sent, it is reported as purged, and the library is unchanged

### Requirement: An interrupted push continues when run again
A push run again after an interruption SHALL send only the remainder of a file the server still holds part of, and SHALL NOT join the parts of two different contents.

#### Scenario: Connection lost at 60%
- **WHEN** the connection drops after the server recorded 60% of a file, and the push is run again
- **THEN** only the bytes after the recorded offset are sent, and the asset's content hash is the file's

#### Scenario: The server no longer has the part
- **WHEN** the part was removed from the server before the push is run again
- **THEN** the whole file is sent

#### Scenario: The file changed in between
- **WHEN** a file is edited after its upload was interrupted and the push is run again
- **THEN** the edited file is sent whole, and no asset has a mixture of the two

### Requirement: A Live Photo is pushed as one unit
A push SHALL mark a picture and video as one Live Photo exactly when importing the folder into that library would pair them, and SHALL never leave a half waiting for a partner it is not sending.

#### Scenario: A picture and its video
- **WHEN** a folder holding `IMG_1.HEIC` and a short `IMG_1.MOV` is pushed
- **THEN** the library gains one asset with the video as its live video

#### Scenario: The library already has the picture
- **WHEN** only the video of such a pair is missing from the library
- **THEN** the video is sent unmarked and imported at once

#### Scenario: Interrupted between the halves
- **WHEN** the push is killed after the picture was answered `held` and before the video is sent, and is run again within 24 hours
- **THEN** the library ends with one asset that has the video, and no second asset for the picture

### Requirement: Credentials are sent only over TLS
A push SHALL refuse a server address that is neither `https` nor a loopback `http` address before connecting, SHALL refuse a certificate it cannot verify, and SHALL NOT send its credentials to another origin on a redirect.

#### Scenario: Plain http to another computer
- **WHEN** the server address is `http://nas.local:8470`
- **THEN** the command exits 2 naming the reason, and no connection is made

#### Scenario: A redirect elsewhere
- **WHEN** the server answers with a redirect to another origin
- **THEN** the push stops with an error, and the other origin receives no request

### Requirement: A push uses a device token
A push SHALL authenticate with a device token, SHALL need no password at each run, and SHALL NOT print the token or accept it as a command-line argument.

#### Scenario: Run unattended
- **WHEN** a push whose token was set up earlier runs without a terminal
- **THEN** it completes without asking for anything

#### Scenario: A revoked token
- **WHEN** the token was revoked on the server
- **THEN** the push sends no file, says the token is not accepted, and exits 2

### Requirement: A refusal of the whole push is reported before any file is sent
A push SHALL ask about the library before sending a file, and SHALL stop with the reason when the account may not write to it, when it is external, when the account sees no such library, or when the server is locked.

#### Scenario: A reader's token
- **WHEN** the token's account can only read the library
- **THEN** no file's bytes are sent, and the command says the account may not write and exits 2

#### Scenario: No such library, or none this account sees
- **WHEN** the named library does not exist, or exists and the account was not granted it
- **THEN** both give the same message and exit code 2

#### Scenario: An external library
- **WHEN** the account may write to the library and the library is external
- **THEN** no file's bytes are sent, and the command says external libraries take no uploads and exits 2

#### Scenario: A locked server
- **WHEN** a push runs against a locked encrypted server
- **THEN** it says the server needs unlocking, sends no file's bytes, and exits 2

### Requirement: A busy server is retried
A push SHALL wait as long as the server's `Retry-After` says when it answers that it is busy, and SHALL then try that file again.

#### Scenario: Every place taken
- **WHEN** the server answers `503` with `Retry-After` for a file, and later has room
- **THEN** the file is sent after the wait and reported as imported

### Requirement: A push reports every file like import
A push SHALL report imported, duplicate, skipped and failed files, also with `--json`; one file's failure SHALL NOT stop the others, and SHALL make the exit code 1.

#### Scenario: One file cannot be read
- **WHEN** one of ten new files cannot be read
- **THEN** the other nine are imported, the report names the failed one, and the exit code is 1

### Requirement: A push never changes the folder it reads
A push SHALL NOT create, change, rename or remove anything in the folder it sends.

#### Scenario: Before and after
- **WHEN** a folder is pushed, interrupted and pushed again
- **THEN** its names, sizes, modification times and bytes are what they were
