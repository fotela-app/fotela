//! The launcher: one state, and the server it runs.
//!
//! ```text
//! no settings ─▶ FirstRun ──first_start(folder)──▶ Starting ─▶ Running { url }
//! settings ───▶ Stopped ──start()─┬─ no data directory there ─▶ Waiting { data_dir }
//!                                 └─▶ Starting ─▶ Running, or Refused { sentence }
//! Running ── serve ends by itself ─▶ Refused { sentence }
//! any ── stop() ─▶ Stopped
//! Running ── replace_app() ─▶ Stopped, and Starting again if that fails
//! ```
//!
//! `fotela init` runs only from `first_start`, on the folder the person chose;
//! `start` never creates anything, so an unplugged drive is waited for rather
//! than replaced by an empty library somewhere else.

use crate::places::{Places, shown};
use crate::server::{self, Server};
use crate::settings::Settings;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// No settings: the first window asks where the photos go.
    FirstRun,
    /// `fotela serve` was started and has not answered yet.
    Starting,
    Running {
        url: String,
    },
    /// The saved folder is not there, or holds no data directory (an
    /// unplugged drive): nothing is created and nothing is started.
    Waiting {
        data_dir: PathBuf,
    },
    /// fotela refused, or stopped by itself: its own sentence.
    Refused {
        sentence: String,
    },
    Stopped,
}

impl State {
    /// The first line of the menu.
    pub fn headline(&self, home: &Path) -> String {
        match self {
            State::FirstRun => "fotela is not set up yet".into(),
            State::Starting => "fotela is starting…".into(),
            State::Running { .. } => "fotela is running".into(),
            State::Waiting { data_dir } => format!("Waiting for {}", shown(data_dir, home)),
            State::Refused { sentence } => sentence.clone(),
            State::Stopped => "fotela is stopped".into(),
        }
    }

    pub fn url(&self) -> Option<&str> {
        match self {
            State::Running { url } => Some(url),
            _ => None,
        }
    }

    /// Whether "Try again" is offered: only where trying again can change
    /// something without the person quitting.
    pub fn may_try_again(&self) -> bool {
        matches!(self, State::Waiting { .. } | State::Refused { .. })
    }
}

/// What a state change is told to.
type Told = Box<dyn Fn(&State) + Send + Sync>;

pub struct Launcher {
    places: Places,
    inner: Arc<Inner>,
}

struct Inner {
    now: Mutex<Now>,
    told: Told,
}

struct Now {
    state: State,
    settings: Option<Settings>,
    /// The server started last, while it may still run.
    server: Option<Arc<Server>>,
    /// The app is being replaced, or was: no server starts, because it would
    /// go on with the helpers of another version.
    replacing: bool,
}

impl Inner {
    /// Set the state, and tell. `from` is the server the change comes from:
    /// a server that is no longer the current one changes nothing.
    fn set(&self, state: State, from: Option<&Arc<Server>>) -> State {
        {
            let mut now = self.now.lock().unwrap();
            if let Some(from) = from
                && !now.server.as_ref().is_some_and(|current| Arc::ptr_eq(current, from))
            {
                return now.state.clone();
            }
            if !matches!(state, State::Starting | State::Running { .. }) {
                now.server = None;
            }
            now.state = state.clone();
        }
        (self.told)(&state);
        state
    }
}

impl Launcher {
    /// The launcher for `places`, with the settings found there; `told`
    /// hears every change of state, on whichever thread made it.
    pub fn new(places: Places, told: impl Fn(&State) + Send + Sync + 'static) -> Launcher {
        let (state, settings) = match Settings::load(&places.settings_dir) {
            Ok(None) => (State::FirstRun, None),
            Ok(Some(settings)) => (State::Stopped, Some(settings)),
            Err(e) => (
                State::Refused {
                    sentence: format!("the app's settings cannot be read: {e}"),
                },
                None,
            ),
        };
        Launcher {
            places,
            inner: Arc::new(Inner {
                now: Mutex::new(Now {
                    state,
                    settings,
                    server: None,
                    replacing: false,
                }),
                told: Box::new(told),
            }),
        }
    }

    pub fn places(&self) -> &Places {
        &self.places
    }

    pub fn state(&self) -> State {
        self.inner.now.lock().unwrap().state.clone()
    }

    pub fn settings(&self) -> Option<Settings> {
        self.inner.now.lock().unwrap().settings.clone()
    }

    /// The first window's Start: make `chosen` a data directory unless it
    /// is one, remember it, and serve it. Returns where it serves, or the
    /// sentence to show in the window; the window may try again, since a
    /// folder made by the last try is used as it is.
    pub fn first_start(&self, chosen: &Path) -> Result<String, String> {
        if let Some(url) = self.state().url() {
            return Ok(url.to_owned());
        }
        if self.inner.now.lock().unwrap().replacing {
            return Err("fotela is being updated; try again in a moment".into());
        }
        if !chosen.join("instance.json").is_file() {
            // `fotela init` makes missing parents: a folder on a drive that
            // went away would be made on this Mac's own disk instead.
            if let Some(parent) = chosen.parent()
                && !chosen.exists()
                && !parent.is_dir()
            {
                return Err(format!("{} is not there; is its drive plugged in?", parent.display()));
            }
            server::init(&self.places.fotela, chosen, &self.places.log_dir)?;
        }
        let settings = Settings {
            data_dir: chosen.to_path_buf(),
        };
        settings
            .save(&self.places.settings_dir)
            .map_err(|e| format!("the app's settings cannot be saved: {e}"))?;
        self.inner.now.lock().unwrap().settings = Some(settings);
        match self.start() {
            State::Running { url } => Ok(url),
            State::Refused { sentence } => Err(sentence),
            State::Waiting { data_dir } => Err(format!("{} holds no data directory", data_dir.display())),
            _ => Err("fotela is stopped".into()),
        }
    }

    /// Serve the saved folder: a later launch, or "Try again". Never makes
    /// anything. Blocks until it serves, waits or is refused. Does nothing
    /// while the app is being replaced.
    pub fn start(&self) -> State {
        let server = {
            let mut now = self.inner.now.lock().unwrap();
            let Some(settings) = &now.settings else {
                return now.state.clone();
            };
            if now.replacing || matches!(now.state, State::Starting | State::Running { .. }) {
                return now.state.clone();
            }
            let data_dir = settings.data_dir.clone();
            if !data_dir.join("instance.json").is_file() {
                drop(now);
                return self.inner.set(State::Waiting { data_dir }, None);
            }
            let spawned = Server::spawn(&self.places.fotela, &data_dir, self.places.port, &self.places.log_dir);
            match spawned {
                Ok(server) => {
                    let server = Arc::new(server);
                    now.server = Some(server.clone());
                    server
                }
                Err(e) => {
                    drop(now);
                    return self.inner.set(State::Refused { sentence: e.to_string() }, None);
                }
            }
        };
        self.inner.set(State::Starting, Some(&server));
        match server.wait_until_serving() {
            Ok(url) => {
                let state = self.inner.set(State::Running { url }, Some(&server));
                let inner = self.inner.clone();
                std::thread::spawn(move || {
                    let ended = server.wait_until_ended();
                    let sentence = ended.sentence(server.log());
                    inner.set(State::Refused { sentence }, Some(&server));
                });
                state
            }
            Err(ended) => {
                let sentence = ended.sentence(server.log());
                self.inner.set(State::Refused { sentence }, Some(&server))
            }
        }
    }

    /// The process id of the server, while one runs.
    pub fn pid(&self) -> Option<u32> {
        self.inner.now.lock().unwrap().server.as_ref().map(|s| s.pid())
    }

    /// Stop the server, if one runs, and wait for it: at most about ten
    /// seconds.
    pub fn stop(&self) {
        let server = self.inner.now.lock().unwrap().server.clone();
        self.inner.set(State::Stopped, None);
        if let Some(server) = server {
            server.stop();
        }
    }

    /// Run `replace`, which puts another version in this app's place, while
    /// no server runs: one that starts or runs is stopped first. When
    /// `replace` fails that server is started again, and its error returned.
    /// After it succeeds nothing starts in this process any more: the app
    /// must be opened again.
    pub fn replace_app(&self, replace: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        let served = {
            let mut now = self.inner.now.lock().unwrap();
            now.replacing = true;
            now.server.is_some()
        };
        if served {
            self.stop();
        }
        let replaced = replace();
        if replaced.is_err() {
            self.inner.now.lock().unwrap().replacing = false;
            if served {
                self.start();
            }
        }
        replaced
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        self.stop();
    }
}
