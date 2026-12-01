# Spec Delta

## MODIFIED Requirements

### Requirement: An operation sent to the server is recorded exactly as the command line would record it
A valid operation posted to the write route SHALL be appended to the library's journal and applied to the index through the same submission code the command line uses, and the index after it SHALL equal an index rebuilt from the truth files. The record's actor SHALL be `user:` followed by the account's id when the request carries a session, and `web` when it carries none.

#### Scenario: A favourite set through the route
- **WHEN** `favorite.set` true is posted for an asset
- **THEN** the journal has one more record, and `fotela rebuild` produces the same rows as the live index

#### Scenario: A favourite set by a logged-in person
- **WHEN** `favorite.set` is posted with a session
- **THEN** the record's actor is `user:` followed by that account's id
