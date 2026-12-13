//! An update of the app, as far as it needs no Tauri: how far it has got, that
//! there is only one at a time, and whether this copy of the app can be
//! replaced. The shell looks, asks, downloads and installs; what must happen
//! to `serve` meanwhile is `Launcher::replace_app`.

use crate::places;
use nix::sys::statvfs::{FsFlags, statvfs};
use std::path::Path;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    Idle,
    /// Asking GitHub, and then the person.
    Checking,
    /// `percent` is unknown until the first bytes are here, and for good when
    /// the answer does not say how many there will be.
    Downloading {
        version: String,
        percent: Option<u8>,
    },
    Installing {
        version: String,
    },
}

impl Phase {
    /// `got` bytes of `total` are here.
    pub fn downloading(version: &str, got: u64, total: Option<u64>) -> Phase {
        Phase::Downloading {
            version: version.to_owned(),
            percent: total.filter(|&t| t > 0).map(|t| (got.saturating_mul(100) / t).min(100) as u8),
        }
    }

    /// The menu item's text.
    pub fn item(&self) -> String {
        match self {
            Phase::Idle => "Check for updates…".into(),
            Phase::Checking => "Checking for updates…".into(),
            Phase::Downloading { version, percent: None } => format!("Downloading fotela {version}…"),
            Phase::Downloading {
                version,
                percent: Some(percent),
            } => format!("Downloading fotela {version}… {percent}%"),
            Phase::Installing { version } => format!("Installing fotela {version}…"),
        }
    }

    /// Whether the menu item can be clicked.
    pub fn may_check(&self) -> bool {
        *self == Phase::Idle
    }
}

/// What a change of phase is told to.
type Told = Box<dyn Fn(&Phase) + Send + Sync>;

/// The one update there can be at a time.
pub struct Updates {
    phase: Mutex<Phase>,
    told: Told,
}

impl Updates {
    /// `told` hears every change of phase, on whichever thread made it.
    pub fn new(told: impl Fn(&Phase) + Send + Sync + 'static) -> Updates {
        Updates {
            phase: Mutex::new(Phase::Idle),
            told: Box::new(told),
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase.lock().unwrap().clone()
    }

    /// Begin an update: none while another is under way, so that two clicks
    /// do not start two.
    pub fn begin(&self) -> Option<UnderWay<'_>> {
        {
            let mut phase = self.phase.lock().unwrap();
            if *phase != Phase::Idle {
                return None;
            }
            *phase = Phase::Checking;
        }
        (self.told)(&Phase::Checking);
        Some(UnderWay(self))
    }

    fn set(&self, next: Phase) {
        {
            let mut phase = self.phase.lock().unwrap();
            if *phase == next {
                return;
            }
            *phase = next.clone();
        }
        (self.told)(&next);
    }
}

/// An update that has begun. However it ends, the phase is `Idle` again once
/// this is dropped.
pub struct UnderWay<'a>(&'a Updates);

impl UnderWay<'_> {
    /// Told only when it differs from the phase now: a download says how far
    /// it is with every chunk, and is heard once per whole percent.
    pub fn now(&self, phase: Phase) {
        self.0.set(phase);
    }
}

impl Drop for UnderWay<'_> {
    fn drop(&mut self) {
        self.0.set(Phase::Idle);
    }
}

/// The copy of the app that runs, as an update sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThisCopy {
    /// A development run, not in a `.app`: there is nothing to replace.
    NotAnApp,
    /// On its disk image, or a download that macOS runs from a read-only
    /// place of its own (translocation) until it is moved.
    ReadOnly,
    Replaceable,
}

impl ThisCopy {
    /// The copy whose executable is `exe`.
    pub fn of(exe: &Path) -> ThisCopy {
        match places::bundle_of(exe) {
            None => ThisCopy::NotAnApp,
            Some(bundle) if statvfs(bundle).is_ok_and(|s| s.flags().contains(FsFlags::ST_RDONLY)) => ThisCopy::ReadOnly,
            Some(_) => ThisCopy::Replaceable,
        }
    }
}
