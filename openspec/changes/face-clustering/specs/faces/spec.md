# Spec Delta

## Purpose

Finding the same person across pictures, with a person always making the call.

## ADDED Requirements

### Requirement: No name is given without a person
A face SHALL be attached to a named person only by a person's decision.

#### Scenario: After indexing
- **WHEN** faces are detected and clustered and nobody has reviewed
- **THEN** no asset has a person

### Requirement: A person's decisions are never violated
No clustering SHALL put two faces a person separated into one group, or split two faces a person joined.

#### Scenario: Twins separated
- **WHEN** two similar faces are marked as different people and clustering is recomputed
- **THEN** they are in different groups

### Requirement: Candidate groups are rarely wrong
On the labelled sample, at least 95% of the pairs placed in the same candidate group SHALL be the same person.

#### Scenario: The labelled sample
- **WHEN** the sample of 1,000 labelled pictures is clustered
- **THEN** the pairwise precision is at least 95%

### Requirement: ML can be cleared without losing decisions
Clearing and recomputing faces SHALL keep every decision a person made.

#### Scenario: Clear and recompute
- **WHEN** faces are cleared and recomputed
- **THEN** confirmed people still have their confirmed faces

### Requirement: A wrong merge is undone in one step
Splitting a confirmed group SHALL be one action in the review page.

#### Scenario: Split
- **WHEN** a person splits a group in two
- **THEN** the two groups exist and the constraint is recorded
