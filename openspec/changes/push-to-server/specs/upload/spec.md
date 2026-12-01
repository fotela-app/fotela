# Spec Delta

## ADDED Requirements

### Requirement: A staged upload is not plaintext in encrypted mode
In encrypted mode no byte of an upload, nor its name, content hash or group, SHALL be unencrypted in any file fotela writes, at any moment.

#### Scenario: Killed mid-upload
- **WHEN** the server is killed during an upload and the disk is searched for the file's bytes, name and content hash
- **THEN** none is found

#### Scenario: A held half
- **WHEN** one half of a Live Photo is waiting for the other and the disk is searched
- **THEN** its bytes, name, content hash and group are not found

### Requirement: An interrupted upload continues in encrypted mode
In encrypted mode an interrupted upload SHALL continue from its recorded offset after the server was restarted and unlocked, under the same guarantees as in plaintext mode.

#### Scenario: Killed, restarted and unlocked
- **WHEN** an encrypted server is killed while receiving a body, started, unlocked, and the client continues from the offset `HEAD` reports
- **THEN** the asset's content hash is the file's

#### Scenario: Complete before the restart
- **WHEN** an encrypted server is killed after an upload's last byte and before its import, and started
- **THEN** nothing is imported while it is locked, and the file is imported, once, after it is unlocked
