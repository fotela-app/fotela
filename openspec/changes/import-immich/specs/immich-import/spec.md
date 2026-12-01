# Spec Delta

## Purpose

Reading a library out of an Immich server into fotela, once or repeatedly, without changing Immich.

## ADDED Requirements

### Requirement: Immich is only read
The command SHALL send only read requests of the locked API version, and SHALL contact no host but the one named.

#### Scenario: Against a recording server
- **WHEN** the command runs against a test server that records requests
- **THEN** every request is a read of the documented endpoints

### Requirement: Every asset arrives once
Each Immich asset SHALL become one fotela asset with the same content, however many times the command runs.

#### Scenario: Three runs
- **WHEN** the command is applied three times
- **THEN** the asset count after the first run equals the count after the third

### Requirement: Albums, favourites, descriptions and names are kept
What a person gave in Immich SHALL be recorded as user data, and SHALL NOT replace what the fotela asset already has.

#### Scenario: An album of twelve
- **WHEN** an Immich album holds 12 assets
- **THEN** a fotela album of the same name holds the same 12

#### Scenario: A description already set in fotela
- **WHEN** the asset has a description in both
- **THEN** fotela's is kept

### Requirement: An interrupted run continues
A run stopped at any point SHALL, when run again, download only what is missing.

#### Scenario: Killed half way
- **WHEN** the run is killed after half the assets and started again
- **THEN** the second run downloads the other half only

### Requirement: Nothing is recorded without --apply
Without `--apply` the command SHALL download nothing into the library and SHALL report the counts it would import.

#### Scenario: A dry run
- **WHEN** the command runs without `--apply`
- **THEN** the library is unchanged and the report gives counts by kind

### Requirement: The key is not exposed
The API key SHALL NOT appear in the process list, the log or any report.

#### Scenario: After a run
- **WHEN** the log and `--json` output are searched for the key
- **THEN** it is not found
