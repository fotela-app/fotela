# Spec Delta

## Purpose

The speed fotela promises at the size of a family's library.

## ADDED Requirements

### Requirement: The first screen of a large library is fast
On a library of 100,000 assets the first timeline page SHALL be answered in under 300 ms on the reference machine.

#### Scenario: First page
- **WHEN** the first timeline page of the 100,000-asset library is requested with a warm server
- **THEN** the median over 100 requests is under 300 ms

### Requirement: A cached thumbnail is fast
A thumbnail already in `derived/` SHALL be answered in under 20 ms.

#### Scenario: Cache hit
- **WHEN** a cached 256 thumbnail is requested
- **THEN** the median over 1000 requests is under 20 ms

### Requirement: Deep pages cost the same as the first
A timeline page reached by cursor SHALL take no longer than the first page by more than a small constant factor.

#### Scenario: Page 400
- **WHEN** the cursor has advanced through 96,000 assets
- **THEN** the next page is answered within twice the first page's time

### Requirement: Concurrent writers do not corrupt or starve
With 16 clients writing and 16 reading for one minute, no request SHALL fail with a busy database, and the live index SHALL equal a rebuilt one afterwards.

#### Scenario: The stress run
- **WHEN** the stress run finishes
- **THEN** there are no busy errors and `verify --full` and the rebuild comparison are clean
