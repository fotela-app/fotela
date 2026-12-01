# write-api Specification

## Purpose

How a running server records what a person decides, as journal operations.

## Requirements

### Requirement: An operation sent to the server is recorded exactly as the command line would record it
A valid operation posted to the write route SHALL be appended to the library's journal and applied to the index through the same submission code the command line uses, and the index after it SHALL equal an index rebuilt from the truth files. The record's actor SHALL be `user:` followed by the account's id when the request carries a session, and `web` when it carries none.

#### Scenario: A favourite set through the route
- **WHEN** `favorite.set` true is posted for an asset
- **THEN** the journal has one more record, and `fotela rebuild` produces the same rows as the live index

#### Scenario: A favourite set by a logged-in person
- **WHEN** `favorite.set` is posted with a session
- **THEN** the record's actor is `user:` followed by that account's id

### Requirement: An operation is answered only after it is durable
The server SHALL NOT answer a write request with success before the record has been flushed to disk.

#### Scenario: The process is killed right after the append
- **WHEN** the server is killed after a record is appended and before it is applied to the index
- **THEN** the record is in the journal and applied on the next start

### Requirement: Repeating a request does not repeat the operation
A write request carrying an `op_id` recorded for that library within the last 100,000 records, or carried by another request being recorded at the same moment, SHALL be answered with the original record's `seq` and SHALL NOT append a second record.

#### Scenario: A retried request
- **WHEN** the same request is sent twice
- **THEN** the journal has one record for it and both answers name the same `seq`

#### Scenario: The same request twice at once
- **WHEN** two requests with the same `op_id` are recorded in one flush
- **THEN** the journal has one record for them

### Requirement: Concurrent writes share flushes and keep their order
Operations that arrive while a flush is in progress SHALL be flushed together by the next one, each validated as if those before it had already been applied, and their `seq` order SHALL be the order in which they are applied to the index. A lone operation SHALL NOT wait for others.

#### Scenario: A hundred operations queued behind one flush
- **WHEN** 100 operations are waiting when the writer becomes free
- **THEN** 100 records are appended with consecutive `seq` in one flush, and the live index equals a rebuilt one

#### Scenario: An album and its first asset together
- **WHEN** `album.create` and an `album.add` to that album are recorded in one flush, in that order
- **THEN** both are recorded and the album holds the asset

#### Scenario: One refused among several
- **WHEN** one operation of a group names an asset that does not exist
- **THEN** it is refused and takes no `seq`, and the others are recorded

### Requirement: Another site cannot write
A request that is not GET or HEAD and carries no device token SHALL be refused with 403 and nothing recorded when its `Origin` is not one of the server's own or it lacks the `X-Fotela-Request` header. A request carrying a valid device token and no session cookie SHALL NOT need either.

#### Scenario: A form on another page
- **WHEN** a page on another origin posts to the write route
- **THEN** the answer is 403 and the journal is unchanged

#### Scenario: No custom header
- **WHEN** a request with the server's own `Origin` but without `X-Fotela-Request` posts to the write route
- **THEN** the answer is 403 and the journal is unchanged

#### Scenario: A device
- **WHEN** a request with a writer's device token, no cookie, no `Origin` and no `X-Fotela-Request` posts to the write route
- **THEN** the operation is recorded

### Requirement: What is not an operation is refused
A request naming an unknown operation, an unknown library or asset, or carrying a malformed value or `op_id`, SHALL be refused with a 4xx answer and nothing recorded.

#### Scenario: An unknown field
- **WHEN** `field.set` names a field that is not one of the four
- **THEN** the answer is 400 and the journal is unchanged

#### Scenario: An unknown operation name
- **WHEN** an operation name the protocol does not know is posted
- **THEN** the answer is 400 and the journal is unchanged

### Requirement: Nothing is destroyed through the route
The write route SHALL refuse `asset.purge`.

#### Scenario: A purge is posted
- **WHEN** `asset.purge` is posted for an asset in the trash
- **THEN** the answer is 400, the journal is unchanged and the asset's files are still there

### Requirement: A running server is the only process using the data directory
While `serve` runs, every other command that opens the data directory, `verify` and `status` included, SHALL exit with an "in use" message that says a running `fotela serve` holds the directory. On a data directory in lease mode, where the server may be on another machine, the refusal SHALL come within one heartbeat interval, and the message SHALL name the holder's host, process and start time.

#### Scenario: verify beside a server
- **WHEN** `fotela verify` runs while `serve` is running on the same data directory
- **THEN** it exits with status 2 and the message names `fotela serve`

#### Scenario: verify beside a server on another machine
- **WHEN** `fotela verify` runs on one machine while `serve` holds the lease of the same NFS data directory from another
- **THEN** within one heartbeat interval it exits with status 2, and the message names `fotela serve` and the server's host, process and start time

### Requirement: The server repairs at start what any writer repairs
`serve` SHALL run the same recovery at start as every writing command, and SHALL say what recovery did.

#### Scenario: The index is missing
- **WHEN** `db/` is removed and `serve` is started
- **THEN** the index is rebuilt, the start-up output says so, and the timeline is served

### Requirement: The server stops when it can no longer record
If writing the journal or committing the index fails after an operation was accepted for recording, the server SHALL answer the waiting requests with an error, SHALL accept no further operation, and SHALL exit with status 1.

#### Scenario: The journal cannot be written
- **WHEN** an append to the journal fails
- **THEN** the request is answered with a 5xx error and the server process exits with status 1
