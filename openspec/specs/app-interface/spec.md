# app-interface Specification

## Purpose

The routes a client that is not shipped with the server may rely on, and how such a client learns what changed while it was away.

## Requirements

### Requirement: An older client keeps working
Within one interface version the server SHALL only add routes, fields, parameters and kinds of change, and SHALL NOT change the meaning of an existing one. A server SHALL answer its current version and the one before it.

#### Scenario: A client from an earlier release
- **WHEN** a client written against an earlier release of the same version lists a timeline, reads an asset and opens its thumbnail and original
- **THEN** every field it knew is there with the meaning it had

### Requirement: A client can tell whether it is compatible before logging in
The server SHALL state the interface versions it supports, its page limits and its features on a route that needs no session, and SHALL NOT name a library, an account or the software's version there.

#### Scenario: A client newer than the server
- **WHEN** a client that needs a version the server lacks asks what is supported
- **THEN** the answer lets it say which side must be upgraded

#### Scenario: Asked without logging in
- **WHEN** accounts exist and the route is requested with no session
- **THEN** it answers 200 and names no library and no account

### Requirement: Version 1 answers can grow
Every JSON answer of a version 1 route SHALL be an object, SHALL leave out what is unknown instead of answering `null`, and a paged one SHALL say with `more` whether there is more now and with `next` what to ask for it with.

#### Scenario: Nobody is logged in
- **WHEN** the session is asked for without one
- **THEN** the answer has no `account`

#### Scenario: The last page of a timeline
- **WHEN** a client reads the last page
- **THEN** `more` is false

### Requirement: A client knows what it may do in a library
The list of libraries SHALL say for each what the one who asks may do there, and whether an upload would be taken.

#### Scenario: An external library
- **WHEN** an administrator lists the libraries and one of them is external
- **THEN** it says their level, and that uploads are not taken

#### Scenario: A reader
- **WHEN** a member with a reader grant lists the libraries
- **THEN** the library says `reader`, and that uploads are not taken

#### Scenario: A device token
- **WHEN** a device asks who is logged in, with its token
- **THEN** the answer names the token's account

### Requirement: One asset can be read in full
For an asset a client may read, the server SHALL answer what the index holds about it: when and where it was taken, its size, camera, text, favourite and trash state, tags, albums, and its files with their content hashes. It SHALL NOT answer where a file is stored.

#### Scenario: An asset in the trash
- **WHEN** a trashed asset is asked for
- **THEN** it is answered with the time it was trashed

#### Scenario: An asset that was merged into another
- **WHEN** the id of a merged asset is asked for
- **THEN** the asset it was merged into is answered

#### Scenario: An asset of a library that is not granted
- **WHEN** a member asks for an asset of a library they have no grant on
- **THEN** the answer is 404, the same as for an asset that does not exist

### Requirement: A client can ask what changed
For a library it may read, a client SHALL be able to get every asset and album that changed after a position it names, as each is now or as gone, with a position to continue from. This SHALL include what was imported, uploaded, scanned, re-extracted, decided and purged.

#### Scenario: A week offline
- **WHEN** a client asks for changes after the position it stored a week ago and applies them
- **THEN** it has the same view as a client that reads the whole library now

#### Scenario: A photo imported from a watched folder
- **WHEN** a file is imported from a watched folder and no one decided anything about it
- **THEN** it appears among the changes

#### Scenario: A purged asset
- **WHEN** an asset is purged after the position
- **THEN** the changes say it is gone

#### Scenario: Something changes while a client is paging
- **WHEN** an asset changes between two pages of an answer
- **THEN** the client ends with the asset's latest state

#### Scenario: A library that is not granted
- **WHEN** a member asks for the changes of a library they have no grant on
- **THEN** the answer is 404 whatever position is named

### Requirement: The whole library and its changes are one sequence
Asked without a position, the server SHALL list the whole library and end with a position from which nothing is missed.

#### Scenario: A first read during an import
- **WHEN** a client reads a library from the start while files are being imported, then asks for changes
- **THEN** it has every asset

### Requirement: A position survives a restart
A position SHALL stay valid when the server stops, also when it is killed, and starts again on the same index.

#### Scenario: The server is restarted
- **WHEN** a client asks for changes after a position given before the server was restarted
- **THEN** it gets what changed, not the whole library

### Requirement: A position that cannot be continued is refused
The server SHALL answer 410 to a position it cannot continue from, and SHALL NOT answer it with changes that leave anything out.

#### Scenario: The index was rebuilt
- **WHEN** a client names a position given before the index was rebuilt, or before two assets were merged
- **THEN** the answer is 410 and the client reads the library from the start

#### Scenario: An older index was put back
- **WHEN** the index is replaced by an earlier copy of itself and a client names a position given after that copy was made
- **THEN** the answer is 410, also after the library has changed further

#### Scenario: Thumbnails are made differently
- **WHEN** a client names a position given before a decoder appeared or the way thumbnails are made changed
- **THEN** the answer is 410

#### Scenario: Not a position
- **WHEN** the text given is not a position
- **THEN** the answer is 400

### Requirement: What has a version 1 address has no other
A route with a version 1 address SHALL NOT also be answered at an unversioned one. Setting up, accounts, the password, time zones and watched folders have unversioned addresses only and are outside the promise of version 1.

#### Scenario: An old address
- **WHEN** the timeline, the session, the libraries, the devices or the operations are asked for at their old address, with a session, a device token or neither
- **THEN** the answer is 404 and nothing is recorded
