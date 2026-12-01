# Spec Delta

## ADDED Requirements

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
