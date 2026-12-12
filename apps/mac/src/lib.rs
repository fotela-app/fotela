//! The Mac app's core: where it keeps things, what it remembers, the state it
//! is in, and the `fotela serve` it runs. Nothing here uses Tauri, so the tests
//! drive it against the real `fotela` (`tests/launcher.rs`); `main.rs` is the
//! shell that shows it.

pub mod launcher;
pub mod places;
pub mod server;
pub mod settings;
pub mod update;

pub use launcher::{Launcher, State};
pub use places::Places;
pub use settings::Settings;
