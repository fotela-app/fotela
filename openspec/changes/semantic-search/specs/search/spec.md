# Spec Delta

## Purpose

Finding pictures by describing them.

## ADDED Requirements

### Requirement: A described picture is found
A text query SHALL return assets ranked by how well their pictures match the text.

#### Scenario: Synthetic pictures
- **WHEN** a library of synthetic pictures of known content is searched for one of the contents
- **THEN** the matching pictures rank first

### Requirement: Nothing leaves the machine
Indexing and searching SHALL make no network connection.

#### Scenario: Offline
- **WHEN** indexing and a search run with networking disabled
- **THEN** both succeed

### Requirement: ML results can be removed and recomputed
`fotela ml clear` SHALL remove every embedding, after which search returns nothing until indexing runs again, and the truth files SHALL be unchanged throughout.

#### Scenario: Clear and reindex
- **WHEN** embeddings are cleared and recomputed
- **THEN** `originals/` and `meta/` are byte for byte the same and search results are the same

### Requirement: Indexing can be interrupted
An indexing run stopped at any point SHALL continue from where it was.

#### Scenario: Killed half way
- **WHEN** the run is killed and started again
- **THEN** it computes only the missing embeddings

### Requirement: A model change does not mix results
Embeddings SHALL be used only with the model version that made them.

#### Scenario: A new model
- **WHEN** the model version changes
- **THEN** old embeddings are ignored until recomputed
