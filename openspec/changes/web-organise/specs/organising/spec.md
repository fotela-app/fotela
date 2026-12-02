# Spec Delta

## ADDED Requirements

### Requirement: A person can select photos in any view
A person who may write a library SHALL be able to select assets in the dated timeline, No date, an album, a tag and Favourites: one at a time, a range, a whole day, by touch and by keyboard; and, everywhere but the dated timeline, every asset of the view at once. A person who may only read SHALL see no selection.

#### Scenario: A range across months not yet loaded
- **WHEN** a photo of March is selected and a photo of the previous November is Shift-clicked, with the months between not yet loaded
- **THEN** every dated photo from the first to the second is selected once the months between are read

#### Scenario: Select all in an album
- **WHEN** Ctrl/Cmd+A is pressed in an album of 3,000 photos of which 200 are loaded
- **THEN** 3,000 are selected

#### Scenario: Not on the timeline
- **WHEN** Ctrl/Cmd+A is pressed on the dated timeline
- **THEN** nothing is selected by it

#### Scenario: A reader
- **WHEN** an account that may only read the library opens it
- **THEN** no tile has a check and no selection bar appears

### Requirement: A large batch does not stall the page or the server
A change to a selection of any size SHALL be sent in chunks of at most 1,000 assets, one after another, with its progress shown, while the page and the server keep answering.

#### Scenario: Tag 5,000
- **WHEN** 5,000 photos are tagged in one action
- **THEN** the page shows how many are done as each chunk is answered, thumbnails keep loading, and it ends with the count

### Requirement: The page never records a chunk twice
Each chunk of a batch SHALL carry an `op_id` made once, and every resend of that chunk, automatic or by "Try again", SHALL carry the same one.

#### Scenario: A retry after a lost answer
- **WHEN** the answer to one chunk of a 5,000-photo batch is lost and the page sends it again
- **THEN** the journal holds five records for the batch, not six

#### Scenario: Try again after a stop
- **WHEN** a batch stops after three of five chunks and the person presses Try again
- **THEN** the last two chunks are sent with the ids they had, and the first three are not sent again

### Requirement: A partly applied batch says what was not changed
When some assets of a batch are no longer in the library, or the batch stopped, the page SHALL say how many were changed and which were not.

#### Scenario: One photo purged meanwhile
- **WHEN** one selected photo no longer exists when the batch is sent
- **THEN** the others are changed and the page says one was not changed because it is no longer in the library, naming its file when known

#### Scenario: The server stops answering
- **WHEN** a chunk fails four times
- **THEN** the page says how many were changed, keeps the selection, and offers Try again

### Requirement: Albums can be made and browsed
A person SHALL be able to see a library's albums with a cover and a count, open one as its own grid, create one (empty, or from a selection), rename and delete one, and add and remove photos.

#### Scenario: A new album from a selection
- **WHEN** 20 photos are selected and added to a new album
- **THEN** the album exists, its page shows those 20, and the albums list counts 20

#### Scenario: Deleting an album keeps its photos
- **WHEN** an album is deleted
- **THEN** it leaves the albums list and its photos stay in the timeline

### Requirement: Tags and favourites can be browsed
A person SHALL be able to see the tags of a library with their counts, open a tag as its own grid, and open the favourites as a grid; a favourite SHALL be marked on its tile.

#### Scenario: Favourites after a batch
- **WHEN** 300 photos are made favourites
- **THEN** the Favourites view shows 300 and each of their tiles is marked

### Requirement: One photo can be changed from the viewer
A person who may write the library SHALL be able, in the viewer, to make the photo a favourite or not, add it to an album, add and remove its tags, and edit its title, description and capture time; the viewer opened from a collection SHALL step through that collection.

#### Scenario: A new capture time
- **WHEN** a photo's capture time is changed to a day of another month
- **THEN** the details show the new time and the photo appears under that day in the timeline

#### Scenario: Stepping through an album
- **WHEN** the viewer is opened on an album's photo and Next is pressed until the end
- **THEN** it goes through that album's photos in its order and no other

### Requirement: What the page shows is what the journal says
After any change the page SHALL show the state a reload would show.

#### Scenario: Reload after a batch
- **WHEN** the page is reloaded after a batch
- **THEN** the views, counts and marks are the same as before the reload
