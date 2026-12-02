# Spec Delta

## ADDED Requirements

### Requirement: A client can list the months of a library
The server SHALL answer, for a library, every month of the local capture date that has dated assets not in the trash, newest first, each with the number of those assets, without the client reading any item.

#### Scenario: Counts agree with the items
- **WHEN** a client lists the months of a library and then reads every page of each month
- **THEN** each month gives exactly as many items as its count, and together they are the library's dated assets not in the trash, each once

#### Scenario: Two zones at a month's end
- **WHEN** a photo of 31 October 23:30 at -04:00 and one of 1 November 00:10 at +09:00 are in a library
- **THEN** the first is counted in October and the second in November, though the second was taken earlier

### Requirement: A client can read one month
The server SHALL answer the items of one month, newest local time first, in pages a client continues with `next`, and SHALL refuse a month that is not of the form `YYYY-MM`.

#### Scenario: A month in pages
- **WHEN** a month of 1,200 assets is read 500 at a time
- **THEN** three pages give every asset of that month once, in order, and the last says `more` is false

#### Scenario: A month with nothing
- **WHEN** a well-formed month without assets is asked for
- **THEN** the answer is an empty page

#### Scenario: Not a month
- **WHEN** `2024-13` or `last` is asked for
- **THEN** the answer is 400

### Requirement: An item says the proportions it is shown at
Every timeline item SHALL carry `aspect`, its width divided by its height once turned upright, when the size of the picture is known, and SHALL leave it out otherwise.

#### Scenario: A JPEG stored sideways
- **WHEN** a JPEG stored 400 × 200 with orientation 6 is listed
- **THEN** its `aspect` is 0.5

#### Scenario: A video recorded upright on a phone
- **WHEN** a video stored 96 × 64 with a display matrix turning it a quarter is listed
- **THEN** its `aspect` is 0.6667, which is the shape of its thumbnail

#### Scenario: No size known
- **WHEN** an asset has no recorded width and height
- **THEN** its item has no `aspect`
