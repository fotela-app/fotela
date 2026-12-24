//! What every photo still lacks, and who makes it: which photo goes to a worker next, with
//! everything it lacks that the worker can make, so that each original is sent once.
//!
//! Three threads say what is lacking: thumbnails ([`Board::photos`], which also says which photos
//! there are), faces and search ([`Board::wants`]). A photo stays on their own lists until its
//! result is stored, so theirs are the counts people see, and nothing is over before the last
//! result is in. Nothing here is kept on disk: after a restart it is all found again.

use fotela_core::Viewer;
use fotela_job::{Can, Code, Thumbnails, Vector, Want, What};
use fotela_protocol::{ContentHash, LibraryId};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A photo waits this long at most for faces and search to have seen it as well, so that it is not
/// sent once for each of them.
const LINGER: Duration = Duration::from_secs(5);
/// The same while one of them has not said yet whether it wants anything: search checks its model
/// when the server starts.
const FIRST_LINGER: Duration = Duration::from_secs(30);
/// After this many connections in a row that ended on a photo, or results of one kind in a row
/// that failed, it is passed over until the server starts again.
const TRIES: u32 = 2;

/// A photo, by what is made from it: the same file turned otherwise is another.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Key {
    pub(crate) library: LibraryId,
    pub(crate) hash: ContentHash,
    pub(crate) orientation: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Photo {
    pub(crate) key: Key,
    pub(crate) asset_id: String,
    pub(crate) mime: String,
    pub(crate) bytes: u64,
    pub(crate) arrived: String,
}

/// One thing made from a photo, under the version it is wanted under.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Thing {
    Thumbnail(u32),
    Faces(String),
    Vector(String),
}

/// Who says what is lacking beside the thumbnails, and takes the results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Desk {
    Faces,
    Search,
}

/// What came of a photo, for the thread that keeps it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Came {
    Faces(Vec<fotela_core::faces::Found>),
    Vector(Vec<f32>),
    /// Nothing, and it is not tried again until the server starts again.
    Nothing,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Delivery {
    pub(crate) key: Key,
    pub(crate) thing: Thing,
    pub(crate) came: Came,
}

/// A photo given out, and what is wanted from it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sent {
    pub(crate) photo: Arc<Photo>,
    pub(crate) things: Vec<Thing>,
    /// The place in the list of `config.toml` of the worker it went to.
    pub(crate) worker: usize,
}

impl Sent {
    pub(crate) fn want(&self) -> Want {
        let mut want = Want::default();
        for thing in &self.things {
            match thing {
                Thing::Thumbnail(edge) => {
                    let thumbnails = want.thumbnails.get_or_insert_with(|| Thumbnails {
                        version: fotela_core::THUMB_VERSION,
                        edges: Vec::new(),
                    });
                    thumbnails.edges.push(*edge);
                }
                Thing::Faces(version) => want.faces = Some(version.clone()),
                Thing::Vector(identity) => {
                    want.vector = Some(Vector {
                        identity: identity.clone(),
                        pixels: fotela_core::search::PIXELS,
                    });
                }
            }
        }
        want
    }

    /// Which of its things `what` is.
    pub(crate) fn thing(&self, what: What) -> Option<&Thing> {
        self.things.iter().find(|t| match (t, what) {
            (Thing::Thumbnail(of), What::Thumbnail { edge }) => *of == edge,
            (Thing::Faces(_), What::Faces) | (Thing::Vector(_), What::Vector) => true,
            _ => false,
        })
    }
}

/// What one library lacks, as a thread last said.
struct Wishes {
    things: HashMap<Key, Vec<Thing>>,
    /// When it looked.
    looked: Instant,
}

/// A library's photos, as last listed.
struct Listed {
    photos: Vec<Arc<Photo>>,
    lacks: HashMap<Key, Vec<Thing>>,
}

struct Entry {
    photo: Arc<Photo>,
    things: Vec<Thing>,
}

/// The last to arrive first.
type Place = Reverse<(String, String)>;

/// Whether a worker that can do `can` takes this photo at all.
fn takes(can: &Can, photo: &Photo) -> bool {
    (1..=can.max_bytes).contains(&photo.bytes) && can.types.contains(&photo.mime)
}

#[derive(Default)]
pub(crate) struct Board {
    listed: HashMap<LibraryId, Listed>,
    /// When a photo was first listed.
    seen: HashMap<Key, Instant>,
    wishes: HashMap<(LibraryId, Desk), Wishes>,
    /// Who said that it wants nothing of a library.
    content: HashSet<(LibraryId, Desk)>,
    /// What is lacking, made from the above.
    lacking: BTreeMap<Place, Entry>,
    out: HashSet<Key>,
    /// Thumbnails that were stored, and when, so that a list read before does not ask for them.
    stored: HashMap<(Key, Thing), Instant>,
    /// Results no thread has taken yet.
    inbox: HashMap<Desk, VecDeque<Delivery>>,
    /// Connections in a row that ended on a photo, and results that failed.
    ended: HashMap<Key, u32>,
    failed: HashMap<(Key, Thing), u32>,
    /// Passed over until the server starts again.
    over: HashSet<(Key, Thing)>,
    /// What a worker said it cannot make of a photo.
    not_by: HashSet<(usize, Key, Thing)>,
}

impl Board {
    /// The photos of a library, read from the index at `looked` or later, each with the thumbnails
    /// it lacks.
    pub(crate) fn photos(&mut self, library: &LibraryId, looked: Instant, photos: Vec<(Photo, Vec<u32>)>) {
        let mut lacks = HashMap::new();
        let mut list = Vec::with_capacity(photos.len());
        for (photo, edges) in photos {
            self.seen.entry(photo.key.clone()).or_insert(looked);
            let things: Vec<Thing> = (edges.into_iter().map(Thing::Thumbnail))
                .filter(|t| {
                    let stored = self.stored.get(&(photo.key.clone(), t.clone()));
                    stored.is_none_or(|at| *at < looked)
                })
                .collect();
            if !things.is_empty() {
                lacks.insert(photo.key.clone(), things);
            }
            list.push(Arc::new(photo));
        }
        self.stored.retain(|(key, _), at| key.library != *library || *at >= looked);
        let there: HashSet<&Key> = list.iter().map(|p| &p.key).collect();
        self.seen.retain(|key, _| key.library != *library || there.contains(key));
        self.listed.insert(library.clone(), Listed { photos: list, lacks });
        self.arrange();
    }

    /// The libraries there are: what is kept of any other is let go.
    pub(crate) fn only(&mut self, libraries: &[LibraryId]) {
        let gone = |lib: &LibraryId| !libraries.contains(lib);
        if !self.listed.keys().any(gone) && !self.wishes.keys().any(|(lib, _)| gone(lib)) {
            return;
        }
        self.listed.retain(|lib, _| !gone(lib));
        self.wishes.retain(|(lib, _), _| !gone(lib));
        self.content.retain(|(lib, _)| !gone(lib));
        self.seen.retain(|key, _| !gone(&key.library));
        self.arrange();
    }

    /// What a library's photos lack for `desk`, read at `looked` or later; `None` when it wants
    /// nothing of them (faces are off).
    pub(crate) fn wants(&mut self, library: &LibraryId, desk: Desk, looked: Instant, things: Option<Vec<(Key, Thing)>>) {
        let of = (library.clone(), desk);
        let Some(things) = things else {
            let had = self.wishes.remove(&of).is_some();
            self.content.insert(of);
            if had {
                self.arrange();
            }
            return;
        };
        self.content.remove(&of);
        let mut wishes = Wishes {
            things: HashMap::new(),
            looked,
        };
        for (key, thing) in things {
            if self.over.contains(&(key.clone(), thing.clone())) {
                // Its thread began a new list since it was told, or it would wait for ever.
                let inbox = self.inbox.entry(desk).or_default();
                if !inbox.iter().any(|d| d.key == key && d.thing == thing) {
                    let came = Came::Nothing;
                    inbox.push_back(Delivery { key, thing, came });
                }
                continue;
            }
            wishes.things.entry(key).or_default().push(thing);
        }
        self.wishes.insert(of, wishes);
        self.arrange();
    }

    fn arrange(&mut self) {
        // What is here already waits to be taken by its thread, which still lists it.
        let here: HashSet<(&Key, &Thing)> = self.inbox.values().flatten().map(|d| (&d.key, &d.thing)).collect();
        let mut lacking = BTreeMap::new();
        for (library, listed) in &self.listed {
            let wishes: Vec<&Wishes> = [Desk::Search, Desk::Faces]
                .into_iter()
                .filter_map(|desk| self.wishes.get(&(library.clone(), desk)))
                .collect();
            for photo in &listed.photos {
                let lists = [listed.lacks.get(&photo.key)]
                    .into_iter()
                    .chain(wishes.iter().map(|w| w.things.get(&photo.key)));
                let things: Vec<Thing> = (lists.flatten().flatten())
                    .filter(|t| !here.contains(&(&photo.key, t)) && !self.over.contains(&(photo.key.clone(), (*t).clone())))
                    .cloned()
                    .collect();
                if !things.is_empty() {
                    let place = Reverse((photo.arrived.clone(), photo.asset_id.clone()));
                    let photo = Arc::clone(photo);
                    lacking.insert(place, Entry { photo, things });
                }
            }
        }
        self.lacking = lacking;
    }

    /// Whether anything is lacking at all, by whoever it can be made.
    pub(crate) fn lacks_any(&self) -> bool {
        !self.lacking.is_empty()
    }

    /// The photo to send to `worker`, which can do `can`, with everything it lacks that the worker
    /// makes; it is out until [`Board::back`]. `Err` says how long to wait when one is only waiting
    /// for the other threads to see it.
    pub(crate) fn next(&mut self, worker: usize, can: &Can, now: Instant) -> Result<Option<Sent>, Duration> {
        let mut soon: Option<Duration> = None;
        for entry in self.lacking.values() {
            let photo = &entry.photo;
            let key = &photo.key;
            let things = self.things_for(entry, worker, can);
            if things.is_empty() {
                continue;
            }
            if let Some(left) = self.unseen(key, now) {
                soon = Some(soon.map_or(left, |s| s.min(left)));
                continue;
            }
            let sent = Sent {
                photo: Arc::clone(photo),
                things,
                worker,
            };
            self.out.insert(key.clone());
            return Ok(Some(sent));
        }
        soon.map_or(Ok(None), Err)
    }

    /// What `worker` is to make of a photo: nothing when it is out.
    fn things_for(&self, entry: &Entry, worker: usize, can: &Can) -> Vec<Thing> {
        let photo = &entry.photo;
        let key = &photo.key;
        let mut things: Vec<Thing> = Vec::new();
        if self.out.contains(key) || !takes(can, photo) {
            return things;
        }
        for thing in &entry.things {
            // One search model at a time: the other one's vector takes another job.
            let second = matches!(thing, Thing::Vector(_)) && things.iter().any(|t| matches!(t, Thing::Vector(_)));
            if !second && makes(can, thing) && !self.not_by.contains(&(worker, key.clone(), thing.clone())) {
                things.push(thing.clone());
            }
        }
        things
    }

    /// Whether a photo waits that `worker` makes something of.
    pub(crate) fn has_for(&self, worker: usize, can: &Can) -> bool {
        self.lacking
            .values()
            .any(|entry| !self.things_for(entry, worker, can).is_empty())
    }

    /// Once nothing is left to send, passes over what none of `cans`, every worker there is, makes
    /// of a photo because of the photo: its type, its size, or a worker said so. A model none of
    /// them has is another matter: that waits for it.
    pub(crate) fn give_up(&mut self, cans: &[Can]) {
        let of_no_use = |board: &Board, key: &Key, photo: &Photo, thing: &Thing| {
            let mut makers = cans.iter().enumerate().filter(|(_, can)| makes(can, thing)).peekable();
            makers.peek().is_some()
                && makers.all(|(n, can)| !takes(can, photo) || board.not_by.contains(&(n, key.clone(), thing.clone())))
        };
        if !self.out.is_empty() || (0..cans.len()).any(|n| self.has_for(n, &cans[n])) {
            return;
        }
        let mut over = Vec::new();
        for entry in self.lacking.values() {
            let things: Vec<Thing> = (entry.things.iter())
                .filter(|thing| of_no_use(self, &entry.photo.key, &entry.photo, thing))
                .cloned()
                .collect();
            if !things.is_empty() {
                let photo = Arc::clone(&entry.photo);
                over.push(Sent {
                    photo,
                    things,
                    worker: 0,
                });
            }
        }
        for sent in over {
            sent.things.iter().for_each(|thing| self.pass_over(&sent, thing));
        }
    }

    /// Whether photos wait for `thing`, none is out, and none of these workers, each by its place,
    /// makes it of any of them.
    pub(crate) fn is_stuck(&self, thing: &Thing, usable: &[(usize, Can)]) -> bool {
        let mut waiting = (self.lacking.values())
            .filter(|entry| entry.things.contains(thing))
            .peekable();
        waiting.peek().is_some()
            && waiting.all(|Entry { photo, .. }| {
                let does = |(n, can): &(usize, Can)| {
                    takes(can, photo) && makes(can, thing) && !self.not_by.contains(&(*n, photo.key.clone(), thing.clone()))
                };
                !self.out.contains(&photo.key) && !usable.iter().any(does)
            })
    }

    /// How long a new photo still waits for a thread that has not looked since it came.
    fn unseen(&self, key: &Key, now: Instant) -> Option<Duration> {
        let seen = *self.seen.get(key)?;
        let waited = now.saturating_duration_since(seen);
        (([Desk::Faces, Desk::Search].into_iter()).filter_map(|desk| {
            let of = (key.library.clone(), desk);
            let most = match self.wishes.get(&of) {
                Some(w) if w.looked >= seen || w.things.contains_key(key) => return None,
                Some(_) => LINGER,
                None if self.content.contains(&of) => return None,
                None => FIRST_LINGER,
            };
            most.checked_sub(waited).filter(|left| !left.is_zero())
        }))
        .max()
    }

    /// A thumbnail of `sent` was stored, or its photo is not there any more.
    pub(crate) fn thumbnail(&mut self, sent: &Sent, thing: &Thing, now: Instant) {
        self.stored.insert((sent.photo.key.clone(), thing.clone()), now);
        self.settle(sent, thing);
    }

    /// A result for one of the threads.
    pub(crate) fn deliver(&mut self, sent: &Sent, thing: &Thing, came: Came) {
        let desk = match thing {
            Thing::Thumbnail(_) => return,
            Thing::Faces(_) => Desk::Faces,
            Thing::Vector(_) => Desk::Search,
        };
        self.inbox.entry(desk).or_default().push_back(Delivery {
            key: sent.photo.key.clone(),
            thing: thing.clone(),
            came,
        });
        self.settle(sent, thing);
    }

    /// `thing` is not lacking any more: not in what is lacking, nor in the lists that is made from.
    fn settle(&mut self, sent: &Sent, thing: &Thing) {
        let key = &sent.photo.key;
        self.failed.remove(&(key.clone(), thing.clone()));
        if let Some(lacks) = (self.listed.get_mut(&key.library)).and_then(|l| l.lacks.get_mut(key)) {
            lacks.retain(|t| t != thing);
        }
        let place = Reverse((sent.photo.arrived.clone(), sent.photo.asset_id.clone()));
        if let Some(entry) = self.lacking.get_mut(&place) {
            entry.things.retain(|t| t != thing);
            if entry.things.is_empty() {
                self.lacking.remove(&place);
            }
        }
    }

    /// The results for `desk` since it last took them.
    pub(crate) fn take(&mut self, desk: Desk) -> Vec<Delivery> {
        let taken: Vec<Delivery> = self.inbox.remove(&desk).unwrap_or_default().into();
        // They are not asked for again before that thread next says what is lacking.
        for d in &taken {
            let wishes = self.wishes.get_mut(&(d.key.library.clone(), desk));
            if let Some(things) = wishes.and_then(|w| w.things.get_mut(&d.key)) {
                things.retain(|t| *t != d.thing);
            }
        }
        taken
    }

    /// Results `desk` took and could not keep now.
    pub(crate) fn put_back(&mut self, desk: Desk, deliveries: impl Iterator<Item = Delivery>) {
        self.inbox.entry(desk).or_default().extend(deliveries);
        self.arrange();
    }

    /// `thing` was not made, for the reason `code`.
    pub(crate) fn not_made(&mut self, sent: &Sent, thing: &Thing, code: Code) {
        let of = (sent.photo.key.clone(), thing.clone());
        match code {
            Code::Undecodable => self.pass_over(sent, thing),
            Code::Unsupported | Code::TooLarge => {
                self.not_by.insert((sent.worker, of.0, of.1));
            }
            _ => {
                let failed = self.failed.entry(of).or_default();
                *failed += 1;
                if *failed >= TRIES {
                    self.pass_over(sent, thing);
                }
            }
        }
    }

    /// Nothing is made of `thing` until the server starts again.
    pub(crate) fn pass_over(&mut self, sent: &Sent, thing: &Thing) {
        self.over.insert((sent.photo.key.clone(), thing.clone()));
        self.deliver(sent, thing, Came::Nothing);
        self.settle(sent, thing);
    }

    /// The photo is not out any more. `left`: the things nothing came of because the connection
    /// ended on it. Says whether it is passed over for that.
    pub(crate) fn back(&mut self, sent: &Sent, left: Option<&[Thing]>) -> bool {
        let key = &sent.photo.key;
        self.out.remove(key);
        let Some(left) = left else {
            self.ended.remove(key);
            return false;
        };
        let ended = self.ended.entry(key.clone()).or_default();
        *ended += 1;
        let over = *ended >= TRIES;
        if over {
            self.ended.remove(key);
            left.iter().for_each(|thing| self.pass_over(sent, thing));
        }
        over
    }

    /// The photo changed or went since it was listed: it waits for the next lists.
    pub(crate) fn gone(&mut self, sent: &Sent) {
        let key = &sent.photo.key;
        self.out.remove(key);
        for wishes in self.wishes.values_mut() {
            wishes.things.remove(key);
        }
        sent.things.iter().for_each(|thing| self.settle(sent, thing));
    }

    /// The photo is not out any more, through no fault of its own: the worker was busy or left.
    pub(crate) fn returned(&mut self, sent: &Sent) {
        self.out.remove(&sent.photo.key);
    }
}

/// Whether a worker that can do `can` makes `thing`, under the version it is wanted under.
pub(crate) fn makes(can: &Can, thing: &Thing) -> bool {
    match thing {
        Thing::Thumbnail(_) => can.thumbnails == fotela_core::THUMB_VERSION,
        Thing::Faces(version) => can.faces.contains(version),
        Thing::Vector(identity) => {
            can.pixels == fotela_core::search::PIXELS
                && can
                    .search
                    .iter()
                    .any(|p| p.identity == *identity || p.previous.contains(identity))
        }
    }
}

/// The photos of `library` as [`Board::photos`] takes them; `known` holds those that have both
/// thumbnails, so that the disk is asked once.
pub(crate) fn list(
    viewer: &Viewer,
    reader: &fotela_core::IndexReader,
    library: &LibraryId,
    known: &mut HashSet<Key>,
) -> fotela_core::Result<Vec<(Photo, Vec<u32>)>> {
    let mut photos = Vec::new();
    let mut has = HashSet::new();
    for p in viewer.photos_by_arrival(reader, library)? {
        let key = Key {
            library: library.clone(),
            hash: p.content_hash,
            orientation: p.orientation,
        };
        let lacks = if known.contains(&key) || !fotela_core::can_thumbnail(&p.mime) {
            Vec::new()
        } else {
            viewer.lacks_thumbnails(library, &key.hash, key.orientation)?
        };
        if lacks.is_empty() {
            has.insert(key.clone());
        }
        let photo = Photo {
            key,
            asset_id: p.asset_id,
            mime: p.mime,
            bytes: p.bytes,
            arrived: p.imported_at,
        };
        photos.push((photo, lacks.into_iter().map(|size| size.edge()).collect()));
    }
    known.retain(|key| key.library != *library);
    known.extend(has);
    Ok(photos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fotela_media::testkit::worker::{FACES, IDENTITY, can};

    fn library(n: u8) -> LibraryId {
        LibraryId::parse(&format!("01JX7ZZZZZZZZZZZZZZZZZZZ{n:02}")).unwrap()
    }

    /// The photo `n` of the first library, which arrived in that order.
    fn photo(n: u8) -> Photo {
        Photo {
            key: Key {
                library: library(1),
                hash: ContentHash::parse(&format!("{n:02x}").repeat(32)).unwrap(),
                orientation: None,
            },
            asset_id: format!("asset-{n}"),
            mime: "image/jpeg".into(),
            bytes: 1000,
            arrived: format!("2026-12-24T00:00:{n:02}Z"),
        }
    }

    fn faces() -> Thing {
        Thing::Faces(FACES.into())
    }

    fn vector() -> Thing {
        Thing::Vector(IDENTITY.into())
    }

    fn both() -> Vec<u32> {
        vec![256, 1440]
    }

    /// Long enough after everything was listed that no photo waits to be seen.
    fn later() -> Instant {
        Instant::now() + LINGER * 2
    }

    fn next(board: &mut Board) -> Option<Sent> {
        board.next(0, &can(), later()).unwrap()
    }

    /// A board where the photos lack both thumbnails, their faces and their vectors.
    fn board(photos: &[u8]) -> Board {
        let mut board = Board::default();
        let now = Instant::now();
        board.photos(&library(1), now, photos.iter().map(|&n| (photo(n), both())).collect());
        let wants = |thing: Thing| Some(photos.iter().map(|&n| (photo(n).key, thing.clone())).collect());
        board.wants(&library(1), Desk::Faces, now, wants(faces()));
        board.wants(&library(1), Desk::Search, now, wants(vector()));
        board
    }

    #[test]
    fn a_photo_is_given_out_once_with_everything_it_lacks_the_last_to_arrive_first() {
        let mut board = board(&[1, 3, 2]);
        let order: Vec<Sent> = std::iter::from_fn(|| next(&mut board)).collect();
        let ids: Vec<&str> = order.iter().map(|s| s.photo.asset_id.as_str()).collect();
        assert_eq!(ids, ["asset-3", "asset-2", "asset-1"]);
        let all = vec![Thing::Thumbnail(256), Thing::Thumbnail(1440), vector(), faces()];
        assert!(order.iter().all(|s| s.things == all));
        let want = order[0].want();
        assert_eq!(want.thumbnails.unwrap().edges, both());
        assert_eq!(want.faces.as_deref(), Some(FACES));
        assert_eq!(want.vector.unwrap().identity, IDENTITY);
    }

    #[test]
    fn only_what_no_worker_makes_is_stuck_and_not_the_rest_of_the_photos() {
        let mut board = board(&[1, 2]);
        let without_faces = Can {
            faces: Vec::new(),
            ..can()
        };
        let usable = [(0, without_faces.clone())];
        assert!(board.is_stuck(&faces(), &usable));
        assert!(!board.is_stuck(&vector(), &usable), "the faces wait, the vectors do not");
        assert!(!board.is_stuck(&faces(), &[(0, without_faces), (1, can())]));
        assert!(
            !board.is_stuck(&Thing::Vector("other-0000000a".into()), &usable),
            "nothing waits for it"
        );
        let of_no_use = Can {
            types: vec!["image/png".into()],
            ..can()
        };
        assert!(board.is_stuck(&vector(), &[(0, of_no_use.clone())]));
        let _out = next(&mut board).unwrap();
        assert!(!board.is_stuck(&vector(), &[(0, of_no_use)]), "one is being looked at");
    }

    #[test]
    fn a_photo_that_has_its_faces_is_sent_for_the_rest_alone() {
        let mut board = board(&[1, 2]);
        let now = Instant::now();
        board.wants(&library(1), Desk::Faces, now, Some(vec![(photo(2).key, faces())]));
        assert!(next(&mut board).unwrap().things.contains(&faces()));
        let one = next(&mut board).unwrap();
        assert_eq!(one.things, [Thing::Thumbnail(256), Thing::Thumbnail(1440), vector()]);
        assert_eq!(next(&mut board), None);
    }

    #[test]
    fn a_worker_is_asked_only_for_what_it_makes() {
        let mut board = board(&[1]);
        let none = |can: Can| {
            let mut board = super::tests::board(&[1]);
            board.next(0, &can, later()).unwrap().is_none()
        };
        assert!(none(Can {
            types: vec!["image/png".into()],
            ..can()
        }));
        assert!(none(Can { max_bytes: 999, ..can() }));
        let behind = Can {
            thumbnails: fotela_core::THUMB_VERSION + 1,
            faces: vec!["sface-0000000b".into()],
            ..can()
        };
        assert_eq!(board.next(0, &behind, later()).unwrap().unwrap().things, [vector()]);
    }

    #[test]
    fn a_new_photo_waits_until_faces_and_search_have_seen_it_but_not_for_long() {
        let mut board = board(&[1]);
        let sent = next(&mut board).unwrap();
        for thing in &sent.things {
            board.deliver(&sent, thing, Came::Nothing);
        }
        board.back(&sent, None);
        let now = Instant::now();
        board.photos(&library(1), now, vec![(photo(2), both()), (photo(1), Vec::new())]);
        let left = board.next(0, &can(), now).unwrap_err();
        assert!(left <= LINGER, "{left:?}");
        // Faces looked since, and does not want it; search lists it, whenever it looked.
        board.wants(&library(1), Desk::Faces, now, Some(Vec::new()));
        assert!(board.next(0, &can(), now).is_err());
        board.wants(&library(1), Desk::Search, now - LINGER, Some(vec![(photo(2).key, vector())]));
        let sent = board.next(0, &can(), now).unwrap().unwrap();
        assert_eq!(sent.things, [Thing::Thumbnail(256), Thing::Thumbnail(1440), vector()]);
        board.returned(&sent);
        board.wants(&library(1), Desk::Search, now - LINGER, Some(Vec::new()));
        assert!(board.next(0, &can(), now).is_err());
        assert!(board.next(0, &can(), now + LINGER).unwrap().is_some(), "waited long enough");
    }

    #[test]
    fn a_result_is_not_asked_for_again_while_it_waits_to_be_stored_nor_by_a_list_read_before() {
        let mut board = board(&[1]);
        let looked = Instant::now();
        let sent = next(&mut board).unwrap();
        board.thumbnail(&sent, &Thing::Thumbnail(256), Instant::now());
        board.deliver(&sent, &faces(), Came::Faces(Vec::new()));
        board.back(&sent, None);
        // Lists made from what was there before.
        board.photos(&library(1), looked, vec![(photo(1), both())]);
        board.wants(&library(1), Desk::Faces, looked, Some(vec![(photo(1).key, faces())]));
        let again = next(&mut board).unwrap();
        assert_eq!(again.things, [Thing::Thumbnail(1440), vector()]);
        board.returned(&again);
        assert_eq!(board.take(Desk::Search), []);
        let taken = board.take(Desk::Faces);
        assert_eq!(taken.len(), 1);
        assert_eq!((&taken[0].key, &taken[0].came), (&photo(1).key, &Came::Faces(Vec::new())));
        assert_eq!(next(&mut board).unwrap().things, again.things, "nor before it lists again");
        // The file was deleted since: a list read later asks again.
        board.photos(&library(1), later(), vec![(photo(1), both())]);
        board.returned(&again);
        assert!(next(&mut board).unwrap().things.contains(&Thing::Thumbnail(256)));
    }

    #[test]
    fn a_result_that_could_not_be_stored_comes_back_and_its_photo_is_not_sent_again_meanwhile() {
        let mut board = board(&[1]);
        let sent = next(&mut board).unwrap();
        for thing in [&vector(), &faces()] {
            board.deliver(&sent, thing, Came::Nothing);
        }
        board.back(&sent, None);
        let taken = board.take(Desk::Search);
        board.put_back(Desk::Search, taken.clone().into_iter());
        // Listed again, as it has no vector yet.
        board.wants(&library(1), Desk::Search, later(), Some(vec![(photo(1).key, vector())]));
        assert!(!next(&mut board).unwrap().things.contains(&vector()));
        assert_eq!(board.take(Desk::Search), taken);
    }

    #[test]
    fn a_photo_two_connections_in_a_row_end_on_is_passed_over_and_its_threads_are_told() {
        let mut board = board(&[1]);
        let first = next(&mut board).unwrap();
        assert!(!board.back(&first, Some(&first.things)));
        // One that ends well in between begins the count again.
        let fine = next(&mut board).unwrap();
        assert!(!board.back(&fine, None));
        for (n, over) in [(1, false), (2, true)] {
            let sent = next(&mut board).unwrap();
            assert_eq!(board.back(&sent, Some(&sent.things)), over, "{n}");
        }
        assert_eq!(next(&mut board), None);
        for desk in [Desk::Faces, Desk::Search] {
            assert!(matches!(board.take(desk).as_slice(), [Delivery { came: Came::Nothing, .. }]));
        }
        board.photos(&library(1), later(), vec![(photo(1), both())]);
        assert_eq!(next(&mut board), None, "not until the server starts again");
        // A thread that forgot, as search does when it changes its model, is told again.
        board.wants(&library(1), Desk::Faces, later(), Some(vec![(photo(1).key, faces())]));
        assert_eq!(next(&mut board), None);
        assert!(matches!(
            board.take(Desk::Faces).as_slice(),
            [Delivery { came: Came::Nothing, .. }]
        ));
    }

    #[test]
    fn a_result_that_fails_twice_is_passed_over_and_the_others_of_the_photo_are_made() {
        let mut board = board(&[1]);
        for code in [Code::Failed, Code::WrongHash] {
            let sent = next(&mut board).unwrap();
            assert!(sent.things.contains(&faces()));
            board.not_made(&sent, &faces(), code);
            board.back(&sent, None);
        }
        let sent = next(&mut board).unwrap();
        assert!(!sent.things.contains(&faces()) && sent.things.contains(&vector()));
        board.not_made(&sent, &vector(), Code::Undecodable);
        board.back(&sent, None);
        assert_eq!(next(&mut board).unwrap().things.len(), 2, "undecodable is for ever");
    }

    #[test]
    fn what_one_worker_cannot_make_is_left_to_another_and_counted_against_nobody() {
        let mut board = board(&[1]);
        let sent = next(&mut board).unwrap();
        for thing in &sent.things {
            board.not_made(&sent, thing, Code::Unsupported);
        }
        board.back(&sent, None);
        assert_eq!(next(&mut board), None);
        assert!(board.lacks_any());
        assert_eq!(board.next(1, &can(), later()).unwrap().unwrap().things, sent.things);
    }

    #[test]
    fn during_a_switch_a_photo_gets_the_vector_of_the_model_in_use_first() {
        let mut board = board(&[1]);
        let new = Thing::Vector("stand-0000000b".into());
        let wants = vec![(photo(1).key, vector()), (photo(1).key, new.clone())];
        board.wants(&library(1), Desk::Search, Instant::now(), Some(wants));
        let mut two = can();
        two.search[0].previous.push("stand-0000000b".into());
        let first = board.next(0, &two, later()).unwrap().unwrap();
        assert!(first.things.contains(&vector()) && !first.things.contains(&new));
        for thing in &first.things {
            board.deliver(&first, thing, Came::Nothing);
        }
        board.back(&first, None);
        let then = board.next(0, &two, later()).unwrap().unwrap();
        assert!(then.things.contains(&new));
    }

    #[test]
    fn a_library_that_went_and_faces_turned_off_are_let_go() {
        let mut board = board(&[1]);
        board.wants(&library(1), Desk::Faces, Instant::now(), None);
        let sent = next(&mut board).unwrap();
        assert!(!sent.things.contains(&faces()));
        board.returned(&sent);
        board.only(&[library(2)]);
        assert!(!board.lacks_any());
        assert_eq!(next(&mut board), None);
    }
}
