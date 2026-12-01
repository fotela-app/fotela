# Spec Delta

## Purpose

What an encrypted instance keeps on disk, and what someone holding only the disk can learn or change.

## ADDED Requirements

### Requirement: Both stores behave the same above the interface
Every test of the store conformance suite SHALL pass on the plaintext and the encrypted implementation.

#### Scenario: CI
- **WHEN** the conformance suite runs in CI
- **THEN** it runs against both implementations and both pass

### Requirement: The disk reveals no picture and no metadata
No file of an encrypted data directory SHALL contain plaintext of an original, a thumbnail, a sidecar, a journal record or a file name, and blob names SHALL not be derivable without the key.

#### Scenario: Searching the disk
- **WHEN** known plaintext markers from originals, sidecars and names are searched for across the data directory
- **THEN** none is found

### Requirement: Tampering is detected
Reading a container whose blocks were reordered, truncated, swapped with another file's, or whose header was changed SHALL fail and SHALL return no plaintext of the damaged part.

#### Scenario: Two blocks swapped
- **WHEN** two blocks of a container are exchanged
- **THEN** reading fails with an integrity error

#### Scenario: Truncated
- **WHEN** the last block is removed
- **THEN** reading fails

### Requirement: A range can be read without the whole file
A byte range of a blob SHALL be readable by decrypting only the blocks it covers.

#### Scenario: The last megabyte of a large video
- **WHEN** a range at the end of a 1 GiB blob is read
- **THEN** only the covering blocks are read from disk

### Requirement: An independent implementation agrees
The committed test vectors SHALL be reproduced by the Rust code and decrypted by an independent implementation.

#### Scenario: The vector script
- **WHEN** the independent script runs over the vectors
- **THEN** every plaintext matches

### Requirement: Changing the passphrase rewrites only the keyring
A passphrase change SHALL leave every container byte for byte unchanged.

#### Scenario: After a change
- **WHEN** the passphrase is changed
- **THEN** only `keys/keyring` differs
