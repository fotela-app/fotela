# accounts Specification

## Purpose

Who may use a fotela server, and what each person may see and change.

## Requirements

### Requirement: Without accounts the server behaves as before
While no account exists, every route SHALL answer as it did before accounts existed, without a session, and the server SHALL offer to create the first administrator.

#### Scenario: A data directory that never had an account
- **WHEN** the timeline, a thumbnail and the write route are used with no session
- **THEN** each answers as before, and operations are recorded with actor `web`

#### Scenario: The first administrator
- **WHEN** `POST /api/setup` is sent while no account exists
- **THEN** an administrator is created and the answer carries a session for it

#### Scenario: Setup after an account exists
- **WHEN** `POST /api/setup` is sent once an account exists
- **THEN** the answer is 409 and no account is created

### Requirement: Nothing is served without a session once accounts exist
Once an account exists, every route except the page's static files, the session routes, setup, the device login, the upload preflight and the statement of supported interface versions SHALL answer 401 to a request without a valid session or device token, unless the server was started with `--no-login`.

#### Scenario: A thumbnail without logging in
- **WHEN** a thumbnail URL is requested with no session
- **THEN** the answer is 401 and no decoder runs

#### Scenario: Every route is declared
- **WHEN** each route of the server is requested with no session
- **THEN** only the page's static files, `GET` and `POST` of `/api/v1/session`, `POST /api/setup`, `POST /api/v1/devices`, the upload preflight and `GET /api/v1` answer anything but 401

#### Scenario: Started with --no-login
- **WHEN** the server runs with `--no-login` and a request has no session
- **THEN** it is answered as the administrator would be, and its operations are recorded with actor `web`

### Requirement: A person sees only the libraries granted to them
A request from a member for a library the account has no grant on, or for an asset of such a library, SHALL be answered exactly as if it did not exist; an administrator SHALL have every library.

#### Scenario: Another person's private library
- **WHEN** a member asks for the timeline of a library they have no grant on
- **THEN** the answer is 404

#### Scenario: An asset of another person's library
- **WHEN** a member asks for the thumbnail or the original of an asset in a library they have no grant on, by its id or by the id of an asset merged into it
- **THEN** the answer is 404 and no decoder runs

#### Scenario: The list of libraries
- **WHEN** a member with a grant on one of two libraries asks for the libraries
- **THEN** the answer names that one only

### Requirement: A reader cannot write
A write request from an account whose grant on the library is reader SHALL be refused and nothing recorded.

#### Scenario: A reader sets a favourite
- **WHEN** a reader posts `favorite.set`
- **THEN** the answer is 403 and the journal is unchanged

#### Scenario: A writer sets a favourite
- **WHEN** a writer posts `favorite.set`
- **THEN** the record's actor is `user:` followed by the account's id

### Requirement: Only administrators manage accounts and see the machine
The account routes and `GET /api/watch` SHALL answer 403 to a member.

#### Scenario: A member lists accounts
- **WHEN** a member requests `GET /api/accounts` or `GET /api/watch`
- **THEN** the answer is 403

#### Scenario: The last administrator
- **WHEN** the only enabled administrator is disabled or made a member
- **THEN** the change is refused and the account document is unchanged

### Requirement: A session ends when it should
A session SHALL stop being valid on logout, when the server restarts, after 30 days without a request, when its account is disabled, and when its account's password is reset by an administrator; when a person changes their own password every other session of that account SHALL end.

#### Scenario: A disabled account
- **WHEN** an administrator disables an account that has a session
- **THEN** the next request with that session is answered 401

#### Scenario: Logging out
- **WHEN** `DELETE /api/v1/session` is sent and the old cookie is used again
- **THEN** the answer is 401

### Requirement: Passwords are never stored or logged
The data directory, the server's output and every response SHALL contain no password and no session token in clear; passwords SHALL be stored only as Argon2id hashes.

#### Scenario: After creating an account
- **WHEN** an account is created, logged in with, and its password changed
- **THEN** searching the data directory and the server's output for the passwords and the token finds nothing

#### Scenario: Listing accounts
- **WHEN** an administrator requests `GET /api/accounts`
- **THEN** the answer contains no password hash

### Requirement: Guessing is slowed
Repeated failed logins for a login name from an address SHALL be delayed and then refused for a period without checking the password, and an unknown login name SHALL be answered as a wrong password is.

#### Scenario: Twenty wrong passwords
- **WHEN** 20 wrong passwords are tried for one login name
- **THEN** further attempts, the right password included, are answered 429 until the lock-out ends

#### Scenario: An unknown login name
- **WHEN** a login is tried for a name no account has
- **THEN** the answer is the same 401 as for a wrong password

### Requirement: Accounts survive losing the index
Accounts and grants SHALL live only in a file under `meta/`, and SHALL be unaffected by removing or rebuilding the index.

#### Scenario: The database is deleted
- **WHEN** `db/` is removed and the server restarted
- **THEN** the same people can log in with the same grants

### Requirement: A damaged account document is not treated as no accounts
When the account document exists and cannot be read, the server SHALL refuse to start and `verify` SHALL report it.

#### Scenario: The document is truncated
- **WHEN** the account document is cut short and `serve` is started
- **THEN** it exits with an error and serves nothing

### Requirement: Accounts can be created from the command line
`fotela account create` SHALL create an account while no server runs, reading the password from standard input, and `fotela account list` SHALL list accounts without their hashes.

#### Scenario: An account made on the command line
- **WHEN** `fotela account create anna --admin` is given a password on standard input and the server is started
- **THEN** that login and password open a session
