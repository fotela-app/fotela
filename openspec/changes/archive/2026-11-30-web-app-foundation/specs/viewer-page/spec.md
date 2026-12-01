## MODIFIED Requirements

### Requirement: Every asset offers its original
The viewer SHALL show, for every asset, a link that opens or saves the original file. For pictures the viewer SHALL keep showing the thumbnail, not the original, except that a GIF SHALL be shown as its original, which moves. When the original of a GIF cannot be loaded, or the person asked for less motion, the viewer SHALL show its thumbnail.

#### Scenario: A HEIC photo
- **WHEN** a HEIC asset is open
- **THEN** the picture shown is its 1440 thumbnail and the link leads to the stored HEIC file

#### Scenario: A GIF
- **WHEN** a GIF is open
- **THEN** the original is shown and moves

#### Scenario: A GIF and a person who wants less motion
- **WHEN** a GIF is open in a browser set to reduce motion, or its original fails to load
- **THEN** its thumbnail is shown

#### Scenario: An asset with no thumbnail
- **WHEN** an asset that shows a placeholder is open
- **THEN** the link to its original is there
