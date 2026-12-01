# web-app Specification

## Purpose

How the page a person opens is built, carried in the binary and addressed, and what it must keep doing.

## Requirements

### Requirement: Running fotela needs nothing but fotela
The page SHALL be served from the executable itself. Running it SHALL need no Node, no other server and no file beside the executable.

#### Scenario: The executable alone
- **WHEN** an executable built with the front end is copied to a machine without Node and `serve` is started
- **THEN** the page opens and works

### Requirement: The Rust build works without the front end, and says so
Building without the front end's output SHALL succeed and embed a page that says the front end was not built. When the build is told to require it, its absence SHALL be an error.

#### Scenario: No Node on the machine
- **WHEN** the workspace is built with no front-end output
- **THEN** the build succeeds, and `/` answers with the page that says it was not built

#### Scenario: A release
- **WHEN** the same is built with the front end required
- **THEN** the build fails and says what is missing

### Requirement: A missing page cannot pass for a tested one
Where an environment is said to have the front end, the page's tests SHALL fail when it is not there; elsewhere they SHALL report that they tested nothing.

#### Scenario: Promised and missing
- **WHEN** the tests run with the front end promised and the stand-in embedded
- **THEN** they fail

### Requirement: The page loads only from its own server, under an unchanged policy
The page SHALL fetch nothing from another host, and SHALL run under a security policy that allows no inline script or style.

#### Scenario: A walk through the page
- **WHEN** every screen of the production build is opened
- **THEN** no request goes to another host and the browser reports no policy violation

### Requirement: Every address is declared
Every address the page answers SHALL be in the route table. A path that is not SHALL be answered 404, and an unknown path under `/api/` SHALL NOT be answered with the page.

#### Scenario: Reloading deep in the page
- **WHEN** the address of a photo is opened directly
- **THEN** the page opens and shows it, or the login form when there is no session

#### Scenario: An unknown route
- **WHEN** `/api/v1/nothing` is requested
- **THEN** it is answered 404 and not with the page

### Requirement: The document tells a stranger nothing
What is answered without a session SHALL name no library, account or asset.

#### Scenario: A deep address without a session
- **WHEN** accounts exist and an address naming a library and a photo is requested with no session
- **THEN** the answer is the same bytes as for `/`, whether or not they exist

### Requirement: A new version is picked up by reloading
The document SHALL be revalidated on every load, and an asset SHALL keep its address only as long as its content is the same.

#### Scenario: After an upgrade
- **WHEN** the server is replaced by one with another front end and the page is reloaded
- **THEN** the new page runs, with no old file mixed in

### Requirement: The page shows only what works
A control SHALL be on the page only when what it does is there.

#### Scenario: Before albums exist
- **WHEN** the page is opened on a server without albums in its interface
- **THEN** there is no Albums entry

### Requirement: The page re-reads when it is looked at again
When the page gets the focus back it SHALL show what the server now has, without losing the place.

#### Scenario: Photos arrived meanwhile
- **WHEN** photos are imported while the page is in the background and a person returns to it
- **THEN** they are in the timeline, and the place in it is kept

### Requirement: The page can be used at any width, with either theme, from the keyboard
Every screen SHALL be usable at 375 px, between phone and desktop widths, and at desktop width; in light and in dark; and without a pointer, with a visible focus.

#### Scenario: A tablet
- **WHEN** the page is 820 px wide
- **THEN** the sidebar is a rail of icons, each with a name a screen reader says, and the photos start at the top

#### Scenario: Typing on a phone
- **WHEN** a field is focused on a phone
- **THEN** its text is at least 16 px, so that iOS does not zoom the page in and leave it zoomed

### Requirement: A language can be added without touching the screens
Every string a person reads SHALL come from one catalogue, and dates and numbers SHALL be written as the catalogue's language writes them. Adding a language SHALL need no change to a screen.

#### Scenario: A string outside the catalogue
- **WHEN** a screen has a string that is not in the catalogue
- **THEN** the checks fail

#### Scenario: A made-up language
- **WHEN** the page runs with a made-up language whose strings are longer and whose dates are written differently
- **THEN** every string and date on every screen is in it, and nothing is cut off or overlaps
