# viewer-page Specification

## Purpose

What the web page does when a person opens one asset from the timeline: what they see, what they can play, and how they get at the file itself.

## Requirements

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

### Requirement: The page's security policy allows only its own media
The content security policy SHALL allow media from the server itself and from nowhere else, and SHALL keep forbidding inline script and style.

#### Scenario: The policy header
- **WHEN** any page or API answer is fetched
- **THEN** its policy names the server itself as the only media source and has no `unsafe-inline`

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

### Requirement: The page asks who is there before showing anything
While no account exists the page SHALL show the timeline as before and offer to set up accounts; when accounts exist and there is no session it SHALL show the login form and request no library; an answer of 401 to any of its requests SHALL return it to the login form.

#### Scenario: Opening the page without a session
- **WHEN** the page is opened on a server with accounts and no session
- **THEN** the login form is shown and no library is requested

#### Scenario: A server without accounts
- **WHEN** the page is opened on a server with no account
- **THEN** the timeline is shown, with a control that opens the first-administrator form

#### Scenario: The session ends while the page is open
- **WHEN** a request of the page is answered 401
- **THEN** the login form is shown

### Requirement: A person can change their password and log out
The page SHALL show who is logged in and offer to change that account's password and to log out.

#### Scenario: Logging out
- **WHEN** "Log out" is chosen
- **THEN** the session is ended on the server and the login form is shown

### Requirement: Administrators manage accounts on the page
For an administrator the page SHALL offer an "Accounts" view listing every account with its role and state, a form to add an account, and for each account its level on each library; a member SHALL NOT be offered it.

#### Scenario: A grant given on the page
- **WHEN** an administrator sets a member's level on a library to reader and that member logs in
- **THEN** the member sees that library and cannot change it
