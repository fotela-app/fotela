//! How the storage does, from what became of every request to it.

use super::Fault;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// Reads one after the other that fail before the storage counts as away.
const IN_A_ROW: usize = 3;
/// Failures among others are looked at for this long.
const LATELY: Duration = Duration::from_secs(15 * 60);
/// So many troubles, and at least one for ten requests, are worth a word.
const OFTEN: usize = 5;
const KEPT: usize = 1000;

/// What a storage that cannot be used is told as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// No answer, or only that it cannot at the moment.
    NoAnswer,
    /// It does not take the key, or the key may not do this.
    Key,
    NoBucket,
    Full,
    /// Its clock and the one here are too far apart.
    Clock,
    /// It answers as no S3 does.
    Strange,
}

impl Cause {
    /// None when it says nothing of the storage.
    pub fn of(fault: &Fault) -> Option<Self> {
        Some(match fault {
            // A piece after the end of a file, which is an answer.
            Fault::Missing | Fault::Local(_) | Fault::Refused { status: 416, .. } => return None,
            Fault::Unreachable(_) => Cause::NoAnswer,
            Fault::Strange(_) => Cause::Strange,
            Fault::Refused { status, code, .. } => match (status, code.as_str()) {
                (_, "RequestTimeTooSkewed") => Cause::Clock,
                (_, "NoSuchBucket") => Cause::NoBucket,
                (507, _) => Cause::Full,
                (_, code) if code.contains("Quota") || code.contains("StorageFull") => Cause::Full,
                (401 | 403, _) => Cause::Key,
                _ => Cause::Strange,
            },
        })
    }
}

/// What is wrong with the storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ill {
    pub cause: Cause,
    /// It answers other requests: not away, and failing often.
    pub at_times: bool,
    /// The newest failure in words.
    pub why: String,
    pub since: SystemTime,
}

/// What a request was for. A key may be allowed one of these and not another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    Read,
    Store,
    Delete,
}

struct Failure {
    cause: Cause,
    why: String,
    at: SystemTime,
}

/// One request that was answered, or a failure.
struct Asked {
    then: Instant,
    /// Set for the first of failures that came one after the other: a long outage is one trouble
    /// and not many.
    began: Option<SystemTime>,
}

#[derive(Default)]
struct Kept {
    /// The newest last.
    lately: VecDeque<Asked>,
    in_a_row: usize,
    /// When the failures one after the other began.
    began: Option<SystemTime>,
    newest: Option<Failure>,
    /// When it last answered again after so many failures that it was away.
    back: Option<Instant>,
}

impl Kept {
    fn note(&mut self, failed: Option<Failure>, now: Instant) {
        let old = |asked: &Asked| now.duration_since(asked.then) > LATELY;
        while self.lately.len() >= KEPT || self.lately.front().is_some_and(old) {
            self.lately.pop_front();
        }
        let first = failed.as_ref().filter(|_| self.in_a_row == 0).map(|failure| failure.at);
        self.lately.push_back(Asked { then: now, began: first });
        match failed {
            Some(failure) => {
                self.in_a_row += 1;
                self.began.get_or_insert(failure.at);
                self.newest = Some(failure);
            }
            None => {
                if self.in_a_row >= IN_A_ROW {
                    self.back = Some(now);
                }
                (self.in_a_row, self.began) = (0, None);
            }
        }
    }

    fn ill(&self, now: Instant) -> Option<Ill> {
        let newest = self.newest.as_ref()?;
        let ill = |at_times, since| Ill {
            cause: newest.cause,
            at_times,
            why: newest.why.clone(),
            since,
        };
        // Until it answers again, however long nobody asks.
        if self.in_a_row >= IN_A_ROW {
            return Some(ill(false, self.began.unwrap_or(newest.at)));
        }
        let lately = || self.lately.iter().filter(|asked| now.duration_since(asked.then) <= LATELY);
        let troubles = lately().filter_map(|asked| asked.began);
        let count = troubles.clone().count();
        (count >= OFTEN && count * 10 >= lately().count()).then(|| ill(true, troubles.min().unwrap_or(newest.at)))
    }
}

#[derive(Default)]
pub(crate) struct Health(Mutex<[Kept; 3]>);

impl Health {
    /// Remembers what became of a request.
    pub fn note<T>(&self, of: Use, outcome: &super::Result<T>) {
        self.note_at(of, outcome.as_ref().err(), Instant::now(), SystemTime::now());
    }

    fn note_at(&self, of: Use, fault: Option<&Fault>, now: Instant, at: SystemTime) {
        if matches!(fault, Some(Fault::Local(_))) {
            return;
        }
        let failed = fault.and_then(|fault| {
            let why = fault.to_string();
            Cause::of(fault).map(|cause| Failure { cause, why, at })
        });
        self.0.lock().unwrap()[of as usize].note(failed, now);
    }

    pub fn now(&self) -> Option<Ill> {
        self.at(Instant::now())
    }

    /// Away only when nothing can be read. That it stores or deletes nothing is known to whoever
    /// asks for that.
    fn at(&self, now: Instant) -> Option<Ill> {
        let kept = self.0.lock().unwrap();
        let [read, store, delete] = &*kept;
        let often = |of: &Kept| of.ill(now).filter(|ill| ill.at_times);
        read.ill(now).or_else(|| often(store)).or_else(|| often(delete))
    }

    /// When it last came back after it was away. What failed before that says nothing of it now.
    pub fn back_at(&self) -> Option<Instant> {
        self.0.lock().unwrap()[Use::Read as usize].back
    }

    /// Reading failed just now, and not often enough to say that the storage is away.
    pub fn is_doubtful(&self) -> bool {
        (1..IN_A_ROW).contains(&self.0.lock().unwrap()[Use::Read as usize].in_a_row)
    }

    /// How long nothing was read. None: nothing ever was.
    pub fn unread_for(&self) -> Option<Duration> {
        let kept = self.0.lock().unwrap();
        kept[Use::Read as usize].lately.back().map(|asked| asked.then.elapsed())
    }

    /// Why the newest file was not stored. None: it was, or there was none.
    pub fn stores_nothing_by(&self) -> Option<Cause> {
        let kept = self.0.lock().unwrap();
        let store = &kept[Use::Store as usize];
        store
            .newest
            .as_ref()
            .filter(|_| store.in_a_row > 0)
            .map(|failure| failure.cause)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(status: u16, code: &str) -> Fault {
        let (code, message) = (code.to_owned(), String::new());
        Fault::Refused { status, code, message }
    }

    fn no_answer() -> Fault {
        Fault::Unreachable("it stopped answering".into())
    }

    #[test]
    fn three_reads_in_a_row_that_fail_are_a_storage_that_is_away_until_it_answers() {
        let (health, start, at) = (Health::default(), Instant::now(), SystemTime::now());
        let note = |fault: Option<&Fault>, n: u64| {
            let later = Duration::from_secs(n);
            health.note_at(Use::Read, fault, start + later, at + later);
        };
        for n in 0..2 {
            note(Some(&no_answer()), n);
            assert_eq!(health.at(start), None, "one or two are nothing to speak of");
            assert_eq!(health.back_at(), None);
            assert!(health.is_doubtful());
        }
        note(Some(&no_answer()), 2);
        assert!(!health.is_doubtful());
        let ill = health
            .at(start + LATELY * 9)
            .expect("still away after hours without a request");
        assert_eq!((ill.cause, ill.at_times, ill.since), (Cause::NoAnswer, false, at));
        // That there is no such file is an answer.
        note(Some(&Fault::Missing), 3);
        assert_eq!(health.at(start + Duration::from_secs(3)), None);
        let back = Some(start + Duration::from_secs(3));
        assert_eq!(health.back_at(), back);
        note(Some(&no_answer()), 4);
        note(None, 5);
        assert_eq!(health.back_at(), back, "it was not away");
    }

    #[test]
    fn a_storage_that_stores_and_deletes_nothing_is_not_away() {
        let (health, now, at) = (Health::default(), Instant::now(), SystemTime::now());
        for _ in 0..20 {
            health.note_at(Use::Delete, Some(&refused(403, "AccessDenied")), now, at);
            health.note_at(Use::Store, Some(&refused(507, "")), now, at);
            health.note_at(Use::Read, None, now, at);
        }
        assert_eq!(health.at(now), None);
        assert_eq!(health.stores_nothing_by(), Some(Cause::Full));
    }

    #[test]
    fn failures_among_answers_are_told_when_they_are_many_and_forgotten_after_a_while() {
        let (start, at) = (Instant::now(), SystemTime::now());
        let with = |troubles: usize, of: usize, each: usize| {
            let health = Health::default();
            for n in 0..of {
                for _ in 0..if n < troubles { each } else { 0 } {
                    health.note_at(Use::Read, Some(&no_answer()), start, at);
                }
                health.note_at(Use::Read, None, start, at);
            }
            health
        };
        assert_eq!(with(4, 10, 1).at(start), None, "too few");
        assert_eq!(with(5, 50, 1).at(start), None, "less than one in ten");
        assert_eq!(with(1, 10, 100).at(start), None, "one long outage that is over");
        let health = with(5, 40, 1);
        assert!(health.at(start).is_some_and(|ill| ill.at_times));
        assert_eq!(health.at(start + LATELY + Duration::from_secs(1)), None);
    }

    #[test]
    fn the_answer_says_what_to_look_at() {
        for (fault, cause) in [
            (no_answer(), Cause::NoAnswer),
            (refused(403, "AccessDenied"), Cause::Key),
            (refused(403, "InvalidAccessKeyId"), Cause::Key),
            (refused(401, ""), Cause::Key),
            (refused(403, "RequestTimeTooSkewed"), Cause::Clock),
            (refused(404, "NoSuchBucket"), Cause::NoBucket),
            (refused(507, "XMinioStorageFull"), Cause::Full),
            (refused(403, "QuotaExceeded"), Cause::Full),
            (refused(301, "PermanentRedirect"), Cause::Strange),
            (Fault::Strange("no length".into()), Cause::Strange),
        ] {
            assert_eq!(Cause::of(&fault), Some(cause), "{fault}");
        }
        assert_eq!(Cause::of(&refused(416, "InvalidRange")), None);
    }
}
