//! Asks a storage for everything fotela will need of it, with files of its own that are removed
//! again, and says what it found. "S3-compatible" promises none of this.

use std::io::{self, Cursor, Read};
use std::time::{Duration, Instant};

use ring::rand::{SecureRandom, SystemRandom};

use super::{Cause, Client, Fault, Put, Result, digest, hex};

/// What the names of a check's own folders begin with. One that was killed leaves its folder.
pub(crate) const CHECKS: &str = "fotela-check-";
/// About how much a check sends, and it reads as much again.
pub const SENDS: u64 = 60 << 20;
/// The least a storage takes for a part that is not the last.
const PART: usize = 5 << 20;
const SPEED: usize = 32 << 20;
const AT_ONCE: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grade {
    Good,
    /// Something is missing that fotela can do without.
    Weak,
    /// fotela cannot keep originals there.
    Bad,
}

/// What one question gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub what: &'static str,
    pub grade: Grade,
    /// More about it, or nothing.
    pub detail: String,
    /// For an answer that was a refusal: of what.
    pub cause: Option<Cause>,
}

/// An answer to one question: how good it is, and more about it.
type Told = Result<(Grade, String)>;

fn good() -> Told {
    Ok((Grade::Good, String::new()))
}

fn bad(why: impl Into<String>) -> Told {
    Ok((Grade::Bad, why.into()))
}

struct Check<'a> {
    client: &'a Client,
    folder: String,
    /// How long a listing may take to show what was done.
    late: Duration,
}

fn random(len: usize) -> Vec<u8> {
    let mut bytes = vec![0; len];
    SystemRandom::new().fill(&mut bytes).expect("the system gives random bytes");
    bytes
}

impl Check<'_> {
    fn name(&self, name: &str) -> String {
        format!("{}/{name}", self.folder)
    }

    fn put(&self, name: &str, bytes: &[u8]) -> Result<Put> {
        self.client.put_new(&self.name(name), &mut Cursor::new(bytes))
    }

    /// `len` bytes of the file from `from` on, or as many as there are.
    fn read(&self, name: &str, from: u64, len: usize) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        let reader = self.client.open(&self.name(name), from)?;
        let read = reader.take(len as u64).read_to_end(&mut bytes);
        read.map_err(|e| Fault::Unreachable(e.to_string()))?;
        Ok(bytes)
    }

    fn made_and_read(&self) -> Told {
        let bytes = random(100_000);
        if self.put("one", &bytes)? != Put::Made {
            return bad("a new name counts as taken");
        }
        match self.read("one", 0, usize::MAX)? == bytes {
            true => good(),
            false => bad("other bytes came back"),
        }
    }

    fn not_replaced(&self) -> Told {
        self.put("kept", b"the first")?;
        let put = self.put("kept", b"another")?;
        match (put, self.read("kept", 0, usize::MAX)? == b"the first") {
            (Put::AlreadyThere, true) => good(),
            (_, false) => bad("it was replaced"),
            (Put::Made, true) => bad("it says that it made a file that was there"),
        }
    }

    fn damage(&self) -> Told {
        let (sent, meant) = (random(5000), random(5000));
        let sha256 = digest(&mut Cursor::new(&meant), 0, 5000)?;
        let put = self.client.put_whole(&self.name("damaged"), &mut &sent[..], 5000, &sha256);
        match put {
            Err(Fault::Refused { .. }) if self.client.len(&self.name("damaged"))?.is_none() => good(),
            Err(fault @ Fault::Unreachable(_)) => Err(fault),
            Err(_) => bad("it refused a damaged file and kept it"),
            Ok(_) => bad("it keeps a file whose digest does not fit"),
        }
    }

    fn pieces(&self) -> Told {
        let all = self.read("one", 0, usize::MAX)?;
        match all.get(70_000..71_000) == Some(&self.read("one", 70_000, 1000)?) {
            true => good(),
            false => bad("the piece is another one"),
        }
    }

    fn lengths(&self) -> Told {
        let there = self.client.len(&self.name("one"))?;
        let absent = self.client.len(&self.name("none"))?;
        match (there, absent) {
            (Some(100_000), None) => good(),
            _ => bad(format!("it tells {there:?} for 100000 bytes, and {absent:?} for no file")),
        }
    }

    fn cut_off(&self) -> Told {
        struct Cut(usize);
        impl Read for Cut {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = buf.len().min(self.0);
                self.0 -= n;
                match n {
                    0 => Err(io::Error::other("cut off")),
                    n => {
                        buf[..n].fill(1);
                        Ok(n)
                    }
                }
            }
        }
        let name = self.name("cut");
        let put = self.client.put_whole(&name, &mut Cut(3 << 20), 6 << 20, &hex(&random(32)));
        if !matches!(put, Err(Fault::Local(_) | Fault::Unreachable(_))) {
            return bad(format!("half a file gets the answer {put:?}"));
        }
        // It may need a moment to see that nothing more comes.
        std::thread::sleep(self.late.min(Duration::from_secs(2)));
        match self.client.len(&name)? {
            None => good(),
            Some(len) => bad(format!("{len} bytes of it are there as a file")),
        }
    }

    /// Sends `bytes` in parts up to the last step, and gives the id and the tags.
    fn parts(&self, name: &str, bytes: &[u8]) -> Result<(String, Vec<String>)> {
        let name = self.name(name);
        let id = self.client.start_parts(&name)?;
        let mut tags = Vec::new();
        for (part, n) in bytes.chunks(PART).zip(1..) {
            let sha256 = digest(&mut Cursor::new(part), 0, part.len() as u64)?;
            let len = part.len() as u64;
            tags.push(self.client.put_part(&name, &id, n, &mut &part[..], len, &sha256)?);
        }
        Ok((id, tags))
    }

    fn in_parts(&self) -> Told {
        let bytes = random(PART + 300_000);
        let (id, tags) = self.parts("long", &bytes)?;
        let early = self.client.len(&self.name("long"))?;
        let put = self.client.finish_parts(&self.name("long"), &id, &tags)?;
        if early.is_some() {
            return bad("it shows before its last step");
        }
        let edge = PART as u64 - 500;
        let whole = put == Put::Made && self.client.len(&self.name("long"))? == Some(bytes.len() as u64);
        match whole && self.read("long", edge, 1000)? == bytes[edge as usize..][..1000] {
            true => good(),
            false => bad("it is not put together right"),
        }
    }

    fn parts_do_not_replace(&self) -> Told {
        let name = self.name("kept-long");
        self.put("kept-long", b"the first")?;
        let (id, tags) = self.parts("kept-long", &random(1000))?;
        let put = self.client.finish_parts(&name, &id, &tags);
        let _ = self.client.give_up_parts(&name, &id);
        match (put?, self.read("kept-long", 0, usize::MAX)? == b"the first") {
            (Put::AlreadyThere, true) => good(),
            (_, false) => bad("it was replaced"),
            (Put::Made, true) => bad("it says that it made a file that was there"),
        }
    }

    fn parts_given_up(&self) -> Told {
        let (id, _) = self.parts("never", &random(1000))?;
        let begun = (self.name("never"), id.clone());
        let listed = self.client.unfinished();
        self.client.give_up_parts(&begun.0, &id)?;
        match listed {
            Err(fault @ Fault::Unreachable(_)) => Err(fault),
            Ok(listed) if listed.contains(&begun) => match self.client.unfinished()?.contains(&begun) {
                false => good(),
                true => Ok((Grade::Weak, "parts that were given up are still listed".into())),
            },
            _ => Ok((
                Grade::Weak,
                "it does not list files that were begun, so parts can stay behind after a crash and take room".into(),
            )),
        }
    }

    /// How long until the listing shows `there` as `name` is; `None` when it does not in time.
    fn listed(&self, name: &str, there: bool) -> Result<Option<Duration>> {
        let begun = Instant::now();
        loop {
            let names: Result<Vec<_>> = self.client.list(Some(&self.folder)).collect();
            if names?.iter().any(|(n, _)| *n == self.name(name)) == there {
                return Ok(Some(begun.elapsed()));
            }
            if begun.elapsed() >= self.late {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(500).min(self.late));
        }
    }

    fn deleted(&self) -> Told {
        self.put("short", b"for a moment")?;
        self.client.delete(&self.name("short"))?;
        self.client.delete(&self.name("short"))?;
        match self.client.len(&self.name("short"))? {
            None => good(),
            Some(_) => bad("it is still there"),
        }
    }

    fn listings(&self) -> Told {
        self.put("listed", b"to be listed")?;
        let shown = self.listed("listed", true)?;
        self.client.delete(&self.name("listed"))?;
        let hidden = self.listed("listed", false)?;
        let seconds = |d: Duration| format!("{:.1} s", d.as_secs_f64());
        match (shown, hidden) {
            (Some(shown), Some(hidden)) if shown.max(hidden) < Duration::from_secs(1) => good(),
            (Some(shown), Some(hidden)) => Ok((
                Grade::Good,
                format!(
                    "late: a new file after {}, a deleted one gone after {}",
                    seconds(shown),
                    seconds(hidden)
                ),
            )),
            _ => Ok((
                Grade::Weak,
                format!(
                    "a listing is wrong for more than {}; checking the library asks for each file that seems missing",
                    seconds(self.late)
                ),
            )),
        }
    }

    fn at_once(&self) -> Told {
        let bytes = random(200_000);
        let done = std::thread::scope(|threads| {
            let one = |n: usize| {
                let (name, bytes) = (format!("many-{n}"), &bytes);
                move || Ok::<_, Fault>(self.put(&name, bytes)? == Put::Made && self.read(&name, 0, usize::MAX)? == *bytes)
            };
            let threads: Vec<_> = (0..AT_ONCE).map(|n| threads.spawn(one(n))).collect();
            let joined = threads.into_iter().map(|t| t.join().expect("no thread panics"));
            joined.collect::<Vec<_>>()
        });
        let right = done.iter().filter(|d| matches!(d, Ok(true))).count();
        match (right, done.into_iter().find_map(|d| d.err())) {
            (AT_ONCE, _) => good(),
            (_, None) => bad("other bytes came back"),
            (n, Some(fault)) => Ok((Grade::Weak, format!("{n} of {AT_ONCE} worked: {fault}"))),
        }
    }

    fn speed(&self) -> Told {
        let bytes = random(SPEED);
        let mib = |begun: Instant| (SPEED >> 20) as f64 / begun.elapsed().as_secs_f64();
        let begun = Instant::now();
        self.put("speed", &bytes)?;
        let there = mib(begun);
        let begun = Instant::now();
        match self.read("speed", 0, usize::MAX)? == bytes {
            true => Ok((
                Grade::Good,
                format!("{there:.0} MiB/s there, {:.0} MiB/s back, one file of 32 MiB", mib(begun)),
            )),
            false => bad("other bytes came back"),
        }
    }

    /// Removes all that the check made, as far as it can.
    fn tidy(&self) -> Result<()> {
        for (name, id) in self.client.unfinished().unwrap_or_default() {
            if name.starts_with(&self.name("")) {
                self.client.give_up_parts(&name, &id)?;
            }
        }
        let many = (0..AT_ONCE).map(|n| format!("many-{n}"));
        let names = [
            "one",
            "kept",
            "kept-long",
            "damaged",
            "cut",
            "long",
            "never",
            "short",
            "listed",
            "speed",
        ];
        for name in names.map(str::to_owned).into_iter().chain(many) {
            self.client.delete(&self.name(&name))?;
        }
        Ok(())
    }
}

type Question = (&'static str, fn(&Check) -> Told);

const KEEPS: Question = ("A file that is there is not replaced", |c| c.not_replaced());
const KEEPS_LARGE: Question = ("A large file does not replace one that is there", |c| {
    c.parts_do_not_replace()
});

const QUESTIONS: &[Question] = &[
    ("A file is made and read back", |c| c.made_and_read()),
    KEEPS,
    ("A file damaged on the way is refused", |c| c.damage()),
    ("A piece is read from the middle of a file", |c| c.pieces()),
    ("The length of a file is told, and that one is absent", |c| c.lengths()),
    ("A file cut off half way leaves nothing", |c| c.cut_off()),
    ("A large file is sent in parts", |c| c.in_parts()),
    KEEPS_LARGE,
    ("Parts of a file that is given up are found and removed", |c| {
        c.parts_given_up()
    }),
    ("A file is deleted, and deleting it again is no error", |c| c.deleted()),
    ("Files are listed", |c| c.listings()),
    ("Eight files at once", |c| c.at_once()),
    ("Speed", |c| c.speed()),
];

/// Asks one question after the other and hands each finding to `say`. Ends when the storage lets
/// nobody in with this key, and at the first fault that is no answer; what was made is removed in any case, and an error of that is told last.
pub fn check(client: &Client, late: Duration, say: &mut dyn FnMut(Finding)) -> Result<()> {
    ask_all(client, late, QUESTIONS, say)
}

/// Asks in a few seconds the one thing that sending originals into a folder others may have relies
/// on. The answer, where the storage does not do it.
pub fn check_that_none_is_replaced(client: &Client) -> Result<Option<Finding>> {
    let mut wrong = None;
    ask_all(client, Duration::ZERO, &[KEEPS, KEEPS_LARGE], &mut |found| {
        if found.grade == Grade::Bad {
            wrong.get_or_insert(found);
        }
    })?;
    Ok(wrong)
}

fn ask_all(client: &Client, late: Duration, questions: &[Question], say: &mut dyn FnMut(Finding)) -> Result<()> {
    let check = Check {
        client,
        folder: format!("{CHECKS}{}", hex(&random(6))),
        late,
    };
    // A wrong key or bucket says nothing about the storage, and would fail every question.
    client.list(Some(&check.folder)).next().transpose()?;
    let asked = questions.iter().try_for_each(|(what, ask)| {
        let mut cause = None;
        let (grade, detail) = match ask(&check) {
            Err(fault @ (Fault::Refused { .. } | Fault::Missing | Fault::Strange(_))) => {
                cause = Cause::of(&fault);
                (Grade::Bad, fault.to_string())
            }
            other => other?,
        };
        say(Finding {
            what,
            grade,
            detail,
            cause,
        });
        Ok(())
    });
    asked.and(check.tidy())
}
