# remote-access Specification

## Purpose

Reaching a fotela server from another device, and proving who is asking without a browser session.

## Requirements

### Requirement: The server answers only by the names it was given
`serve --listen` SHALL answer a request only when its `Host` is a loopback name or the host of an origin named with `--origin`, and SHALL take a browser's change only from one of those origins.

#### Scenario: A named origin
- **WHEN** `serve --listen 0.0.0.0:8470 --origin https://photos.example` runs and a request arrives with `Host: photos.example`
- **THEN** it is answered

#### Scenario: A name that was not given
- **WHEN** a request arrives with a `Host` that is neither a loopback name nor the host of a named origin
- **THEN** the answer is 403

#### Scenario: Without the flag
- **WHEN** `serve` runs without `--listen`
- **THEN** it listens on 127.0.0.1 only and behaves as before this change

### Requirement: Being reachable from elsewhere requires accounts and a name
`serve` SHALL refuse to start while no account exists, or with `--no-login`, when it listens on a non-loopback address or is given an origin whose host is not a loopback name; and SHALL refuse a non-loopback address without an `--origin`.

#### Scenario: A proxy on the same machine
- **WHEN** `serve --listen 127.0.0.1:8470 --origin https://photos.example` runs on a data directory with no account, or with `--no-login`
- **THEN** it exits with code 2

#### Scenario: A fresh data directory
- **WHEN** `serve --listen 0.0.0.0:8470 --origin http://nas.local:8470` runs on a data directory with no account
- **THEN** it exits with code 2 and says an account is needed first

#### Scenario: Login switched off
- **WHEN** `serve --listen 0.0.0.0:8470 --origin http://nas.local:8470 --no-login` runs
- **THEN** it exits with code 2

#### Scenario: No origin
- **WHEN** `serve --listen 0.0.0.0:8470` runs with accounts and no `--origin`
- **THEN** it exits with code 2

### Requirement: The session cookie is secure on an https origin
The session cookie SHALL carry `Secure` when the login came from an https origin and SHALL NOT when it came from an http origin.

#### Scenario: Behind a proxy with a certificate
- **WHEN** a person logs in with `Origin: https://photos.example`
- **THEN** the cookie that is set has `Secure`

#### Scenario: On this computer
- **WHEN** a person logs in with `Origin: http://127.0.0.1:8470`
- **THEN** the cookie that is set has no `Secure`

### Requirement: A device logs in once with the password
A request with a login name, its password and a device name SHALL be answered with a token that identifies that account, and SHALL be slowed and refused exactly as a browser login is.

#### Scenario: An app logs in
- **WHEN** a request without an `Origin` posts a right login name and password and the name "Anna's iPhone" to the device route
- **THEN** the answer is 201 with a token, and a request carrying that token is answered as that account

#### Scenario: A wrong password
- **WHEN** the password is wrong, the login name unknown or the account disabled
- **THEN** the answer is the same 401 in all three cases and no device is added

#### Scenario: Guessing
- **WHEN** wrong passwords keep arriving for one login name from one address on the device route
- **THEN** they are delayed and then refused as on the browser's login route, and the two routes share one count

#### Scenario: Another site's page
- **WHEN** a request to the device route carries an `Origin` that is not the server's own
- **THEN** the answer is 403

#### Scenario: The password changes while a device logs in
- **WHEN** an account's password is changed, or the account disabled, after a device's password was checked and before its token is stored
- **THEN** the answer is 401 and no device is added

#### Scenario: Too many devices
- **WHEN** an account with 50 devices logs in a 51st
- **THEN** it is refused and the 50 remain

### Requirement: A device stays logged in until it should not be
A device token SHALL identify its account after the server restarts, until it is revoked, its account is disabled, or its account's password changes; it SHALL NOT expire with time.

#### Scenario: The server restarts
- **WHEN** a request carries a token issued before a restart
- **THEN** it is answered as that account

#### Scenario: A lost phone
- **WHEN** one device is revoked
- **THEN** its token gets 401, and the account's other devices, its sessions and its password are unaffected

#### Scenario: The password changes
- **WHEN** a person changes their password, or an administrator resets it
- **THEN** every token of that account gets 401 from the next request on

#### Scenario: The account is disabled
- **WHEN** an administrator disables an account
- **THEN** every token of that account gets 401 and the document holds none of its devices

### Requirement: A token does what its account may and no more
A request carrying a device token SHALL be decided by the same route table and the same grants as a session of that account.

#### Scenario: A member's token
- **WHEN** a member's token asks for a library the member has no grant on
- **THEN** the answer is the 404 a session of that member gets

#### Scenario: A device writes
- **WHEN** a writer's token posts an operation without an `Origin` or `X-Fotela-Request`
- **THEN** it is recorded with actor `user:<account_id>`

#### Scenario: A token that is not one
- **WHEN** a request carries `Authorization: Bearer` with something that is not a known token, also while the server runs with `--no-login`
- **THEN** the answer is 401

#### Scenario: A proxy's own password
- **WHEN** a browser request carries the session cookie and `Authorization: Basic`
- **THEN** it is answered as that session, held to the own-page check

### Requirement: A browser cannot use the device path
A request that carries both a session cookie and a `Bearer` token SHALL be refused, and a request without a `Bearer` token SHALL be held to the own-page check as before.

#### Scenario: Both at once
- **WHEN** a request carries the session cookie and `Authorization: Bearer`
- **THEN** the answer is 400 and nothing is done

#### Scenario: A cookie alone from another site
- **WHEN** a page on another origin posts with the browser's cookie and no token
- **THEN** the answer is 403

### Requirement: Tokens are stored only as hashes
The data directory, the server's output and every response other than the one that issues it SHALL contain no device token in clear.

#### Scenario: After issuing and using a token
- **WHEN** a token is issued, used, listed and revoked
- **THEN** searching every file of the data directory and all of the server's output for it finds nothing

### Requirement: A person sees and revokes their devices
The page and the command line SHALL list an account's devices by name and creation time and SHALL revoke one; a person SHALL NOT see or revoke another account's device over HTTP.

#### Scenario: The list on the page
- **WHEN** a person with two devices opens "Devices"
- **THEN** both are listed by name, and "Revoke" on one removes it from the list and ends its token

#### Scenario: Someone else's device
- **WHEN** a person asks to revoke a device of another account
- **THEN** the answer is 404 and the device remains

#### Scenario: From the command line
- **WHEN** `fotela device revoke <device_id>` runs while no server runs
- **THEN** the device is gone from `fotela device list` and its token gets 401 after the server starts

### Requirement: A forwarded address is believed only from a named proxy
The login throttle SHALL use the forwarded client address only when the connection comes from an address named with `--trust-proxy`.

#### Scenario: Through the proxy
- **WHEN** two clients behind a trusted proxy fail to log in as the same name
- **THEN** each is counted on its own

#### Scenario: A forged header
- **WHEN** a client that is not a trusted proxy sends `X-Forwarded-For`
- **THEN** it is counted by its own address

### Requirement: Waiting logins are bounded
The server SHALL refuse a login when too many are already waiting to be checked, without counting it as an attempt.

#### Scenario: A flood of logins
- **WHEN** more logins arrive at once than may wait
- **THEN** the ones over the bound are answered 503 with `Retry-After`, and the server's memory does not grow with their number
