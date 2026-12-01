# Spec Delta

## ADDED Requirements

### Requirement: What is pushed to a remote cannot be read there
Objects of a remote backup SHALL contain no plaintext of originals, metadata or names, whatever the instance's mode, unless the user explicitly chose a plain remote backup.

#### Scenario: A plaintext instance to S3
- **WHEN** a plaintext instance is pushed to a bucket and the bucket searched for known plaintext and names
- **THEN** none is found

### Requirement: The remote can be verified without a key
`backup verify` against a remote SHALL detect a missing or changed object using only the manifest.

#### Scenario: One object altered
- **WHEN** one object of the bucket is altered
- **THEN** `backup verify` names it without being given the passphrase

### Requirement: Incremental pushes hold for encrypted backups
The same file SHALL get the same object name on every push, so a second push uploads nothing.

#### Scenario: A second push
- **WHEN** the push runs twice
- **THEN** the second run uploads no original

### Requirement: Ciphertext and the backup passphrase restore everything
A remote backup and its passphrase SHALL restore a working library on a machine that has nothing else.

#### Scenario: A clean machine
- **WHEN** a restore runs on a clean machine with the bucket and the passphrase
- **THEN** `verify --full` is clean and the index equals the source's

### Requirement: The timeline returns before the originals
A restore SHALL make the timeline usable once metadata is back, while originals continue to arrive.

#### Scenario: Mid-restore
- **WHEN** metadata has been restored and originals are 10% back
- **THEN** the timeline lists every asset and missing originals are shown as not yet restored

### Requirement: The first remote push makes the user confirm the passphrase is kept elsewhere
The first push to a remote SHALL not proceed until the passphrase and recovery code have been confirmed.

#### Scenario: First push
- **WHEN** a remote push runs for the first time
- **THEN** it stops for the confirmation
