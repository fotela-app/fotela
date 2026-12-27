//! Backups through an external restic.
//!
//! Like HEIC and video, the backup program is only ever run as a child
//! process, never linked in. A release carries its own in a folder named
//! `fotela-backup` next to the executable; it is never looked for on `PATH`.

mod busy;
mod copies;
pub(crate) mod places;
mod put_back;
mod restic;
mod set;

pub use busy::{Busy, Held, Taken};
pub use copies::{Copies, CopyDone, CopySent, Found, Have};
pub use put_back::{Candidate, PutBackSource, Scratch};
pub use restic::{BackupTool, Progress, Push, Pushed, RESTIC_VERSION, Repo, Restoring, Snapshot, Summary, ToolError};
pub use set::{
    BackupSource, Cut, FileSet, Gone, Original, Problem, PushedFiles, Run, Wrong, complete_restored, keep_storage_key, set_aside,
};
