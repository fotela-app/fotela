# Spec Delta

## ADDED Requirements

### Requirement: A client can read the assets of an album, a tag, the favourites or the undated
The server SHALL answer, on `GET /api/v1/libraries/{slug}/assets` with exactly one of `album`, `tag`, `favorite=1` or `undated=1`, the matching assets not in the trash in pages a client continues with `next`: dated before undated, then newest first. It SHALL answer every id of the same assets at once on `GET /api/v1/libraries/{slug}/assets/ids` with the same filter.

#### Scenario: An album in pages
- **WHEN** an album of 1,200 assets, 10 of them undated, is read 500 at a time
- **THEN** three pages give each asset once, the 10 undated last, and the ids route gives the same ids in the same order

#### Scenario: A tag in any case
- **WHEN** assets tagged `Beach` are asked for as `tag=beach`
- **THEN** they are answered

#### Scenario: A trashed asset leaves its album's pages
- **WHEN** an asset of an album is moved to the trash
- **THEN** neither route answers it for that album, and restoring it brings it back

#### Scenario: No album, no filter, two filters
- **WHEN** an album the library does not have is asked for
- **THEN** the answer is 404
- **WHEN** no filter or two filters are given
- **THEN** the answer is 400

### Requirement: A client can list albums and tags
The server SHALL answer the albums of a library with their title, the number of their assets not in the trash and, when there is one, a cover (the first of those assets in collection order); and the tags carried by at least one asset not in the trash, with that number.

#### Scenario: A new album
- **WHEN** an album is created and 20 assets are added to it
- **THEN** the albums list gives it with count 20 and the newest of them as cover

#### Scenario: An empty album
- **WHEN** an album has no asset, or only trashed ones
- **THEN** it is listed with count 0 and no cover

#### Scenario: A tag nobody carries
- **WHEN** the last asset carrying a tag loses it
- **THEN** the tag is no longer listed

### Requirement: An item says whether it is a favourite
Every item of the timeline, a month, the trash, a collection and an album cover SHALL carry `favorite: true` when the asset is a favourite, and leave it out otherwise.

#### Scenario: Favourite and back
- **WHEN** an asset is made a favourite and then not
- **THEN** its timeline item has `favorite: true` after the first and no `favorite` after the second
