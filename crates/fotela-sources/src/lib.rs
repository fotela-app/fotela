//! A source reads a library out of another photo service and describes its photos.
//!
//! A source describes and hands over bytes; it is given nothing to write to the library with.
//! This crate depends on `fotela-protocol` and on no other crate of fotela, so that this is the
//! compiler's business and not a reviewer's.

pub mod example;
pub mod takeout;

/// A source's name for itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct About {
    /// Short, `[a-z0-9-]`, never changes: what it recorded is found again by it.
    pub id: &'static str,
    /// What people call the service: "Google Photos".
    pub service: &'static str,
}

/// One source people are offered.
pub struct Entry {
    /// The source's name, known without opening anything.
    pub about: About,
    /// A source reading the export in this folder. Looks at nothing yet: `Source::look` does.
    pub open: fn(&std::path::Path) -> Box<dyn Source>,
}

/// Every source people are offered. The example is not among them.
pub const OFFERED: &[Entry] = &[Entry {
    about: takeout::ABOUT,
    open: |folder| Box::new(takeout::Takeout::new(folder)),
}];

/// Where a folder goes that is no export: a source that refuses one ends its sentence with this.
pub const PLAIN_FOLDER: &str = "A folder of photos belongs in a watched folder or an external library";

/// One export being read: `look` once, then `next` until it is empty, `open` for the bytes.
pub trait Source: Send {
    /// The source's name for itself.
    fn about(&self) -> About;
    /// Whether this is what it should be, and what of it cannot come along. Called once, first.
    fn look(&mut self) -> Result<Overview, Stop>;
    /// The next photos, in the source's own order, a few hundred or a folder at a time; an empty list when nothing is left.
    fn next(&mut self) -> Result<Vec<Item>, Stop>;
    /// The bytes of one file, from the start. May be called more than once for one file.
    fn open(&self, file: &FileRef) -> Result<Box<dyn std::io::Read + Send + '_>, Trouble>;
}

/// What a look at the export found, before anything is taken in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overview {
    /// Sentences for the person: what cannot come along.
    pub notes: Vec<String>,
}

/// One thing a source says.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A photo and all that is known of it so far.
    Photo(Found),
    /// More about the photo with this key.
    More { key: String, given: Given },
    /// A sentence for the person: what cannot come along, known only now.
    Note(String),
}

/// Nothing more can be had from the source, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop(pub String);

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Stop {}

/// Why a file cannot be had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// Only this file cannot be had.
    This(String),
    /// Nothing more can be had.
    Stop(Stop),
}

/// One photo of the source.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// The source's own id for the photo, unique in the source.
    pub key: String,
    /// A picture or a video, or a picture and its Live Photo video.
    pub files: Vec<FileRef>,
    /// What the source says about it.
    pub given: Given,
    /// Why the source leaves it out; it is then counted and not imported.
    pub left_out: Option<String>,
}

/// One file of the source, not yet read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileRef {
    /// The source's own id for the file, unique in the source: names repeat.
    pub id: String,
    /// The file's name, without folders.
    pub name: String,
    /// Its length in bytes.
    pub size: u64,
}

/// What a source knows about a photo beside its bytes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Given {
    /// When it was taken.
    pub taken: Option<Taken>,
    /// The words written under it.
    pub description: Option<String>,
    /// Where it was taken.
    pub place: Option<fotela_protocol::Gps>,
    /// Marked as liked.
    pub favorite: bool,
    /// 1 to 5.
    pub rating: Option<u8>,
    /// Its labels.
    pub tags: Vec<String>,
    /// The albums it is in.
    pub albums: Vec<AlbumRef>,
    /// People in the photo, by name only.
    pub names: Vec<String>,
}

/// When a photo was taken, as far as the source knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taken {
    /// The time itself.
    pub when: When,
    /// A tag that says why the time is doubtful.
    pub doubt: Option<String>,
}

/// The two ways a source can tell a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum When {
    /// What the clock showed at the place.
    Local(fotela_protocol::LocalDateTime),
    /// Unix seconds, the place's clock not known.
    Moment(i64),
}

/// An album a photo is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumRef {
    /// The source's own id for the album.
    pub key: String,
    /// The album's name, as people see it.
    pub title: String,
}
