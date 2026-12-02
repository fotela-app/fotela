# Spec Delta

## ADDED Requirements

### Requirement: A batch changes what is still there and names the rest
The server SHALL take, on `POST /api/v1/libraries/{slug}/batch`, one of `tag.add`, `tag.remove`, `favorite.set`, `album.add`, `album.remove`, `asset.trash` or `asset.restore` on 1 to 1,000 assets; it SHALL leave out the assets the library no longer has, record the operation on the rest as one record with the given `op_id`, and answer the left-out assets in `left_out`. It SHALL record nothing when none is left.

#### Scenario: One asset purged meanwhile
- **WHEN** a batch of 1,000 assets is sent and one of them was purged after the page read it
- **THEN** one record holds the other 999 and the answer names the purged one in `left_out`

#### Scenario: Nothing left
- **WHEN** every asset of a batch is gone
- **THEN** nothing is recorded, the answer has no `seq`, and `left_out` names them all

#### Scenario: Not a list operation
- **WHEN** a batch names `field.set`, `album.create`, `asset.purge` or an unknown operation, or has no asset, or more than 1,000
- **THEN** the answer is 400 and nothing is recorded

#### Scenario: The album is gone
- **WHEN** `album.add` names an album the library does not have
- **THEN** the answer is 400 and nothing is recorded

#### Scenario: The operations route is unchanged
- **WHEN** the same list operation with one missing asset is sent to `/ops`
- **THEN** the answer is 400 and nothing is recorded, as before

### Requirement: A batch is recorded once however often it is sent
A batch sent again with an `op_id` the library has recorded SHALL record nothing and SHALL answer the first record's `seq` with `duplicate` true.

#### Scenario: A retry after a lost answer
- **WHEN** 5,000 assets are tagged in five chunks and the answer to the third is lost, so the page sends it again
- **THEN** the journal holds five records for the batch, and every asset carries the tag once

### Requirement: A batch goes through the writer like any operation
A batch SHALL be checked and recorded on the writer thread through the same group commit as `/ops`, under the same rules for who may send it and from where, and a failure to record SHALL stop the server as on `/ops`.

#### Scenario: Others keep being answered
- **WHEN** a 5,000-asset batch is being sent
- **THEN** thumbnail and timeline requests sent meanwhile are answered, and `/ops` requests are recorded between its chunks

#### Scenario: A reader cannot batch
- **WHEN** an account that may only read the library sends a batch
- **THEN** the answer is 403 and nothing is recorded
