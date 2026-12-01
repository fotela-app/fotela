# time-zone Specification

## Purpose

How a capture time recorded in UTC because its zone was unknown becomes a local time once a person names the zone.

## Requirements

### Requirement: A named zone turns flagged UTC times into local times
`fotela time-zone <zone> --library <slug> --apply` SHALL, for every asset tagged `time zone unknown` whose capture time has offset 0, record the local time in the IANA zone `<zone>` with that zone's offset at that instant, and SHALL remove the tag.

#### Scenario: Summer in New York
- **WHEN** a flagged asset's capture time is `2015-07-04T19:00:00` offset 0 and the zone is `America/New_York`
- **THEN** its capture time becomes `2015-07-04T15:00:00` with offset −240 and it is no longer tagged `time zone unknown`

#### Scenario: Winter in New York
- **WHEN** a flagged asset's capture time is `2015-01-10T19:00:00` offset 0 and the zone is `America/New_York`
- **THEN** its capture time becomes `2015-01-10T14:00:00` with offset −300

### Requirement: A zone can be given for a range of dates
With `--from` and `--to` (dates, inclusive, either optional) only flagged assets whose UTC capture date is within the range SHALL be converted.

#### Scenario: One summer
- **WHEN** the command runs with `--from 2015-06-01 --to 2015-08-31`
- **THEN** a flagged asset of 2015-09-02 keeps its UTC time and its tag

### Requirement: What a person changed is left alone
A flagged asset whose capture time no longer has offset 0 SHALL NOT be changed, and SHALL be reported as changed since.

#### Scenario: Set by hand
- **WHEN** a person set a flagged asset's capture time to a local time with offset 60 before the command runs
- **THEN** the command leaves that asset as it is and counts it as changed since

### Requirement: Nothing is recorded without --apply, and a wrong zone is refused
Without `--apply` the command SHALL only report. A zone name that is not in the IANA database SHALL be refused with exit code 2 before anything is done.

#### Scenario: A typo
- **WHEN** the command is given `America/NewYork`
- **THEN** it exits with code 2 naming the zone, and nothing is recorded

### Requirement: The zone data ships with fotela
The time-zone database SHALL be part of the fotela executable and SHALL NOT be read from the operating system; the command SHALL NOT open a network connection, and its report SHALL say where its zone data came from.

#### Scenario: The report
- **WHEN** the command runs
- **THEN** its report names the zone and says the zone data is the database compiled into fotela

### Requirement: A zone can be chosen in the page
The page SHALL let a person apply an IANA zone to the assets tagged `time zone unknown` in a month or a range of dates, after showing how many would be converted, with the same journal records as `fotela time-zone` over the same range (actor `time-zone`).

#### Scenario: A month converted in the page
- **WHEN** a zone is applied to one month in the page
- **THEN** those assets show local time, lose the tag, and assets of other months are unchanged

#### Scenario: Preview first
- **WHEN** a zone and a month are chosen and "Preview" is pressed
- **THEN** the page shows the number of assets that would be converted and the journal is unchanged

#### Scenario: A zone the database does not have
- **WHEN** a zone name that is not in the compiled-in database is posted
- **THEN** the answer is 400 and the journal is unchanged

### Requirement: The page shows where flagged assets are
The page SHALL list the months that have assets tagged `time zone unknown`, with a count for each, and SHALL offer the picker only when there are any.

#### Scenario: A library with no flagged assets
- **WHEN** no asset of the library is tagged `time zone unknown`
- **THEN** the page offers no time-zone picker

### Requirement: A large conversion does not flush once per record
Converting a range SHALL append its records in groups, not one flush per record, and SHALL produce the same records in the same order as before.

#### Scenario: A thousand assets
- **WHEN** a zone is applied to 1,000 flagged assets
- **THEN** 2,000 records are appended in no more than 10 flushes
