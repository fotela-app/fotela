## ADDED Requirements

### Requirement: A DNG thumbnail is toned for display
A DNG thumbnail SHALL be developed with a fixed tone (a black point, the sRGB transfer function and an S-shaped contrast curve, the same for every file), and the DNG's `BaselineExposure`, when present and between −4 and 4, SHALL be applied as an exposure change before it. The same original SHALL always give the same thumbnail.

#### Scenario: Black stays black and white stays white
- **WHEN** a DNG whose sensor values are zero in one area and at the white level in another is developed
- **THEN** the first area is within 2 of 0 and the second within 2 of 255 in every channel

#### Scenario: A file that asks for more exposure comes out brighter
- **WHEN** two DNGs that differ only in a `BaselineExposure` of 1 are developed
- **THEN** every quarter of the one with the tag is at least as bright in every channel, and brighter in at least one

#### Scenario: Thumbnails made before the tone are not served
- **WHEN** a thumbnail is requested after this change
- **THEN** it is looked up under the new thumbnail version, so one cached before is not served
