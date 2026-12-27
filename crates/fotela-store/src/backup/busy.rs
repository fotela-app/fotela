//! One program at a time in a backup folder's copies of originals.
//!
//! Two computers may share the folder, where a lock of the operating system says nothing. So
//! `originals/.busy/` has numbered files, `1`, `2` and so on, each made only where none is: the
//! highest says who works there. It is free once it says `done`, or once nobody has written it
//! for a while.

use crate::fsutil::{create_dirs, io_err, remove_optional, sync_dir};
use crate::s3::hex;
use crate::{Result, StoreError};
use ring::rand::{SecureRandom, SystemRandom};
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CLOCK: &str = "clock-";
const DONE: &str = "done\n";
const ROUNDS: u32 = 5;

/// What became of asking for the folder's copies.
pub enum Taken {
    Got(Busy),
    Held(Held),
}

/// Who works in them now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// `backup`, `prune`…; empty when it cannot be read.
    pub what: String,
    /// Unix seconds.
    pub since: Option<i64>,
}

/// The claim. Given back when dropped.
pub struct Busy {
    dir: PathBuf,
    number: u64,
    word: String,
    beat: Option<(Sender<()>, JoinHandle<()>)>,
}

#[derive(Debug, Clone, Copy)]
struct Timing {
    /// How often the holder writes its file again.
    beat: Duration,
    /// How long a file may go unwritten before its holder counts as gone.
    lapse: Duration,
}

impl Busy {
    /// `folder` is the backup folder; `originals/.busy/` is made in it if needed.
    pub fn take(folder: &Path, what: &str) -> Result<Taken> {
        let timing = Timing {
            beat: Duration::from_secs(60),
            lapse: Duration::from_secs(600),
        };
        take_with(folder, what, timing)
    }

    /// The time by the clock of the folder's disk, which dates its files.
    pub fn now(&self) -> Result<SystemTime> {
        disk_now(&self.dir)
    }

    /// Whether it is still this one's: asks the disk each time.
    pub fn is_ours(&self) -> Result<bool> {
        if highest(&self.dir)? != self.number {
            return Ok(false);
        }
        let text = read(&self.dir.join(self.number.to_string()))?;
        Ok(text.is_some_and(|t| t.lines().next() == Some(self.word.as_str())))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        if let Some((stop, thread)) = self.beat.take() {
            drop(stop);
            let _ = thread.join();
        }
        // If this fails the file lapses, as that of a program that was killed does.
        if matches!(self.is_ours(), Ok(true)) {
            let path = self.dir.join(self.number.to_string());
            let _ = File::options().write(true).open(path).and_then(|mut f| {
                f.write_all(DONE.as_bytes())?;
                f.set_len(DONE.len() as u64)?;
                f.sync_all()
            });
        }
    }
}

fn take_with(folder: &Path, what: &str, timing: Timing) -> Result<Taken> {
    // Never made here: one that is missing is a disk that is not there.
    fs::read_dir(folder).map_err(io_err(folder))?;
    let dir = folder.join("originals").join(".busy");
    create_dirs(&dir, true)?;
    let word = random_word(16)?;
    let mut held = Held {
        what: String::new(),
        since: None,
    };
    for _ in 0..ROUNDS {
        let number = highest(&dir)?;
        let path = dir.join(number.to_string());
        let found = match number {
            0 => None,
            _ => match fs::metadata(&path).and_then(|m| m.modified()) {
                // What cannot be read is somebody just writing.
                Ok(written) => Some((written, read(&path).ok().flatten().unwrap_or_default())),
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(io_err(&path)(e)),
            },
        };
        let now = disk_now(&dir)?;
        if let Some((written, text)) = found {
            held = held_by(&text);
            if !text.starts_with(DONE) && !older(written, now, timing.lapse) {
                return Ok(Taken::Held(held));
            }
        }
        let since = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let content = format!("{word}\n{what}\n{since}\n");
        if try_number(&dir, number + 1, &content)? {
            tidy(&dir, number + 1, timing.lapse);
            let beat = start_beat(dir.join((number + 1).to_string()), content, timing.beat)?;
            return Ok(Taken::Got(Busy {
                dir,
                number: number + 1,
                word,
                beat: Some(beat),
            }));
        }
    }
    Ok(Taken::Held(held))
}

/// Makes file `number` and says whether that won the claim.
fn try_number(dir: &Path, number: u64, content: &str) -> Result<bool> {
    let path = dir.join(number.to_string());
    let mut file = match File::options().write(true).create_new(true).open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(io_err(&path)(e)),
    };
    let written = file.write_all(content.as_bytes()).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written.map_err(io_err(&path)).and_then(|()| sync_dir(dir)) {
        // A full disk: left there, it would keep everybody waiting until it lapses.
        let _ = fs::remove_file(&path);
        return Err(e);
    }
    // Listed again: a slow program may make a number that was used and removed long ago.
    if highest(dir)? != number {
        remove_optional(&path)?;
        return Ok(false);
    }
    Ok(true)
}

/// The highest number there is a file of; 0 when there is none.
fn highest(dir: &Path) -> Result<u64> {
    let mut highest = 0;
    for entry in fs::read_dir(dir).map_err(io_err(dir))? {
        let name = entry.map_err(io_err(dir))?.file_name();
        if let Some(number) = name.to_str().and_then(number_of) {
            highest = highest.max(number);
        }
    }
    Ok(highest)
}

fn number_of(name: &str) -> Option<u64> {
    name.parse::<u64>().ok().filter(|n| *n > 0 && n.to_string() == name)
}

fn read(path: &Path) -> Result<Option<String>> {
    let bytes = crate::fsutil::read_optional(path)?;
    Ok(bytes.map(|b| String::from_utf8_lossy(&b).into_owned()))
}

fn held_by(text: &str) -> Held {
    let mut lines = text.lines().skip(1);
    Held {
        what: lines.next().unwrap_or_default().to_owned(),
        since: lines.next().and_then(|line| line.parse().ok()),
    }
}

/// The time by the disk's clock, which may be a server's and differ from this computer's: what a
/// file made just now says.
fn disk_now(dir: &Path) -> Result<SystemTime> {
    let path = dir.join(format!("{CLOCK}{}", random_word(8)?));
    let file = File::options()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(io_err(&path))?;
    let now = file.metadata().and_then(|m| m.modified()).map_err(io_err(&path));
    drop(file);
    let _ = fs::remove_file(&path);
    now
}

fn older(written: SystemTime, now: SystemTime, lapse: Duration) -> bool {
    now.duration_since(written).is_ok_and(|age| age > lapse)
}

/// Removes the numbers below the one that was won, and the clock files that were left behind.
/// What cannot be removed stays.
fn tidy(dir: &Path, won: u64, lapse: Duration) {
    let modified = |path: &Path| fs::metadata(path).and_then(|m| m.modified()).ok();
    let now = modified(&dir.join(won.to_string()));
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let left_over = match number_of(name) {
            Some(number) => number < won,
            None => {
                name.starts_with(CLOCK)
                    && (now.zip(modified(&entry.path()))).is_some_and(|(now, written)| older(written, now, lapse))
            }
        };
        if left_over {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn start_beat(path: PathBuf, content: String, beat: Duration) -> Result<(Sender<()>, JoinHandle<()>)> {
    let (stop, stopped) = mpsc::channel();
    let thread = thread::Builder::new()
        .spawn(move || {
            while stopped.recv_timeout(beat) == Err(RecvTimeoutError::Timeout) {
                // Never `create` or `truncate`: a removed file stays removed, and a reader never
                // sees an empty one. `is_ours` tells what an error here would.
                let _ = File::options()
                    .write(true)
                    .open(&path)
                    .and_then(|mut f| f.write_all(content.as_bytes()));
            }
        })
        .map_err(|e| StoreError::Other(format!("no thread can be started: {e}")))?;
    Ok((stop, thread))
}

fn random_word(bytes: usize) -> Result<String> {
    let mut word = vec![0; bytes];
    (SystemRandom::new().fill(&mut word)).map_err(|_| StoreError::Other("the system gives no random bytes".into()))?;
    Ok(hex(&word))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    const LONG: Timing = Timing {
        beat: Duration::from_secs(60),
        lapse: Duration::from_secs(600),
    };

    fn busy_dir(folder: &Path) -> PathBuf {
        folder.join("originals").join(".busy")
    }

    fn got(folder: &Path, what: &str, timing: Timing) -> Busy {
        match take_with(folder, what, timing).unwrap() {
            Taken::Got(busy) => busy,
            Taken::Held(held) => panic!("held: {held:?}"),
        }
    }

    fn held(folder: &Path, timing: Timing) -> Held {
        match take_with(folder, "prune", timing).unwrap() {
            Taken::Got(_) => panic!("got it"),
            Taken::Held(held) => held,
        }
    }

    fn age(path: &Path, seconds: u64) {
        let file = File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(seconds)).unwrap();
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = (fs::read_dir(dir).unwrap())
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn whoever_comes_second_is_told_what_works_there_and_since_when() {
        let folder = tempfile::tempdir().unwrap();
        let _first = got(folder.path(), "backup", LONG);
        let second = held(folder.path(), LONG);
        assert_eq!(second.what, "backup");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        assert!((now - second.since.unwrap()).abs() < 60, "{second:?}");
    }

    #[test]
    fn once_given_back_the_next_number_is_taken_and_the_highest_file_stays() {
        let folder = tempfile::tempdir().unwrap();
        let dir = busy_dir(folder.path());
        drop(got(folder.path(), "backup", LONG));
        assert_eq!(names(&dir), ["1"]);
        assert_eq!(fs::read_to_string(dir.join("1")).unwrap(), "done\n");
        drop(got(folder.path(), "prune", LONG));
        assert_eq!(names(&dir), ["2"]);
        assert_eq!(fs::read_to_string(dir.join("2")).unwrap(), "done\n");
    }

    #[test]
    fn one_that_was_not_written_for_ten_minutes_is_taken_over_and_its_holder_notices() {
        let folder = tempfile::tempdir().unwrap();
        let dir = busy_dir(folder.path());
        let Taken::Got(first) = Busy::take(folder.path(), "backup").unwrap() else {
            panic!("held")
        };
        age(&dir.join("1"), 590);
        assert!(matches!(Busy::take(folder.path(), "prune").unwrap(), Taken::Held(_)));
        assert!(first.is_ours().unwrap());
        age(&dir.join("1"), 610);
        let Taken::Got(second) = Busy::take(folder.path(), "prune").unwrap() else {
            panic!("held")
        };
        assert!(!first.is_ours().unwrap());
        assert!(second.is_ours().unwrap());
    }

    #[test]
    fn of_eight_that_take_a_stale_one_at_once_one_gets_it() {
        for _ in 0..50 {
            let folder = tempfile::tempdir().unwrap();
            let dir = busy_dir(folder.path());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("1"), format!("{}\nbackup\n1\n", "0".repeat(32))).unwrap();
            age(&dir.join("1"), 610);
            let barrier = Barrier::new(8);
            // All are kept until counted: one given back would rightly be taken again.
            let taken: Vec<Taken> = thread::scope(|scope| {
                let threads: Vec<_> = (0..8)
                    .map(|_| {
                        scope.spawn(|| {
                            barrier.wait();
                            take_with(folder.path(), "backup", LONG).unwrap()
                        })
                    })
                    .collect();
                threads.into_iter().map(|t| t.join().unwrap()).collect()
            });
            let won = taken.iter().filter(|t| matches!(t, Taken::Got(_))).count();
            assert_eq!(won, 1);
        }
    }

    #[test]
    fn a_number_that_was_used_and_removed_is_not_won_again() {
        let folder = tempfile::tempdir().unwrap();
        let dir = busy_dir(folder.path());
        fs::create_dir_all(&dir).unwrap();
        // 1 to 4 were used and removed; a program that listed long ago still wants 3.
        fs::write(dir.join("5"), DONE).unwrap();
        assert!(!try_number(&dir, 3, "slow\n").unwrap());
        assert_eq!(names(&dir), ["5"]);
        assert_eq!(fs::read_to_string(dir.join("5")).unwrap(), DONE);
    }

    #[test]
    fn a_holder_that_lost_it_writes_neither_a_beat_nor_done() {
        let quick = Timing {
            beat: Duration::from_millis(10),
            lapse: Duration::from_secs(600),
        };
        // Taken over, and the old file removed: no beat makes it again.
        let folder = tempfile::tempdir().unwrap();
        let dir = busy_dir(folder.path());
        let first = got(folder.path(), "backup", quick);
        fs::remove_file(dir.join("1")).unwrap();
        fs::write(dir.join("2"), "another\nprune\n1\n").unwrap();
        thread::sleep(Duration::from_millis(100));
        assert!(!first.is_ours().unwrap());
        drop(first);
        assert_eq!(names(&dir), ["2"]);
        assert_eq!(fs::read_to_string(dir.join("2")).unwrap(), "another\nprune\n1\n");

        // Taken over, and the old file could not be removed: it is not marked done.
        let folder = tempfile::tempdir().unwrap();
        let dir = busy_dir(folder.path());
        let first = got(folder.path(), "backup", quick);
        let before = fs::read_to_string(dir.join("1")).unwrap();
        fs::write(dir.join("2"), "another\nprune\n1\n").unwrap();
        drop(first);
        assert_eq!(fs::read_to_string(dir.join("1")).unwrap(), before);
        assert_eq!(fs::read_to_string(dir.join("2")).unwrap(), "another\nprune\n1\n");
    }

    #[test]
    fn a_folder_that_is_not_there_is_not_made() {
        let disk = tempfile::tempdir().unwrap();
        let folder = disk.path().join("backup");
        assert!(Busy::take(&folder, "backup").is_err());
        assert!(!folder.exists());
    }

    #[test]
    fn a_beat_keeps_it() {
        let quick = Timing {
            beat: Duration::from_millis(20),
            lapse: Duration::from_millis(1500),
        };
        let folder = tempfile::tempdir().unwrap();
        let first = got(folder.path(), "backup", quick);
        thread::sleep(Duration::from_millis(2000));
        assert_eq!(held(folder.path(), quick).what, "backup");
        assert!(first.is_ours().unwrap());
    }

    #[test]
    fn a_file_with_nothing_in_it_yet_is_held() {
        let folder = tempfile::tempdir().unwrap();
        let dir = busy_dir(folder.path());
        fs::create_dir_all(&dir).unwrap();
        File::create(dir.join("1")).unwrap();
        let nobody = Held {
            what: String::new(),
            since: None,
        };
        assert_eq!(held(folder.path(), LONG), nobody);
        assert_eq!(names(&dir), ["1"]);
        age(&dir.join("1"), 610);
        got(folder.path(), "backup", LONG);
    }
}
