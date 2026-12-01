# Spec Delta

## Purpose

What the web page does when a person opens one asset from the timeline: what they see, what they can play, and how they get at the file itself.

## ADDED Requirements

### Requirement: A video opens in a player
Opening a video asset SHALL show a player with controls whose source is the asset's original, showing the asset's larger thumbnail as its still frame when there is one. Playback SHALL start only when the person asks for it.

#### Scenario: A video the browser can play
- **WHEN** a video asset is opened and play is pressed
- **THEN** the video plays, and moving the position in the timeline of the player continues from there without the whole file having been fetched

#### Scenario: Before play is pressed
- **WHEN** a video asset is opened
- **THEN** the still frame is shown and the whole file is not fetched

### Requirement: A video the browser cannot play says so
fotela does not convert video. When the browser reports that it cannot play the original, the page SHALL show the still frame (or the placeholder when there is none), a sentence saying this browser cannot play it, and a link to the original.

#### Scenario: A codec the browser lacks
- **WHEN** a video is opened in a browser that cannot decode it
- **THEN** the player is replaced by the still frame, the sentence and the link, and no error is left in the console by the page's own code

### Requirement: Leaving a video stops it
Stepping to another asset or closing the viewer SHALL stop playback and stop fetching the video.

#### Scenario: Stepping away while playing
- **WHEN** the next asset is shown while a video is playing
- **THEN** no sound continues and the request for the video is ended

### Requirement: Every asset offers its original
The viewer SHALL show, for every asset, a link that opens or saves the original file. For pictures the viewer SHALL keep showing the thumbnail, not the original.

#### Scenario: A HEIC photo
- **WHEN** a HEIC asset is open
- **THEN** the picture shown is its 1440 thumbnail and the link leads to the stored HEIC file

#### Scenario: An asset with no thumbnail
- **WHEN** an asset that shows a placeholder is open
- **THEN** the link to its original is there

### Requirement: The page's security policy allows only its own media
The content security policy SHALL allow media from the server itself and from nowhere else, and SHALL keep forbidding inline script and style.

#### Scenario: The policy header
- **WHEN** any page or API answer is fetched
- **THEN** its policy names the server itself as the only media source and has no `unsafe-inline`
