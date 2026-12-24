//! The messages between fotela and a photo worker.
//!
//! fotela connects to the worker, says who it is, and sends one photo at a
//! time with what it wants made from it: thumbnails, faces, a search vector.
//! Each message is one line of JSON, at most [`MAX_LINE`] bytes; the bytes
//! some of them announce follow the line. `docs/reference/worker-protocol.md`
//! says the same for somebody who writes a worker or a client in another
//! language.
//!
//! A field a reader does not know is passed over, so that one can be added
//! without a new [`PROTOCOL`]. A message, credential or result it does not
//! know is refused.

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The version of these messages. Another one only when an older reader would
/// misunderstand a message.
pub const PROTOCOL: u32 = 1;

/// The longest line, its newline included.
pub const MAX_LINE: usize = 64 << 10;
/// The longest first line, read before it is known who sent it.
pub const MAX_HELLO: usize = 4 << 10;
/// The largest original. A worker may take less ([`Can::max_bytes`]).
pub const MAX_ORIGINAL: u64 = 1 << 30;
/// The largest result.
pub const MAX_RESULT: u64 = 16 << 20;
/// The most thumbnails in one job.
pub const MAX_THUMBNAILS: usize = 4;
/// The largest longer edge of a thumbnail.
pub const MAX_EDGE: u32 = 4096;
/// The most entries in a list of [`Can`].
pub const MAX_LISTED: usize = 64;

/// How long the encrypted connection and the [`Hello`] together may take.
pub const HELLO_WITHIN: Duration = Duration::from_secs(10);
/// How long a household keeps a place that another one waits for.
pub const TURN: Duration = Duration::from_secs(60);

/// What fotela sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "message", rename_all = "snake_case")]
pub enum ToWorker {
    Hello(Hello),
    /// [`Job::bytes`] bytes follow: the original.
    Job(Job),
}

/// The first line of a connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    pub credential: Credential,
}

/// Who asks. A worker refuses a kind it does not know.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Credential {
    /// The token of a household's pairing code: 32 lower-case hexadecimal
    /// digits.
    Token { token: String },
}

/// Never with the token.
impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Credential::Token { .. } => f.write_str("Token(…)"),
        }
    }
}

/// One photo, and what to make from it. It says nothing of where the photo is
/// kept, what it is called, or whose it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    /// The type fotela found from the content, such as `image/jpeg`.
    pub mime: String,
    /// The EXIF orientation, 1 to 8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<u32>,
    /// Width and height as stored, before the orientation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
    pub bytes: u64,
    /// The BLAKE3 hash of the bytes, 64 lower-case hexadecimal digits.
    pub hash: String,
    pub want: Want,
}

/// What to make, each under the version fotela asked for and no other.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Want {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnails: Option<Thumbnails>,
    /// A face model's version, such as `sface-d7911c85`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faces: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector: Option<Vector>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thumbnails {
    pub version: u32,
    /// The longer edge of each, in the order they are to be sent back.
    pub edges: Vec<u32>,
}

/// A search vector, by what it depends on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vector {
    /// The identity of a search model, such as `eg2-1a2b3c4d`.
    pub identity: String,
    /// The version of the decoding the vector is made from.
    pub pixels: u8,
}

/// What a worker sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "message", rename_all = "snake_case")]
pub enum FromWorker {
    /// The answer to [`Hello`].
    Welcome(Welcome),
    /// One result; `bytes` bytes follow.
    Made { result: Made, bytes: u64 },
    /// One result there will not be.
    NotMade { what: What, code: Code },
    /// The job has ended: everything it wanted was made or not made.
    Done {
        /// The connection ends now, because another household waits: connect
        /// again for the next photo.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        leave: bool,
    },
    /// In place of a [`Welcome`], or of what is left of a job. The connection
    /// ends.
    Error {
        code: Code,
        /// With [`Code::Busy`]: how long to wait before asking again.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seconds: Option<u32>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Welcome {
    /// The version this connection goes on in, at most the one asked for.
    pub protocol: u32,
    /// The worker's own version, for people.
    pub worker: String,
    pub can: Can,
}

/// What a worker can do. It says what works, not what is configured.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Can {
    /// The types it can decode.
    pub types: Vec<String>,
    pub max_bytes: u64,
    /// The version of the thumbnails it makes.
    pub thumbnails: u32,
    /// The version of the decoding a search vector is made from.
    pub pixels: u8,
    /// The versions of its face models.
    #[serde(default)]
    pub faces: Vec<String>,
    #[serde(default)]
    pub search: Vec<Pack>,
}

/// A search model on a worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pack {
    pub id: String,
    /// The numbers in a vector.
    pub dim: u32,
    pub identity: String,
    /// Identities from before that it can still make vectors under.
    #[serde(default)]
    pub previous: Vec<String>,
}

/// What was made, and under which version. The bytes are those of
/// `docs/reference/worker-protocol.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Made {
    /// A JPEG.
    Thumbnail {
        edge: u32,
        version: u32,
        /// Made by a decoder that cannot hand over the colour profile: to be
        /// shown, not kept.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        provisional: bool,
    },
    Faces {
        version: String,
    },
    Vector {
        identity: String,
        pixels: u8,
    },
}

/// Which result, without its version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum What {
    Thumbnail { edge: u32 },
    Faces,
    Vector,
}

impl Made {
    pub fn what(&self) -> What {
        match self {
            Made::Thumbnail { edge, .. } => What::Thumbnail { edge: *edge },
            Made::Faces { .. } => What::Faces,
            Made::Vector { .. } => What::Vector,
        }
    }
}

/// Why something was not done. Never with more: a decoder's own words may
/// quote the photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "&'static str")]
pub enum Code {
    /// Every place is taken; `seconds` says when to ask again.
    Busy,
    /// The credential is not one of this worker's, or the message is not one
    /// it takes.
    Refused,
    /// The worker does not speak the version asked for.
    Protocol,
    /// The worker cannot read this type, or has no such version or model.
    Unsupported,
    /// No picture can be made of the photo.
    Undecodable,
    /// The original is larger than the worker takes.
    TooLarge,
    /// The bytes received are not those announced.
    WrongHash,
    /// Anything else, and any code a reader does not know.
    Failed,
}

impl Code {
    pub const ALL: [Code; 8] = [
        Code::Busy,
        Code::Refused,
        Code::Protocol,
        Code::Unsupported,
        Code::Undecodable,
        Code::TooLarge,
        Code::WrongHash,
        Code::Failed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Code::Busy => "busy",
            Code::Refused => "refused",
            Code::Protocol => "protocol",
            Code::Unsupported => "unsupported",
            Code::Undecodable => "undecodable",
            Code::TooLarge => "too_large",
            Code::WrongHash => "wrong_hash",
            Code::Failed => "failed",
        }
    }

    /// Whether the same worker would say the same of the photo again. After
    /// any other code it is worth another try.
    pub fn is_of_the_photo(self) -> bool {
        matches!(self, Code::Unsupported | Code::Undecodable | Code::TooLarge)
    }
}

impl From<String> for Code {
    fn from(code: String) -> Code {
        Code::ALL.into_iter().find(|c| c.as_str() == code).unwrap_or(Code::Failed)
    }
}

impl From<Code> for &'static str {
    fn from(code: Code) -> &'static str {
        code.as_str()
    }
}

impl Want {
    /// The results wanted, in the order they are sent back.
    pub fn each(&self) -> Vec<What> {
        let edges = self.thumbnails.iter().flat_map(|t| &t.edges);
        let mut all: Vec<What> = edges.map(|&edge| What::Thumbnail { edge }).collect();
        all.extend(self.vector.is_some().then_some(What::Vector));
        all.extend(self.faces.is_some().then_some(What::Faces));
        all
    }

    /// Whether `made` is a result that was asked for, under the version it was
    /// asked for.
    pub fn includes(&self, made: &Made) -> bool {
        match made {
            Made::Thumbnail { edge, version, .. } => {
                (self.thumbnails.as_ref()).is_some_and(|t| t.version == *version && t.edges.contains(edge))
            }
            Made::Faces { version } => self.faces.as_ref() == Some(version),
            Made::Vector { identity, pixels } => {
                (self.vector.as_ref()).is_some_and(|v| v.identity == *identity && v.pixels == *pixels)
            }
        }
    }
}

impl Job {
    /// Whether it is within the limits and says what it must: checked before
    /// anything is read or started for it.
    pub fn check(&self) -> Result<(), Code> {
        if self.bytes > MAX_ORIGINAL {
            return Err(Code::TooLarge);
        }
        let hash = self.hash.len() == 64 && self.hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        let edges = self.want.thumbnails.as_ref().map_or(&[][..], |t| &t.edges);
        let distinct = (edges.iter().enumerate()).all(|(i, e)| !edges[..i].contains(e));
        let versions = [self.want.faces.as_ref(), self.want.vector.as_ref().map(|v| &v.identity)];
        let good = self.bytes > 0
            && hash
            && is_name(&self.mime)
            && self.orientation.is_none_or(|o| (1..=8).contains(&o))
            && edges.len() <= MAX_THUMBNAILS
            && edges.iter().all(|e| (1..=MAX_EDGE).contains(e))
            && distinct
            && versions.into_iter().flatten().all(|v| is_name(v))
            && !self.want.each().is_empty();
        if good { Ok(()) } else { Err(Code::Refused) }
    }
}

impl Can {
    /// Whether its lists and names are within the limits.
    pub fn is_sound(&self) -> bool {
        let names = |list: &[String]| list.len() <= MAX_LISTED && list.iter().all(|n| is_name(n));
        names(&self.types)
            && names(&self.faces)
            && self.search.len() <= MAX_LISTED
            && (self.search.iter()).all(|p| is_name(&p.id) && is_name(&p.identity) && names(&p.previous) && p.dim > 0)
    }
}

/// Whether `name` can be a type, a version or an identity: 1 to 100 letters,
/// digits and `-` `_` `.` `/` `+`.
pub fn is_name(name: &str) -> bool {
    (1..=100).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./+".contains(&b))
}

#[cfg(test)]
mod tests;
