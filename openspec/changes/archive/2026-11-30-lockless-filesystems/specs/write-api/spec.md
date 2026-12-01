# Spec Delta

## MODIFIED Requirements

### Requirement: A running server is the only process using the data directory
While `serve` runs, every other command that opens the data directory, `verify` and `status` included, SHALL exit with an "in use" message that says a running `fotela serve` holds the directory. On a data directory in lease mode, where the server may be on another machine, the refusal SHALL come within one heartbeat interval, and the message SHALL name the holder's host, process and start time.

#### Scenario: verify beside a server
- **WHEN** `fotela verify` runs while `serve` is running on the same data directory
- **THEN** it exits with status 2 and the message names `fotela serve`

#### Scenario: verify beside a server on another machine
- **WHEN** `fotela verify` runs on one machine while `serve` holds the lease of the same NFS data directory from another
- **THEN** within one heartbeat interval it exits with status 2, and the message names `fotela serve` and the server's host, process and start time
