# Spec Delta

## Purpose

Running fotela on a host that must not be able to read the library.

## ADDED Requirements

### Requirement: A locked server gives nothing
Until it is unlocked, the server SHALL answer no data route and SHALL accept no upload.

#### Scenario: After a reboot
- **WHEN** the server starts and a timeline is requested
- **THEN** the answer is the locked state and nothing is read from the store

### Requirement: The passphrase is never on disk
The passphrase and the master key SHALL NOT be written to any file, log or dump.

#### Scenario: Searching after use
- **WHEN** the instance is unlocked and used, and the disk searched for the passphrase
- **THEN** it is not found

### Requirement: Ciphertext and passphrase restore a library
A copy of the data directory and the passphrase SHALL be enough to open the library on another machine.

#### Scenario: A new machine
- **WHEN** the directory is copied to a new machine and unlocked
- **THEN** `verify --full` is clean

### Requirement: The recovery code resets the passphrase
The recovery code SHALL allow a new passphrase to be set without the old one.

#### Scenario: Passphrase forgotten
- **WHEN** a reset is done with the recovery code
- **THEN** the library opens with the new passphrase and no picture file changed

### Requirement: A weak passphrase is refused
A chosen passphrase below the strength threshold SHALL be refused at `init` and at change.

#### Scenario: `password1`
- **WHEN** a weak passphrase is given
- **THEN** it is refused with the reason

### Requirement: Decoding leaves no plaintext on disk
Thumbnailing any supported type in encrypted mode SHALL leave no plaintext file on a disk-backed file system at any moment.

#### Scenario: A HEIC and a video
- **WHEN** thumbnails of a HEIC and a video are made while the temp directory is watched
- **THEN** no plaintext file appears on disk

### Requirement: The database is unreadable without the key
The index file SHALL not be openable as a SQLite database and SHALL contain no plaintext tag, name or path.

#### Scenario: `sqlite3 index.db`
- **WHEN** the index is opened with plain SQLite
- **THEN** it is refused
