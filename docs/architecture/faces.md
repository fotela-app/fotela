---
title: Faces
status: current
last_reviewed: 2027-01-01
applies_to: [crates/fotela-faces/, crates/fotela-media/src/faces.rs, crates/fotela-media/src/faces/, crates/fotela-media/src/photo.rs, crates/fotela-media/src/helper.rs, crates/fotela/src/quiet.rs, crates/fotela-core/src/faces/, crates/fotela/src/faces.rs, crates/fotela/src/face_models.rs, crates/fotela-store/src/face_models.rs, crates/fotela/src/faces_cli.rs, crates/fotela-core/tests/face_detection.rs, crates/fotela/tests/faces.rs, crates/fotela-media/examples/face_timing.rs, crates/fotela-core/examples/face_proposal.rs, crates/fotela-media/assets/faces/, scripts/fetch-face-models.sh, scripts/convert-edgeface.sh, scripts/face-models/, scripts/faces-under-load.py]
---

# Faces

Faces are found and described by a separate program, `fotela-faces` (`crates/fotela-faces`),
which `cargo build` puts next to `fotela`. It is the only crate allowed to depend on the
neural-network runtime, `tract-onnx`, so a crash or a memory spike in a model ends that process
and never `serve`. Its model files are in the folder `fotela-face-models/` beside it, fetched or
converted by `scripts/fetch-face-models.sh`. EdgeFace alone may also be
[downloaded by an administrator](#the-servers-model), into the cache folder.
`fotela-media/src/faces.rs` looks for both only in `FOTELA_FACES_DIR` when that is set, otherwise
next to the executable, never on `PATH`. A model is used only after it passes a check on four
public-domain photographs. SFace, the default, must pass for faces to be offered at all; EdgeFace
is offered as well when its file is there and it passes. `FOTELA_TEST_FACES=included=works` makes
the face tests fail when the helper or either model is missing.

A person makes and names people, by answering "Who is this?" (OpenSpec `face-clustering`); which
other photos they are in is [matched without asking](#matches), and a wrong one is taken out on
their page (OpenSpec `recognise-without-asking`, 2027-01-01; before, every match was a question,
"Is this …?"). What a person decides (who a face is or is not, that a face is not one, a person's
name) is in the journal; what the detector found is a cache under `derived/`, made again when it is
gone; the matches are a cache in the index; the rest of the proposal is in memory only. Below: the helper, the faces kept for each photo, the worker in `serve`, the routes
and `fotela faces`. Grouping faces and the decisions' rules are in `fotela-core/src/faces/`
(`attach`, `propose`); the index's tables in [the index](index.md); the page in
[the web page](web-page.md) §32.10.

## The helper

The program's contract (arguments, the JSON it writes, exit codes) is in
`crates/fotela-faces/README.md`. In short: a binary PPM goes in on standard input, and one JSON
object comes out on standard output with the model's version and, for each face, its box, five
landmarks, the detector's score and a unit vector. Nothing touches the disk.

fotela keeps one helper running, `fotela-faces serve`, and sends it picture after picture: a line
of JSON saying what to do (`detect`, or `describe` the faces at given landmarks), then the PPM; one
line of JSON comes back for each. The helper reads each model file and builds its plans once, and
keeps a detector plan for each of the 8 picture sizes used last. In `fotela-media`, a
`FaceSession` is the face protocol on a `helper::HelperSession`, shared with the search helper
([search](search.md)), which owns the process and three threads, one writing requests, one reading
answers and one draining stderr, so that every wait has a time limit and no pipe fills up. A helper that
crashes, says nothing for `TIMEOUT` (60 s) or answers something unreadable is ended, and that
request fails; the next request starts a new one. One that answers `{"error": ...}` (a picture it
cannot read) is kept. A `FaceEngine` (the checked models and one session behind a mutex) is shared
between threads and answers one request at a time.

`describe` is for a face that is small in the preview (shorter than 112 pixels there,
`DESCRIBE_SIDE`): fotela cuts the face out of a larger copy of the photo, with the landmarks moved and scaled to match, and the helper describes it at those
landmarks exactly as it would a face it found there. On the four known photographs, a face
described at its own landmarks, also from a cut-out three times its size, gets the vector it was
found with to a cosine of 1.000000 with both models. A DNG is the exception (the user,
2026-12-17): it is developed for faces at the preview's 1440 pixels only, not at full size, and a
face small there is skipped, not described; a development at full size of each made fotela's
memory grow on macOS ([DNG](dng.md)). DNGs looked at before keep what was found then.

The pipeline is OpenCV's, rewritten in Rust:

1. **Finding faces**: YuNet (`face_detection_yunet_2026may.onnx`) runs on the whole picture,
   padded to a multiple of 32. Its outputs are decoded and overlapping boxes dropped as OpenCV's
   `FaceDetectorYN` does (score threshold 0.6, overlap 0.3, at most 5000).
2. **Cutting each face out upright**: the similarity that moves the five landmarks closest to a
   fixed 112 × 112 template (closed-form least squares, Umeyama without reflection), then a
   bilinear resampling.
3. **Describing it**: SFace (128 numbers) or EdgeFace-base (512 numbers), scaled to unit length.
   Two faces are compared by the dot product of their vectors.

It was checked against OpenCV and onnxruntime on 2026-12-05, on seven photographs with 1 to 17
faces each: the same faces, boxes and landmarks within 0.0001 pixels, scores within 1e-7, and every
vector's cosine to the reference's at least 0.999999, for both recognition models.

`tract-onnx` is pinned to 0.23.12, which needs Rust 1.91, the workspace's `rust-version` since
faces. Version 0.22.1, which builds on 1.89, ran the recognition models 3.3 times slower and gave
wrong EdgeFace vectors (cosine 0.70 to the reference) when the batch size was left symbolic.
Version 0.23.11 takes an M6 Mac for one with Apple's AMX unit, and its kernels for that unit crash
there, as tract's own list of changes for 0.23.12 says (not tried here: no M6 Mac was at hand).

## The faces of a photo

`LibraryFaces` (`fotela-core/src/faces/library.rs`) looks for faces on one library's photos under
one model version, one photo at a time, and keeps what it found in memory for the proposal.
Choosing a photo (`begin`) and keeping its faces (`store`) are two steps, so that several photos can
be out at once; `look` does both for the next photo.

- **Which photos**: the assets not in the trash whose primary file is an image
  (`fotela_index::face_candidates`), newest first. A video's frames are not looked at.
- **The picture** (`fotela_media::faces::look`, `fotela-media/src/faces/find.rs`): the original decoded
  upright at full size by `fotela_media::upright`, the same
  decoding a thumbnail is made by (one decoder path; a type with no thumbnail has no faces), then
  scaled down in memory to the 1440 preview's size, which the detector runs on. Nothing of it is
  written. Boxes and landmarks are kept in the journal's units, 1/10000 of the picture as shown
  upright, so a box the page draws and a box a decision names are the same numbers.
- **A small face**: one whose shorter side is under 112 pixels in the preview, when the original
  is larger, is looked at again in a square three times its size cut from the original and scaled
  to 384 pixels: the detector runs on that cut, and the face found there that overlaps it best
  (at least 0.3) gives the vector and the shorter side; failing that, it is described at the
  preview's landmarks scaled up (`describe`). On one synthetic sample (Sunita Williams in 2004 on a
  2400-pixel canvas, 47 pixels across in the preview) the vector's cosine to that of the
  photograph alone was 0.986 looked at again, 0.925 from the preview, and 0.937 described at the
  scaled landmarks: the landmarks found at the larger size are what helps.
- **Kept**: one entry per photo and model version through `DerivedStore`, kind
  `faces-<version>` (`faces-sface-d7911c85`), keyed by the content hash of the primary file. Its
  layout (`PhotoFaces`, `fotela-media/src/faces/found.rs`) is `ffc1`, the orientation (u8), the vector's length (u16) and the number
  of faces (u16), then for each face its box (4 × u16), five landmarks (10 × i16), score (f32),
  shorter side in pixels (u32) and vector (f32 each), little-endian: 4.4 KB for a photo of eight
  SFace faces. A photo with no face has an entry too, so it is not looked at again. An entry made
  under another orientation, or one that does not read, is made again. Nothing of it is in
  `index.db`. A purge removes the entries of every kind of the purged file (`remove_derived`);
  an entry written while its photo was being purged is removed at once, as a thumbnail is.
- **Not kept**: a photo no picture can be made of (a missing original, a file that does not
  decode) is passed over in memory and tried again the next time the server starts.

The proposal (`LibraryFaces::proposal`) takes the faces found and the decisions about the photos
looked at so far: a decision about a photo in the trash or not reached yet is not "unmatched".

**A face too small to see clearly** is not asked about (`Params::unclear`, `Reason::Small`): its
shorter side is under 44 pixels, or under 3% of the photo's shorter side, both measured in the
photo at full size as shown (`LibraryFaces::detected`: the box, in 1/10000 of the picture, times
the index's width and height, swapped by EXIF orientations 5 to 8 as `shown_aspect` does). The
shorter side kept in the entry is not used for it: for a face cut again from the original it is
the side in that cut, scaled to 384 pixels, so a face far away in a large photo read as about 100
pixels and passed the 40-pixel bar used before. A photo whose size the index does not know falls
back to that kept side, with no share. The same bar, and the detector's score, decide which faces
nobody decided about the photo's detail shows; a face somebody decided about is always shown.

Measured on a copy of a real library on 2026-12-07 (905 photos, 2,881 faces, EdgeFace, 346 faces
named by hand; `examples/face_proposal.rs`):

| Bar | Named faces set aside | Other sure faces set aside as small | Faces offered in groups |
| --- | --- | --- | --- |
| 40 pixels of the picture described (before) | 0 | 26 | 992 in 73 groups |
| 40 pixels of the photo | 0 | 29 | 989 |
| 44 pixels or 3% (now) | 4 | 95 | 965 in 68 groups |
| 48 pixels or 3% | 5 | 107 | 958 |
| 64 pixels or 3% | 24 | 248 | 838 |
| 64 pixels or 4% | 35 | 395 | 798 |

The named faces were 47, 55, 79 and 162 pixels across at their minimum, 5th and 10th percentile
and median; the other faces the detector is sure of 20, 49, 56 and 103. The share does most of
the work: far-away faces are small in a large photo, not in pixels. 48 pixels, which costs about
as little, would put Michael Collins in the Apollo 11 photograph the helper is checked on (48
pixels across in 640) on the bar. The index's sizes were checked against the faces kept: for
every face found large in the preview (kept side 140 pixels or more, not cut again), the box times
the preview's size given by the index's width and height, swapped for orientations 5 to 8, gave
back the kept side within 2 pixels for 239 of 240 JPEG faces (73 of them turned), all 14 HEIC
faces (8 turned), and the one DNG face of that size (a DNG's index size is its sensor's, a little
larger than the developed picture).

## In `serve`

With [photo workers](workers.md) set up, no helper runs here: the worker thread below says which photos
lack their faces and keeps what comes back; the rest is the same.

`crates/fotela/src/faces.rs`. One thread, `faces`, neither the writer thread nor a job of the
administrator's desk, with a read-only connection to the index of its own
(`Viewer::reader`): it writes entries under `derived/` and, through the writer thread, the
[matches](#matches) in the index, and never the journal.

- **The check** runs on that thread once the server answers (about 0.8 s; a second after start
  with a release build). Until it ends, a model counts as available when its files are there.
  SFace failing it turns faces off for the server and is tried again 10 minutes later; there being
  no helper at all is not.
- **The work**: each round reads which libraries have faces on and with which model (a model this
  build does not know is not used), lists their photos again when the index changed (SQLite's
  `data_version`: a change, an upload or a watched folder's import as much as a decision, is
  acted on within 2 s, at once when an operation was recorded through the routes), and looks at
  up to 4 photos of each library in turn. An operation recorded through the routes stops that
  looking after the photo being looked at, and is taken into the proposal before the next.
- **Requests first**: a photo is looked at once no request is being answered and none has been
  for 20 ms, or after 2 s. The guard counts each request while it is answered
  (`quiet::Requests`, which the search worker waits for too), so the page's requests come first, those it sends one after another as
  well, and the time between the answers of a client that keeps asking goes to finding. A file
  being received (`POST …/uploads`, `PATCH /api/v1/uploads/{id}`) is not counted: it lasts as long
  as the network takes. Any other request that lasts holds each photo back 2 s, as any client
  asking more often than every 300 ms did under the rule before (a photo waited until nobody had
  asked anything for 300 ms, 2 s at most).

  Measured on 2026-12-05 with `scripts/faces-under-load.py` on an Apple M5 Mac with another test
  running on one core, five runs of each, alternated with the rule before. On the page's
  walk-through library (612 photos, nearly all 64 × 48 pixels, and the four known ones; debug
  build, release helper), finding ended as an answer first said, so to within the interval asked:

  | `GET …/faces` asked every | Before | Now |
  | --- | --- | --- |
  | 50 ms | 28 of 612 looked at after 60 s | 2.6 s (2.55–2.66) |
  | 300 ms | 44 to 52 of 612 after 60 s | 2.1 s |
  | 1 s | 3.0 s | 2.0 s |

  `fotela faces detect` takes 2.4 to 2.5 s on the same library, its check of the helper
  included. At 50 ms the 20 ms after each answer is what limits it: these photos take a few
  milliseconds each and are looked at in the 29 ms left of every 50 (with no wait after an
  answer, 1.8 s in three runs), where a photo of real size spans several answers and waits once.
  What the 20 ms buys, a page's requests sent one after another over a slow link kept together,
  was not measured. On 240 photos of 4032 pixels (the four scaled up with
  `sips`, 60 copies of each made distinct by bytes after their end; release build), with
  `…/faces` asked every 50 ms and a thumbnail not made yet (`/t/{id}/256`) every 300 ms, 196
  photos were looked at in the first 30 s in each run, and all 240 in 36 s in a longer one: 6.6 a
  second, against 7.1 with nothing asked (below) and 12 in 30 s under the rule before. Meanwhile,
  with two other cores kept busy so that the processor's clock did not depend on whether faces
  were being found (medians of the five runs' medians), `…/faces` was answered in 0.39 ms against
  0.23 with faces off, and the thumbnail in 40.5 ms against 39.1 (90th percentile 53.9 against
  50.0). Without those two cores the answers were faster while faces were found (the thumbnail
  in 37 ms against 68), the cores then running at full speed.
- **The proposal** of a library is made again on that thread when its faces or decisions changed:
  after an operation, or once every photo has been looked at, at once if the last one was made
  300 ms ago or more (`SOON`), else 300 ms after it; while photos are being looked at, 5 s after
  the last; and never sooner than twice (four times while photos are being looked at) as long as
  the last one took. `SOON` spaces proposals, so that answers given faster than that are taken in
  together, and delays no answer that comes after a pause. One proposal of a real library of 905
  photos took 15 ms with EdgeFace and 5 ms with SFace (release build), so it is not what an answer
  waits for; before 2026-12-07 an answer given while photos were being looked at waited for the
  next listing (2 s) and then the 5 s, because the round went on looking without hearing of it.
  What the routes read is published whole per library (`Published`: progress, the proposal, the
  decisions it was made from, the boxes found and the suggestion of each face), so a request
  never waits for the worker. Its `running` stays true after the last photo is looked at until the
  proposal is made from every face found (up to `SOON` later), so that a page that sees finding
  end and reads the queue gets the questions about the last faces found, and does not say it is
  finished before it is.
- **Failures**: a photo the helper fails on twice is passed over until the server starts again;
  five photos in a row turn faces off for the server ("faces: off: …" on the standard error) and
  the helper is checked again 10 minutes later. Nothing of this reaches the writer. An error
  reading the index or `derived/` is printed and the round tried again a minute later.
- **Memory**: the helper is ended after a minute with nothing to ask it, and started again when
  there is (about 0.1 s).
- **Another model** (`faces.model`): the library's photos are looked at again under the new
  version, and the decisions land on what it finds (`attach`: the box that overlaps a recorded one
  enough, else "unmatched"); the entries of the old version stay until `fotela faces clear`.

## Matches

A face the proposal suggests for a named person counts as theirs, without a question, until
somebody says otherwise: in their photos and the ids of them, in their count, and in search by
person. The rule is the proposal's own and was not loosened (`Params::suggest`, 0.50, and
`suggest_margin`, 0.05 better than for anyone else; one face of a person per photo; never against a
decision). Why: a group shows at most 24 faces and a name goes to those, so the rest of a group of
thousands came back one question at a time.

- **Derived, never recorded.** `matches` (`fotela-core/src/faces/matched.rs`) takes them from the
  proposal, less the faces somebody skipped. They are in the index table `face_match`
  ([the index](index.md)), and never in the journal: recorded as `face.assign` they would be
  references, one wrong match would bring in the next, and nobody could tell them from what a
  person said. Only faces people named are what others are compared with.
- **Written by the faces worker** after each proposal (`Library::keep_matches`), before what the
  routes read is published: only the difference to what is stored, 2,000 at a time, each in a short
  `Writer::run` closure. A similarity that moved by less than 0.01 is left. A rebuilt index gets its
  matches back with the first proposal; one that cannot be written is
  tried again a minute later. They are written while the server is look only too, as finding faces
  goes on then. With no helper or model nothing is compared, and the matches stored stay. Turning faces off removes the library's.
- **What is kept though the proposal no longer has it**: the match of a photo not looked at yet
  under another model, so that nobody leaves a person's page while it is being looked at, and the
  match of a face with a decision of its own, which counts for nothing meanwhile.
- **A decision counts at once.** The view `face_person` leaves out a match whose face is somebody's,
  was said not to be this person's, is ignored or skipped, or whose person has another face on the
  photo. So an answer needs no new proposal, and one taken back gives the match back at once. What
  an answer implies for others like it ("A \"no\" counts at once", below) comes with the next.
- **"Not {name}" is `face.reject`**, for a matched and for a named face; `face.clear` would let it
  match again. Taking it back is `face.clear` for a match and `face.assign` for a named face, which
  is why a person's photos say which each face is (`person_faces`, `named`).
- **Only named faces**: a person's cover, a member's picture, the named faces beside similar photos.

**Measured** on a copy of one real library (EdgeFace; 15,582 photos looked at, 7 people, 255 faces
named), 2027-01-01, with `face_proposal --answers` (below). Of the faces suggested at 0.50 or more
that had been answered, 159 answers were right and none wrong. Each of the 255 named faces left
out in turn and compared with the others was suggested for its own person, at 0.50 or more, and
none for another. 4,751 faces were waiting as questions, 3,696 of them under 0.70. What this does not
show: the most similar faces had been answered first, so the low ones are hardly among the answers;
and SFace was not measured. The bar was left where it is.

**How many leave with one "no"** was measured on the same copy, 2027-01-01, each answer taken back
after it. Said of a face named as somebody else (two for each of the 7 people), no other photo left.
Said of each person's three least sure matches, between 0 and 385 others left: for the two people
with the most photos (1,701 and 1,462) 62 to 385, and for one of 325 about 200. They are faces more
like the one refused than like any that was named: the same wrong person, or the right one at
another age or angle, which the numbers cannot tell. So the page says how many left, with Undo.
A release build stored the 4,751 matches within 6 s of
starting, kept a "no" in 13 ms, and had compared everything again 1 to 2.5 s later.

## The routes

The contract the page was built from is `openspec/changes/face-clustering/api.md`; the app
contract ([app contract](../reference/app-contract.md)) lists them for other clients.

| Route | Needs | What |
| --- | --- | --- |
| `GET /api/v1/libraries/{slug}/faces` | reader | `enabled`, `model` (`sface` without a record), `models` (each `name`, `available`, and `reason`, a sentence, when it is not; `personal_use_only` on EdgeFace), `progress` (`done`, `total`, and `running`: photos are left to look at, or faces were found that the proposal is not made from yet) and `counts`, the queue's own (below: `suggestions`, always 0 since 2027-01-01, kept for the apps from before; `groups` of `FEW_FROM` photos or more, `few` smaller groups, `skipped`, the questions about skipped faces, `unmatched`) |
| `GET /api/v1/libraries/{slug}/people` | reader | The named people, the most faces first (named and matched), then by name; `cover` is their largest assigned face on a photo not in the trash; `more: false`; `member` for a person linked to a family member (below) |
| `GET /api/v1/members/{member_id}/picture?size=160` | session | The face a family member shows as their picture, a square JPEG, `size` 96 to 320 (400 outside it), `Cache-Control: private, no-store` (below) |
| `GET /api/v1/libraries/{slug}/faces/queue?limit=50` | reader | `suggestions`, always empty since 2027-01-01 (a face that matches is the person's); groups of `FEW_FROM` (5) photos or more in `groups`, smaller ones in `few` (each largest first, 24 faces each at most, with `size`, at most `limit` of each); in `skipped`, the questions about the faces skipped (below): `suggestions`, those that match a person, person by person, the person with the most photos first, then the one whose best face is most similar (each person's faces the most similar first, `limit` faces in all, each with `alike`, the faces near-identical to it that the same answer answers), and `groups`; the unmatched decisions; `counts` of the whole lists, made with them (`Questions` in `faces.rs`), which `GET …/faces` answers too; and `current`, false while the proposal was made from other decisions than those recorded now (a new one is coming; true when the model cannot be used). A face decided since the proposal was made (assigned, ignored, or rejected for the person suggested) is left out at once, of the lists and of the counts, and the faces alike a face decided since that are still open are asked about one by one |
| `GET /api/v1/libraries/{slug}/assets?person=` and `…/assets/ids?person=` | reader | A person's photos, as `?album=`, those matched with those named; each item of the first has `person_faces`, their faces on it (`box`, and `named`, false for a match). `order=unsure`, on the first and only with `person`: the matches with the least similarity first, those somebody named last |
| `GET /api/v1/assets/{asset_id}` | reader or shown | `faces` when the library has them on and the caller is not answered through an album grant: each face found, assigned (a decision), suggested (with `matched: true` when it is theirs without a question, which apps from before show as the question it was; without it, a skipped face the latest proposal suggests, unless it was said not to be them) or unknown; ignored faces, and faces nobody decided about that are not clear (`Params::unclear`, the proposal's own bar), are left out, so a face too small to ask about cannot be named from the detail either; an assignment that lands on no face found is shown at its recorded box |
| `GET /t/{asset_id}/face?box=x,y,w,h&size=160` | reader | A square JPEG of the face cut from the 1440 thumbnail, half again as large as the box, `size` 96 to 320; cached as `/t/` is |
| `POST /api/admin/libraries/{slug}/faces` | administrator | `{"enabled"}`: records `faces.enable` where it changes, and `faces.model` first when the library's model is not the server's, through the writer; turning faces on with a model that cannot be used is 400 with a sentence; answers as `GET …/faces` |
| `GET /api/admin/faces` | administrator | The server's model, every model with what may be done with it, a download, and each library ([below](#the-servers-model)). The three routes after it answer the same |
| `POST /api/admin/faces/model` | administrator | `{"model"}`: uses it in every library, downloading it first when it is not here |
| `POST /api/admin/faces/download/cancel` | administrator | `{}`: stops a download and deletes what came |
| `POST /api/admin/faces/models/remove` | administrator | `{"model"}`: deletes a downloaded model that no library names, and the faces it found |

**The counts are the lists'.** Until 2026-12-07 `GET …/faces` counted the latest proposal itself.
Answers given less than `SOON` apart are taken into one proposal, so the counts read right after
the last of them still held the questions those answers had answered, and the page, which reads
them again only when its answers have been sent, kept showing them with nothing left to ask. Both
routes now take the counts from the queue's own lists (`Questions`), whole and less what was decided
since the proposal was made; on a real binary, a "yes" sent right after another answer leaves every
count at 0 at once (`tests/faces.rs`), where before it left one in 3 runs of 3.

**A skip is kept** (`face.skip`, a journal operation added on 2026-12-07 with the user's approval:
S on the page sent nothing, and a skipped question came back at the next visit as if never
asked). The index holds the skipped faces (`face_skipped`); an assignment, a rejection or ignoring
a face ends its skip. A skipped face takes part in the proposal as any other (a skip says nothing
about who it is), and lands on a face found under another model as a decision does
(`Attached::skipped`, carried in `Proposal::skipped`). The queue asks about it apart, in `skipped`:
a skipped face that matches a person (the skipped faces alike with it), which is not matched while
skipped, and the skipped faces of
a group as a group of their own under the group's id, its other faces asked in `groups` or `few`
as before; `counts.skipped` counts both. Skipped as recorded now or as recorded under another
model, through the face its skip landed on. A limit: a decision ends the skip of the box it
names, and the index cannot know where a box lands, so a skip recorded under one model is not
ended by a decision under another about the face it landed on, at another box; that face, if
asked about again (after a "no", say), is asked among the skipped. The page asks them in a tab of
their own, after the others ([web page](web-page.md)).

**A "no" counts at once.** The faces rejected for a person that take part (pass the quality
filter, are not ignored) are compared with each face the way the person's references are (the
mean of the nearest 3), and a face at least as like them as like the references is not suggested
for that person, nor counts as their rival (`Person::unlike` in `suggest.rs`). "No" to one frame
of a burst so answers the others, and "no" to a look-alike relative answers their other photos,
once the proposal is made again; the page reads the queue again every 400 ms while it is not
`current`.

**Near-identical faces are one question** (since 2027-01-01 only among the skipped; the numbers are
from before). A person's suggested faces at `Params::alike` (0.9) or
more to a more similar one are asked about with it (`alike`, at most `ALIKE_AT_MOST`, 8; at most
one face per photo, as every suggestion is). On a copy of a real library (905 photos), replaying
its journal: after 5 records (24 faces named) 112 suggested faces were 58 questions with EdgeFace
(51 of them with one face alike: copies of a photo), 104 were 53 with SFace; after 208 records
(255 named, 3 rejected) 75 were 61 with EdgeFace and 67 were 56 with SFace. With EdgeFace the 3
rejections there changed the number of faces suggested by none. The page shows the faces alike small under the face asked about, ticked;
the answer (Y, N or X) answers those still ticked.

The order of suggestions does not change as answers land, as an order by best similarity did:
answering a person's best face moved them behind the others. Where a group goes is decided by its
size in the proposal, so answering some of its faces does not move it to the other list.
`FEW_FROM` is 5 because on one real library (905 photos, 2026-12-07, EdgeFace) groups of 3 and 4
photos were the most common sizes (6 and 9 of 73 groups) and every size from 5 on had 4 groups or
fewer (with SFace, 11 and 10 of 78, then at most 6): a group of a few photos is mostly a stranger
or an acquaintance, and they are kept apart from the people a person is naming.

**A person is a member** (`person.link`, `person.unlink`; OpenSpec `family-and-friends`, [family](family.md)). `person.link` says a person of the library is a member of the family; `person.unlink` says they are none. A person has one member at most, and a member may be linked to people of several libraries. The index holds it as `person.member_id` ([index](index.md)); `person.merge` keeps the survivor's member and takes the merged person's when the survivor has none. Both are ordinary operations through `/ops`, with two rules in the write route (`refuse_member_arguments`, `serve.rs`): `person.link` naming a member that is not in `family.json` is 400 `no such member`, and `person.rename` of a person linked to a member who keeps their name (`rename` is `self`) is 403 unless the sender is that member's account or an administrator (an administrator of the open state too). Naming faces is not restricted. The people list gives a linked person `member`, `{member_id, name, has_account, relation, gender}`, to whoever reads the library: what a library holds is read with it. `relation` is what the member is to the asker's own member, and absent with none; a link to a member no longer in the document has no `member`.

**A member's picture** is one face, `{library_id, asset_id, box}`, set with `POST /api/v1/family/members/{member_id}`. `GET /api/v1/members/{member_id}/picture` cuts it as `/t/{asset_id}/face` does, from the 1440 thumbnail (`cut_face`), and is 404 (one answer, `no such picture`) unless the account may read the member ([family](family.md): an administrator, the account's own family, or a member linked to a person of a library it has a level on), the member has a picture, and a decision still assigns that box to a person linked to the member in the picture's library. It reaches nothing else of the photo or the library. The answer is never kept or revalidated (`private, no-store`), because who may see it changes with the family.

An account an album is only shown to gets 404 from every face route, as `Reader` routes answer
it, and no `faces` in the detail. The ops route refuses `faces.enable` and `faces.model` (400) as
it refuses `asset.purge`. Person and face decisions (`face.skip` with them) are ordinary operations through `/ops`; a new
person and their first face are two requests, `person.create` then `face.assign`.

## The server's model

One model for the whole server, since 2027-01-01 (OpenSpec `face-model-choice`; before, each library
had a choice of its own). `crates/fotela/src/face_models.rs`; the page is Administration → Faces
([the page](web-page.md)).

- **It is recorded as before**: `faces.model` in the journal of every library whose own differs, so
  no format changed. It is read back from the libraries: the one that all with faces on name; with
  none on, the one that all with a record name; otherwise SFace. When libraries with faces on name
  different ones (made so by an older version), the server has no model, each library goes on with
  its own, and the page asks for a choice.
- **Where the files are.** YuNet and SFace are only ever read beside the helper. EdgeFace may be
  there too, or in `db/face-models/` in the cache folder (`fotela_store::FaceModelsFolder`), which the
  helper is given as `--more-models`; the one beside the helper wins. `fotela faces` looks in both.
  The folder is a cache: not backed up, and plain in an encrypted data directory because it is the
  same for everybody. Its notice is kept beside it as `edgeface_base.onnx.txt`.
- **Downloading.** Only when an administrator asks, on a thread of its own, from the release
  `face-edgeface-1` of fotela's repository. Address, size and SHA-256 are in `faces::published`
  (`crates/fotela-core/src/faces/mod.rs`). The file is unpacked as it comes, renamed into place once
  its checksum matches, and then has to pass the helper's check on the four known photographs; only
  then is the engine swapped and the model recorded. A download or a check that fails changes no
  library, and the page says why. What an interrupted download left is removed at the next start.
- **Using another model** looks at every photo of the libraries with faces on again, in the
  background. Names and answers are in the journal and are kept. With the originals in a storage,
  `fetch_bytes` says how much is fetched for it.
- **Deleting** is for a downloaded model that no library names, also one with faces off. The
  derived faces it found go too. One that came with fotela is not deleted.
- **With [photo workers](workers.md)** the models are the workers': the choice is of what they have,
  and nothing is downloaded or deleted here.
- `faces` in [`[fixed]`](fixed-settings.md) refuses the three changes.

`GET /api/admin/faces` answers `model` (absent while libraries differ), `models` (each `name`,
`available`, `licence`, and as they apply `personal_use_only`, `reason`, `ships`, `downloaded` in
bytes, `removable`, and `offer` with `download` and `size`), `libraries` (each `slug`, `name`,
`enabled`, `model`, `progress`), `workers`, `checking`, `download` (`model`, `done`, `total`,
`checking`), `failed` (`model`, `reason`) and `fetch_bytes`. No path of the server is in it: a reason
is a fixed sentence, and the details go to the log.

Tried on 2027-01-01 on a Mac with the published file: downloaded, checked, in use, and the four
photographs looked at again within 6 s; then SFace chosen and EdgeFace deleted with its faces.

## `fotela faces`

`fotela faces status|detect|clear --library <slug> [--json]` (`crates/fotela/src/faces_cli.rs`),
only while no server runs. `status` checks the helper and says whether faces are on, the model,
its version, and how many photos are kept under it (`looked_at` of `total`; a photo no picture can
be made of is not counted). `detect` looks at every photo not looked at yet under the library's
model, whether or not faces are on, with the count on the terminal, and reports `looked_at`,
`faces`, `unreadable`, `failed`, `done` and `total`; exit 2 when the helper or the model cannot be
used. `clear` removes the entries of every model version of the library
(`DerivedStore::remove_derived_kinds`); names and answers are in the journal and stay.

## Where the files are

| Path | What |
| --- | --- |
| `target/<profile>/fotela-faces` | The program, built by cargo like `fotela-raw` |
| `target/<profile>/fotela-face-models/` | The three model files, `MANIFEST.txt` and `licenses/` |

The models are in a folder of their own, not in a `fotela-faces/` folder like `fotela-heif/` and
`fotela-video/`, because cargo already puts the program at `target/<profile>/fotela-faces`.
`FOTELA_FACES_DIR` names the folder holding both, as `FOTELA_RAW_DIR` does for `fotela-raw`.
When it is set and not empty it is the only place looked in (pointing it at an empty folder is how
"no faces" is arranged); otherwise it is the executable's folder after symbolic links, with
cargo's `deps/` and `build/<package>/<hash>/out/` taken as `target/<profile>/`
(`raw::helper_folder`, shared by both helpers). `faces::this_helper`
(`crates/fotela-media/src/faces.rs`) is that lookup, and `serve`, the `faces` commands and the
engine all use it, so a `fotela` linked onto `PATH` (as `install.sh` links it) finds the helper
beside the real file.

Every release archive ships `fotela-faces` and `fotela-face-models/` with YuNet and SFace, and so
does the Docker image, which is the Linux archive's folder. EdgeFace never ships in a release
(`scripts/package-release.sh` runs the fetch with `--no-edgeface`): it is for personal,
non-commercial use, and is a [download an administrator chooses](#the-servers-model).
`scripts/check-release.py` requires the helper to pass its check with SFace.

## The models and their licences

| File | Model | Licence | Size | Where from |
| --- | --- | --- | --- | --- |
| `face_detection_yunet_2026may.onnx` | YuNet | MIT | 230 KB | OpenCV zoo, by pinned commit and SHA-256 |
| `face_recognition_sface_2021dec.onnx` | SFace | Apache-2.0 | 39 MB | OpenCV zoo, by pinned commit and SHA-256 |
| `edgeface_base.onnx` | EdgeFace-base (Idiap) | CC BY-NC-SA 4.0 | 73 MB | Converted from the PyTorch checkpoint, pinned SHA-256 |

The pins are in `scripts/face-models/pins.sh`. EdgeFace's weights are for personal,
non-commercial use only (the user's decision of 2026-12-05 is to ship it as a separate file with
its licence and attribution, never inside a binary, and to label it so when an administrator
chooses it). `scripts/face-models/NOTICE-EdgeFace` gives the authors, the licence, a link and what
was changed; the fetch script copies it into `licenses/` only when EdgeFace is installed. The
model files are data the helper reads, not Rust dependencies, so `cargo deny` does not see them
(see [dependencies](../reference/dependencies.md)).

`scripts/fetch-face-models.sh <dir>` installs into `<dir>/fotela-face-models/`. It downloads YuNet
and SFace from the OpenCV zoo's git-lfs media URLs at a pinned commit, and EdgeFace from the
release `face-edgeface-1`, the file `serve` downloads too. With `--no-edgeface` EdgeFace is never fetched, and one already there
is removed; the release archives are built this way. Every file is checked against its SHA-256
before it is put in place; a wrong file is deleted and the script fails. Should EdgeFace's release
be gone, the script says so, installs YuNet and SFace, and exits 0, because SFace alone is a working
install. A file already there with the right
hash is not fetched again.

`scripts/convert-edgeface.sh <dir>` makes the EdgeFace file from source instead. It downloads
Idiap's repository at a pinned commit, checks the checkpoint's SHA-256, creates a Python 3.12
environment with `uv` from the frozen `scripts/face-models/requirements.txt`, exports the ONNX
file (`scripts/face-models/export_edgeface.py`, which also compares it with PyTorch on random
faces) and checks it against the same pinned SHA-256, then runs the fetch script. On 2026-12-05
the export gave the pinned file byte for byte, and its outputs matched PyTorch's to a cosine of
0.99999988 at worst. Only the maintainer needs `uv`; users never install Python or PyTorch.

## The version of a vector

Vectors of different models, or of the same model run differently, cannot be compared. The
helper names each answer `<model>-<8 hex digits>`, for example `sface-d7911c85`: the start of a
BLAKE3 hash over the pipeline's name (`PIPELINE` in `crates/fotela-faces/src/models.rs`), the
detector file's hash and the recognition file's hash. Another model file gives another version on
its own; a change to decoding, alignment or input scaling must change `PIPELINE`. The current
versions are `sface-d7911c85` and `edgeface-233ad9e1`.

`fotela-media` refuses an answer whose version is not the asked model's name followed by eight
lowercase hex digits, and a `FaceEngine` refuses an answer whose version differs from the one that
passed its check (the files changed while fotela ran).

## The check before use

`FaceHelper::check` runs a model on the photographs in `KNOWN_FACES`
(`crates/fotela-media/assets/faces/`, with their sources in its `README.md`): Sunita Williams in
2004 and in 2018, Peggy Whitson in 2001, and the Apollo 11 crew (three faces). All are NASA
photographs in the public domain, at most 640 pixels on the long edge and 100,000 bytes. A model
passes when:

- it finds exactly as many faces in each photograph as there are, each overlapping the known box
  by at least 0.7 (intersection over union), so that small differences between processors do not
  matter but a face found in the wrong place does;
- the two photographs of Sunita Williams, fourteen years apart, are more alike than any two
  different people by at least 0.2 (`KNOWN_MARGIN`). Two faces in one photograph count as
  different people.

Measured on 2026-12-05: SFace 0.625 for the same person against 0.250 at most for different
people; EdgeFace 0.685 against 0.146.

`FaceHelper::works` checks every model, through one helper, and returns a `FaceEngine` with the
models that passed, SFace first; or an error when SFace fails. It takes about 0.8 seconds with
both models. It then ends that helper, which holds every model's plans: the engine's first request
starts one that builds only what it is asked for. `face_engine()` does this once per process for the tests and the
command line; `serve` runs the check in the background after it starts instead (see below).

The answer is also checked at the boundary on every call: each vector must have the model's
length, unit length within 0.001 and finite numbers, and each score must be between 0 and 1.

## Time and memory

Measured on 2026-12-05 on an Apple M5 Mac, release build, with nothing else running, by
`cargo run --release -p fotela-media --example face_timing` (20 runs of each; the median, and the
least and most): milliseconds per picture with a helper started for each picture, as fotela ran it
before `serve` existed, and with one helper kept, after one run that built its plans.

| Picture | Faces | SFace, a helper each | SFace, kept | EdgeFace, a helper each | EdgeFace, kept |
| --- | --- | --- | --- | --- | --- |
| `williams-2004.jpg`, 512 × 640 | 1 | 116 (113–203) | 19.9 (19.6–20.9) | 151 (144–162) | 20.1 (20.0–20.4) |
| `williams-2018.jpg`, 480 × 640 | 1 | 109 (109–142) | 20.3 (18.8–20.8) | 149 (145–183) | 20.7 (18.6–21.0) |
| `whitson-2001.jpg`, 640 × 640 | 1 | 113 (112–114) | 23.8 (21.9–24.2) | 149 (147–151) | 24.1 (22.5–24.5) |
| `apollo11.jpg`, 640 × 503 | 3 | 131 (127–135) | 37.3 (37.2–38.0) | 173 (164–186) | 37.3 (36.5–39.3) |
| `apollo11.jpg` scaled to 1440 × 1132 | 3 | 183 (179–220) | 86.7 (84.8–87.8) | 225 (219–236) | 79.9 (78.3–88.0) |

The difference, about 90 ms with SFace and 130 to 145 ms with EdgeFace, is what each run paid
once: reading and hashing the model files for the version, and building the detector's and the
recogniser's plans. What is left is the detector's run on the whole picture, which grows with its
area (about 20 ms at 640 pixels, 60 ms at 1440), and about 8 ms per face for cutting it out and
describing it. Starting the program alone takes 3 ms.

A kept helper's memory grows with the plans it holds and then stays: after pictures of 12
different sizes, 290 MB with SFace alone and 364 MB with both models (8 detector plans are kept).
A single run took 200 MB (SFace) and 360 MB (EdgeFace) for a 640-pixel picture, 285 MB and 460 MB
at 1440 pixels.

**A library**: 1,000 photographs of 4032 pixels on the long edge (the four known ones scaled up
with `sips`, each made distinct by bytes after its end; 1,500 faces), `fotela faces detect` with a
release build on the same Mac, 2026-12-05: 141 s, 141 ms a photo or 7.1 photos a second, on one
core at a time: each photo is decoded at full size and scaled to the preview in `fotela`, then the
helper looks at it, one after the other. `fotela` stayed at 84 MB and the helper at 355 MB (SFace
only: after its check, which builds both models' plans and reached 598 MB, the helper is ended and
started again for the first photo). A second run, every photo already kept, took 0.6 s. Decoding
the next photo while the helper looks at this one was not tried.

Linux and Windows have not been tried. The CI does not fetch the models, so there the face tests
report NOT TESTED.

## Measuring a proposal on a real library

`cargo run -p fotela-core --example face_proposal -- <data-dir> <slug> <version> [--at <seq>] [--answers]`
prints, as JSON and in numbers only (no id, name or picture), what the proposal is made of: the
photos and faces kept under `<version>`, the decisions, how long a proposal takes, the suggestions
per person, the sizes of the groups, the faces set aside and why, and the faces' shorter sides.
It reads only what is kept under `derived/`, so no helper runs and no picture is decoded. With
`--at`, the decisions are those the journal had made by record `<seq>`, to see what was asked at
that point of a review. With `--answers` it also prints how the answers compare with what was
suggested, by band of similarity (each suggested face answered later, right or wrong, and each
named face left out in turn). It opens the data directory for writing, so run it on a copy (an APFS
clone, `cp -c -R`, costs nothing). The numbers in this file from "one real library" were measured
with it.

## Tests

- `crates/fotela-faces`: unit tests of the PPM reader, YuNet's decoding and overlap removal, the
  similarity fit (against a numpy Umeyama reference) and the warp, all on synthetic input; and
  `tests/cli.rs`, which runs the program on usage errors, a missing detector, a missing EdgeFace
  file (only `--model edgeface` fails) and bad input; `serve` is exercised by `fotela-media`'s.
- `crates/fotela-media/src/faces/`: the entry layout, whose bytes are held by a test, read back and
  anything else read as missing; boxes to 1/10000 clipped to the picture. `photo.rs`: the thumbnails,
  the vector and the faces made from one decoding are the bytes the separate functions give, and the
  helpers are given the same pictures.
- `crates/fotela-core/src/faces/`: a face measured in the photo at full size as shown, the
  detail's faces (assigned, suggested, unknown; ignored and unclear ones left out), the face
  cut-out; `tests/faces.rs`: a far-away face neither asked about nor boxed in the detail until
  somebody decides about it; a face rejected for a person not suggested for them (a look-alike's
  faces suggested for mum until rejected, then grouped); a face near-identical to one rejected not
  suggested, unless the rejected one does not take part; near-identical faces asked about in one
  question, eight alike at most; `tests/face_detection.rs`: a purge removes
  every model's entry of a photo, and, with the real helper, the known photographs looked at once
  and read back, one assignment suggesting the same person's other photograph, a small face
  looked at again from the original, every face of the known photographs clear enough to ask about
  (Michael Collins 48 pixels across), and a photo stored turned (EXIF orientation 3, 6 and 8, the
  Apollo 11 crew and a small face near a corner of a large picture) giving the upright copy's
  boxes (within 20/10000), vectors (cosine at least 0.99) and cut-outs.
- `crates/fotela/src/faces.rs`: a photo is looked at between the answers of a client asking every
  50 ms, and waits for a request being answered, 2 s at most; `serve.rs`: not for an upload's body
  being received, but for a change's. The queue's answer: people with the most photos first, each
  from their most similar face, staying first when their best face is answered; groups of a few
  photos listed apart, each list with its own `limit`, a group half answered staying in its list;
  a face asked about listing its open faces alike, and once it is answered those left asked one by
  one; every count of the whole list beyond `limit`, the same as `GET …/faces` counts, and 0 once
  every question is answered; a skipped question asked apart, its faces alike with it, a group's
  skipped faces as a group, a skip under another model followed to its face, and gone once
  answered. `fotela-index` `apply.rs`: a skip leaves the decisions, `false` takes it back, an
  assignment, a rejection or ignoring ends it and clearing or unignoring does not bring it back, a
  purge takes it; `fotela-core` `tests/faces.rs`: a skipped box lands as an ignored one, and a skip
  changes nothing else in the proposal. The equivalence property records `face.skip` too.
  `tests/faces.rs`: once finding says it is done, a photo uploaded last is asked about; and finding
  does not stay on after the photos are listed again with nothing new to look at (a restore).
- `crates/fotela/tests/faces.rs`, on the real binary: an account an album is only shown to gets 404
  from every face route and no `faces`; a reader cannot change faces and only an administrator
  turns them on, the ops route refusing the two operations; no helper makes every model
  unavailable with a reason, and turning faces on is refused; with the real helper, faces found in
  the background after the administrator turns them on, one answer giving the same person their
  other photo ( matched: on her page without a question, least sure first, not her cover; said not to be her and
taken back), skipped (asked among the skipped, no longer hers, still suggested in its detail), the
skip taken back and skipped again, the answer (sent right after another) ending the skip and leaving the queue and every count at once,
  in the queue and in `GET …/faces`, and the queue `current` again soon after (on
  2026-12-07 already at the first request after it), the answer cleared and the face hers as
  matched, not among the skipped, `?person=`, the people list and a cover's
  crop, the trash, another model (EdgeFace) with the answers landing on its faces, and faces
  turned off; and `fotela faces` status, detect (twice: kept) and clear. `accounts.rs` holds the
  routes to the table. Matches are there at once after a restart, come back in a rebuilt index and go
  with their person, also in an encrypted data directory. A downloaded model, with EdgeFace's file where a download puts it and the
  real helper without it: used by `serve` and by `fotela faces` after a restart, refused to be
  deleted while in use, then deleted with the names kept; also in an encrypted data directory.
- `crates/fotela/src/face_models.rs`: which model is the server's, and, with a stand-in helper
  (Unix), choosing, downloading, a download that fails, is cancelled or whose model fails its
  check, deleting, libraries that differ, and bodies that are refused. Nothing there reaches the
  network; the published file was downloaded by hand on 2027-01-01, through the page. Not tried:
  a data directory in lease mode.
- `crates/fotela-media/src/faces.rs`: reading and refusing answers, a missing helper, a picture
  too large, and stand-in helpers (Unix) that check the request they are sent, fail, hang, answer
  for another version, refuse one picture and answer the next (one start), or crash and hang and
  are started again (three starts); and, with the real helper, the check, every known photograph,
  a face described at its landmarks (also from a cut-out) getting its vector, and SFace still
  offered when EdgeFace's file is missing.

`FOTELA_TEST_FACES` says what the environment has, as `FOTELA_TEST_VIDEO` does: a list of
`name=state`, where the name is `included` (the helper with both of its models), `sface` or
`edgeface`, and the state `works` or `refused`. A model said to work that does not pass fails the
tests; without the variable a model that does not pass prints NOT TESTED.

```sh
cargo build --release
scripts/fetch-face-models.sh target/release        # or scripts/convert-edgeface.sh target/release
FOTELA_FACES_DIR=$PWD/target/release FOTELA_TEST_FACES=included=works cargo test --workspace
```

Without `FOTELA_FACES_DIR` the tests use the debug build's helper beside the test programs when
its models are there, about ten times slower (the real-binary tests take about a minute).
`FOTELA_FACES_DIR` must be an absolute path, because test programs run from their crate's folder.
