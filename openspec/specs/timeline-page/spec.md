# timeline-page Specification

## Purpose

How the page shows a whole library as one scrollable timeline.

## Requirements

### Requirement: A large library scrolls without growing the page
The number of tiles in the document SHALL stay bounded however far a person scrolls.

#### Scenario: To the bottom of 100,000
- **WHEN** the page is scrolled to the oldest month of a 100,000-asset library
- **THEN** the document holds no more than a few screens of tiles

### Requirement: Any month can be reached directly
Choosing a month in the scrubber SHALL show that month's assets without fetching the items of the months skipped.

#### Scenario: Jump ten years back
- **WHEN** a month ten years back is chosen
- **THEN** its tiles appear, and no items of the months between were requested

### Requirement: A month is the month of the date shown
Every dated asset SHALL be in exactly one month, the month of its local capture date, whatever zone it was taken in, and the count of a month SHALL be the number of its assets.

#### Scenario: Two zones at a month's end
- **WHEN** a photo of 31 October, 23:30 in New York and one of 1 November, 00:10 in Tokyo are in a library
- **THEN** the first is in October and the second in November, though the second was taken earlier

### Requirement: What is on screen does not move by itself
Loading a month, or finding that a month not shown has another height than estimated, SHALL not move the tiles on screen.

#### Scenario: A month above turns out taller
- **WHEN** a person scrolls up into a month whose height had been estimated
- **THEN** the tiles already on screen stay where they were when it loads

### Requirement: Coming back returns to the same place
Opening an asset and closing it, going back, or reloading SHALL show the same assets at the same position.

#### Scenario: Close the viewer
- **WHEN** an asset deep in the timeline is opened and closed
- **THEN** the grid is where it was

#### Scenario: Reload
- **WHEN** the page is reloaded deep in the timeline
- **THEN** the same month is shown

### Requirement: Tiles keep their pictures' proportions
Tiles SHALL be laid out in justified rows under the day they were taken, each with the proportions its picture has when shown upright when those are known and a square otherwise, and the layout SHALL not move when thumbnails arrive.

#### Scenario: A photo taken upright
- **WHEN** a JPEG stored sideways with an orientation is in the timeline
- **THEN** its tile is taller than wide

#### Scenario: A video filmed upright
- **WHEN** a phone video stored sideways with a display matrix is in the timeline
- **THEN** its tile is taller than wide, as its thumbnail is

#### Scenario: An asset of unknown size
- **WHEN** an asset has no recorded size
- **THEN** its tile is a square

#### Scenario: Thumbnails arrive late
- **WHEN** thumbnails load after the tiles are laid out
- **THEN** no tile changes position

### Requirement: The page stays usable on a phone
On a phone-sized viewport every control SHALL be reachable by touch and the grid SHALL scroll without dropped rows.

#### Scenario: 375 px wide
- **WHEN** the page is used at 375 px width with touch
- **THEN** the scrubber, the viewer and back work

### Requirement: The timeline can be used from the keyboard
Every asset and every month SHALL be reachable and openable without a pointer, with a visible focus, and focus SHALL return to the asset when the viewer closes.

#### Scenario: Open and close
- **WHEN** an asset is opened with the keyboard and the viewer is closed
- **THEN** the focus is on that asset's tile

### Requirement: The timeline loads nothing from elsewhere
The page SHALL fetch only from the server it came from, and SHALL run under the server's security policy without inline script or style.

#### Scenario: The production build
- **WHEN** the built page is opened and scrolled
- **THEN** no request goes to another host and the browser reports no policy violation

### Requirement: A day is in one piece
The assets of one local day SHALL be together under one heading, whatever zones they were taken in.

#### Scenario: A day with two zones
- **WHEN** photos of one local day were taken in two zones
- **THEN** they are under one heading for that day

### Requirement: Undated assets are shown the same way, without dates
The undated timeline SHALL use the same tiles and rows, in its own order, with no day headings and no scrubber.

#### Scenario: Scans without dates
- **WHEN** the undated timeline of a library is opened
- **THEN** its assets are in justified rows and nothing claims a date for them

### Requirement: The viewer steps through the whole timeline
Next and previous SHALL follow the order of the timeline across days and months, whether or not those are loaded.

#### Scenario: The last photo of a month
- **WHEN** the oldest photo of a month is open and next is used
- **THEN** the newest photo of the next older month that has any is shown
