# Spec Delta

## Purpose

Reading a macOS Photos library into fotela without changing it.

## ADDED Requirements

### Requirement: The Photos library is only read
The command SHALL NOT create, change or remove anything inside the library bundle.

#### Scenario: After an applied run
- **WHEN** the command has run with `--apply`
- **THEN** every file in the bundle has the same size, time and content

### Requirement: Every original arrives once
Each file under `originals/` of an importable type SHALL become one asset, however many times the command runs.

#### Scenario: Two runs
- **WHEN** the command is applied twice
- **THEN** the second run adds nothing

### Requirement: An unreadable database costs only the albums
When albums and favourites cannot be read, the command SHALL still import the files and SHALL report that albums were not read.

#### Scenario: An unknown schema
- **WHEN** the database has a schema the reader does not know
- **THEN** files are imported and the report says albums and favourites were skipped
