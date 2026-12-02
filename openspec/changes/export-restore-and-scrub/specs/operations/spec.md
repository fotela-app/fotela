# Spec Delta

## Purpose

Keeping a library healthy over years: checking, exporting, upgrading and proving it can be restored.

## ADDED Requirements

### Requirement: An export needs no fotela to use
An export SHALL be a folder of ordinary files in which every original can be opened and every album, tag and caption read with a file manager and a text editor.

#### Scenario: On a machine without fotela
- **WHEN** an export is opened on a machine without fotela
- **THEN** pictures open and albums are readable

### Requirement: Damage is found without anyone asking
A scheduled scrub SHALL rehash every original within its period and SHALL report any that is missing or changed.

#### Scenario: A flipped byte
- **WHEN** one byte of an original is changed while the server runs
- **THEN** within the scrub period a finding names that asset

### Requirement: A restore is fast enough to rely on
A 100 GB library SHALL restore from a local or gigabit-LAN backup to a usable timeline in under 30 minutes.

#### Scenario: The drill
- **WHEN** the drill is run on the reference machine
- **THEN** the measured time is recorded and under 30 minutes

### Requirement: An older program does not damage a newer library
A binary older than the data directory's newest writer SHALL either work without losing newer data or refuse to write.

#### Scenario: Sidecars from a newer extractor
- **WHEN** an older binary opens a library whose sidecars a newer extractor wrote
- **THEN** it leaves them unchanged

### Requirement: An album leaves whole
An export SHALL be able to take one album, and what it takes SHALL include the assets of every account that added to it, not only one account's, and SHALL be arranged in the folder by album (D23 S3).

#### Scenario: An album with two contributors
- **WHEN** an album holding assets from two accounts is exported
- **THEN** every asset of the album is in the export, and the album is one readable grouping, not a flat pile

#### Scenario: A shared album read from the album
- **WHEN** a person who is not the account that made the album opens the export
- **THEN** the album and its assets are complete, with no reference to an account that would refuse them

### Requirement: fotela contacts nobody on its own
No command SHALL open a network connection the user did not ask for.

#### Scenario: Under a network monitor
- **WHEN** init, import, serve, verify and backup to a local folder run under a monitor
- **THEN** no outbound connection is seen
