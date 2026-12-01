# Spec Delta

## Purpose

Going through assets that need a person's decision, one at a time, quickly.

## ADDED Requirements

### Requirement: Each decision is one keystroke and one record
Answering the queue's question for an asset SHALL record the corresponding operations and move to the next asset without further input.

#### Scenario: Sixty a minute
- **WHEN** a person answers 60 assets by keyboard
- **THEN** 60 assets have left the queue and the journal has their records

### Requirement: A decided asset leaves the queue and a skipped one stays
An asset SHALL be in a queue exactly while the queue's condition holds for it.

#### Scenario: Skip
- **WHEN** an asset is skipped
- **THEN** it is still in the queue on the next visit

### Requirement: A decision can be taken back
The last decisions SHALL be reversible from the review page by recording the inverse operations.

#### Scenario: Back
- **WHEN** a person goes back one asset and undoes
- **THEN** the asset is in the queue again with its earlier state
