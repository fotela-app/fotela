# Spec Delta

## ADDED Requirements

### Requirement: The video half of a Live Photo can be played
The timeline SHALL say which assets have a video half, and opening such an asset SHALL show its picture with a control that plays the video half in place, from the asset's `live_video` file. When the video ends or cannot be played the picture SHALL be shown again.

#### Scenario: A Live Photo
- **WHEN** an asset with a video half is opened and the control is used
- **THEN** the video plays where the picture was, and the picture returns when it ends

#### Scenario: A plain picture
- **WHEN** an asset with one file is opened
- **THEN** there is no such control

#### Scenario: A video the browser cannot play
- **WHEN** the video half cannot be played
- **THEN** the picture stays and the control goes away
