# Spec Delta

## Purpose

How a person selects assets in the page and changes many at once.

## ADDED Requirements

### Requirement: A batch is applied once
A batch of operations sent more than once, wholly or partly, SHALL leave the journal with exactly one record per asset and operation.

#### Scenario: A retry after a lost answer
- **WHEN** the answer to a 5,000-asset batch is lost and the page sends it again
- **THEN** the journal holds 5,000 records for it, not 10,000

### Requirement: A large batch does not stall the page or the server
A batch over 5,000 assets SHALL complete while the page stays responsive and other requests are answered.

#### Scenario: Tag 5,000
- **WHEN** 5,000 assets are tagged in one action
- **THEN** the page shows progress, thumbnails keep loading, and the batch ends with a count

### Requirement: A partly failed batch says what failed
When some operations of a batch are refused, the page SHALL say how many succeeded and which assets did not.

#### Scenario: One asset purged meanwhile
- **WHEN** one asset of the selection no longer exists
- **THEN** the others are changed and that one is reported

### Requirement: Albums can be made and browsed
A person SHALL be able to create, rename and delete albums, add and remove assets, and browse an album as a timeline.

#### Scenario: A new album from a selection
- **WHEN** 20 assets are selected and added to a new album
- **THEN** the album's page shows those 20

### Requirement: What the page shows is what the journal says
After any change the page SHALL show the state a reload would show.

#### Scenario: Reload after a batch
- **WHEN** the page is reloaded after a batch
- **THEN** nothing differs from before the reload
