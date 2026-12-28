//! The `fotela` command line (design doc §8).
//!
//! Exit codes: 0 success; 1 a problem with the data was found; 2 usage or
//! environment error.

mod admin;
mod archive;
mod auth;
mod backup;
mod backup_cli;
mod collect;
mod console;
mod device_code;
mod devices;
mod embedded;
mod faces;
mod faces_cli;
mod family;
mod folder_dialog;
mod folders;
mod guest;
mod interface;
mod interim;
mod invitations;
mod libraries;
mod listening;
mod login;
mod maintenance;
mod migrate_cli;
mod moving;
#[cfg(unix)]
mod operator;
mod operator_cli;
mod origin;
mod originals_cli;
mod outside;
mod passphrase;
mod quiet;
mod range;
mod resources;
mod restore;
mod search;
mod search_cli;
mod serve;
mod session;
mod sharing;
mod sign_in;
mod signals;
mod throttle;
mod upload;
mod wanted;
mod watched;
mod workers;

use clap::{Args, Parser, Subcommand};
use fotela_core::watch::config::Named;
use fotela_core::{
    Env, Error, ExternalFolder, FsChecks, Instance, LockChoice, MergePair, OriginalsChoice, Resolved, ScanOptions, VerifyOptions,
};
use fotela_protocol::Op;
use serde::Serialize;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "fotela", version, about = "A file-first personal photo library")]
struct Cli {
    /// The data directory.
    #[arg(long, global = true, env = "FOTELA_DATA", value_name = "DIR")]
    data: Option<PathBuf>,
    /// Print results as JSON.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a new, empty data directory.
    Init {
        dir: PathBuf,
        /// Encrypt everything in it. The passphrase, which you choose, is the first line of
        /// standard input. The recovery code is shown once, and nothing else opens the photos when
        /// the passphrase is lost.
        #[arg(long)]
        encrypted: bool,
    },
    /// Change the passphrase of an encrypted data directory. Nothing else may be using it.
    Passphrase {
        #[command(subcommand)]
        command: passphrase::PassphraseCommand,
    },
    /// Manage libraries.
    Library {
        #[command(subcommand)]
        command: LibraryCommand,
    },
    /// Import a file or a directory tree into a library. Not for an external library: use `fotela scan`.
    Import {
        path: PathBuf,
        #[arg(long, value_name = "SLUG")]
        library: String,
    },
    /// Index the folder of an external library: new files become assets, a
    /// moved or renamed file stays the same asset, and an asset whose file is
    /// gone is tagged "original missing". Nothing in the folder is ever changed.
    Scan {
        #[arg(long, value_name = "SLUG")]
        library: String,
        /// Read every file again instead of trusting size and modification time.
        #[arg(long)]
        full: bool,
        /// Go on although the folder holds no file at all.
        #[arg(long)]
        accept_empty: bool,
    },
    /// Import what appears in a folder, without being asked each time
    Watch {
        #[command(subcommand)]
        command: WatchCommand,
    },
    /// Manage the accounts people log in with
    Account {
        #[command(subcommand)]
        command: AccountCommand,
    },
    /// See and revoke the devices (phone apps and the like) logged in to accounts
    Device {
        #[command(subcommand)]
        command: DeviceCommand,
    },
    /// Move in from another photo service: its photos, with the albums, favourites, descriptions, dates, places and names it knows.
    ///
    /// It reads an export of the service and never writes in it. Photos the
    /// library has already are not added again, and get what they lack. What
    /// was deleted or changed in fotela stays so. It is only a check unless
    /// --apply is given. A folder of plain photos is not an export: it belongs
    /// to `fotela watch` or an external library.
    Migrate {
        #[arg(long, value_name = "SERVICE", help = migrate_cli::from_help())]
        from: String,
        /// The folder of the export, unpacked.
        folder: PathBuf,
        /// The library to import into.
        #[arg(long, value_name = "SLUG")]
        library: String,
        /// Import it. Without it nothing is written.
        #[arg(long)]
        apply: bool,
    },
    /// Read what a Google Takeout export knows about files already in a library:
    /// capture time (for undated assets), description, place and favourite.
    /// Only fills in what an asset does not have yet, and never writes inside DIR.
    /// A dry run unless --apply is given.
    Takeout {
        /// The Takeout folder (or any folder of exported files with their .json sidecars).
        dir: PathBuf,
        #[arg(long, value_name = "SLUG")]
        library: String,
        /// Record what was found. Without it nothing is written.
        #[arg(long)]
        apply: bool,
    },
    /// Read the facts of a library's sidecars again with this version's
    /// metadata extractor (picture sizes from JPEG, PNG, GIF and WebP
    /// headers; Apple's content identifier of Live Photos). Only sidecars written by an older extractor are touched,
    /// only their facts change, and an asset whose capture time, orientation
    /// or other facts would change is listed and left alone. Originals never
    /// move. A dry run unless --apply is given.
    Reextract {
        #[arg(long, value_name = "SLUG")]
        library: String,
        /// Rewrite the sidecars. Without it nothing is written.
        #[arg(long)]
        apply: bool,
    },
    /// Make one asset out of a picture and the video that belongs to it (the
    /// two halves of a Live Photo imported apart). KEPT is the picture; the
    /// video ABSORBED becomes its second file. No file moves, and tags, albums
    /// and edits of both end up on KEPT. There is no way to undo it.
    /// A dry run unless --apply is given.
    Merge {
        /// The asset id of the picture.
        kept: String,
        /// The asset id of the video.
        absorbed: String,
        #[arg(long, value_name = "SLUG")]
        library: String,
        /// Merge them. Without it nothing is written.
        #[arg(long)]
        apply: bool,
    },
    /// The faces found on a library's photos: how far finding them has come, finding the rest,
    /// and removing what was found. Only while no server runs; the server finds them by itself.
    Faces {
        #[command(subcommand)]
        command: faces_cli::FacesCommand,
    },
    /// Search photos by description: install the model, give every photo its vector, ask.
    /// Only while no server runs; the server gives photos their vectors by itself.
    Search {
        #[command(subcommand)]
        command: search_cli::SearchCommand,
    },
    /// Put assets in a library's trash, or list and empty it. Nothing is
    /// removed from disk until `trash empty --apply`.
    Trash {
        #[command(subcommand)]
        command: TrashCommand,
    },
    /// A backup of the data directory in a folder: set it up, make one, see
    /// where it stands. Only while no server runs.
    Backup {
        #[command(subcommand)]
        command: backup_cli::BackupCommand,
    },
    /// Take assets out of the trash.
    Restore {
        #[arg(required = true)]
        assets: Vec<String>,
        #[arg(long, value_name = "SLUG")]
        library: String,
    },
    /// Turn capture times that `fotela takeout` recorded in UTC (assets tagged
    /// "time zone unknown") into local times of ZONE, an IANA name such as
    /// America/New_York. A dry run unless --apply is given.
    TimeZone {
        zone: String,
        #[arg(long, value_name = "SLUG")]
        library: String,
        /// Only assets whose UTC date is on or after this date (YYYY-MM-DD).
        #[arg(long, value_name = "DATE")]
        from: Option<String>,
        /// Only assets whose UTC date is on or before this date (YYYY-MM-DD).
        #[arg(long, value_name = "DATE")]
        to: Option<String>,
        #[arg(long)]
        apply: bool,
    },
    /// Check originals, sidecars, journal and index against each other. Read-only.
    Verify {
        /// Hash every original and compare the index with a fresh rebuild.
        #[arg(long)]
        full: bool,
        #[arg(long, value_name = "SLUG")]
        library: Option<String>,
    },
    /// Rebuild the index from the files under meta/.
    Rebuild,
    /// Finish whatever an interrupted run left behind. This is what every
    /// writing command does when it starts; `repair` does only that.
    Repair(RepairArgs),
    /// Show what is in the data directory.
    Status,
    /// Browse the libraries in a web browser, and take uploads from devices.
    ///
    /// Listens on 127.0.0.1 unless --listen names another address; reachable
    /// from other devices, it needs an account and every name it is reached
    /// by (--origin). Once an account exists (created on the page, or with
    /// `fotela account create`), everyone logs in and sees the libraries
    /// granted to them. It is the one process using the data directory while
    /// it runs: it repairs at start what any writing command would, and every
    /// other command, verify and status included, refuses to start; stop it
    /// with Ctrl-C first. It writes the journal (what a person decides in the
    /// page), thumbnails and face data under derived/, what it imports from watched folders
    /// and from uploads, the accounts and devices, and lock state; with
    /// --empty-trash, or when an administrator asks on the page, what emptying
    /// the trash removes; and, where a backup is set up, the backup folder
    /// (through restic) and backup.json.
    Serve {
        /// Where to listen, for this run. Without any of these, where `fotela listen set` (or an
        /// administrator on the page) saved, else 127.0.0.1:8470.
        #[command(flatten)]
        listening: ListenArgs,
        /// A second address, for people with a collect link and no account: the pages and routes for guests are served there and nowhere else, and nothing else is served there. Needs an account and, unless the address is this computer's own, --share-origin. Not the same address as --listen.
        #[arg(long)]
        share_listen: Option<std::net::SocketAddr>,
        /// The name the share address is reached by, e.g. https://share.example: the page there takes changes from it alone, and the links a writer copies are made from it.
        #[arg(long, requires = "share_listen")]
        share_origin: Option<String>,
        /// Let anyone using this computer in as the administrator, for this run. The way back in after a lost administrator password.
        #[arg(long)]
        no_login: bool,
        /// Empty what has been in the trash for 30 days, every day while the server runs, unless a backup folder is set up and its newest backup is not complete. Destroys originals for good.
        #[arg(long)]
        empty_trash: bool,
    },
    /// Where `fotela serve` listens when it is started with none of --port,
    /// --listen, --origin or --trust-proxy: saved in config.toml.
    Listen {
        #[command(subcommand)]
        command: ListenCommand,
    },
    /// Ask the running server, on the socket that [operator] in config.toml
    /// names. For whoever runs the server: it tells nothing of what is in a library.
    Operator {
        #[command(subcommand)]
        command: OperatorCommand,
    },
    /// Originals in S3-compatible storage. Hidden until they can be kept there.
    #[command(hide = true)]
    Originals {
        #[command(subcommand)]
        command: originals_cli::OriginalsCommand,
    },
    /// Tools for development and testing.
    Debug {
        #[command(subcommand)]
        command: DebugCommand,
    },
}

/// Where `serve` listens: the flags of `fotela serve` and `fotela listen set`.
#[derive(Args)]
struct ListenArgs {
    /// Port to listen on, on this computer only; 0 picks a free one (not saved).
    #[arg(long, conflicts_with = "listen")]
    port: Option<u16>,
    /// Address and port to listen on, e.g. 0.0.0.0:8470, so that other devices can reach the server. Needs an account, and --origin unless the address is this computer's own.
    #[arg(long)]
    listen: Option<std::net::SocketAddr>,
    /// A name the server is reached by, e.g. https://photos.example or http://nas.local:8470. May be given several times.
    #[arg(long, requires = "listen")]
    origin: Vec<String>,
    /// The address of a reverse proxy in front of the server. May be given several times.
    #[arg(long, requires = "listen")]
    trust_proxy: Vec<std::net::IpAddr>,
}

impl ListenArgs {
    /// The address asked for, and the flag that asked; `None` when neither `--port` nor `--listen` was given.
    fn address(&self) -> Option<(std::net::SocketAddr, &'static str)> {
        match (self.listen, self.port) {
            (Some(listen), _) => Some((listen, "--listen")),
            (None, Some(port)) => Some((std::net::SocketAddr::from(([127, 0, 0, 1], port)), "--port")),
            (None, None) => None,
        }
    }

    /// The setting asked for, checked; `None` when no flag was given.
    fn check(&self, accounts: bool, no_login: bool) -> Result<Option<(listening::Listening, listening::Sources)>, Failure> {
        let Some((listen, flag)) = self.address() else {
            return Ok(None);
        };
        let checked = listening::Listening::check(listen, &self.origin, self.trust_proxy.clone(), accounts, no_login)
            .map_err(Failure::Usage)?;
        let from = listening::Sources::flags(flag, !self.origin.is_empty(), !self.trust_proxy.is_empty());
        Ok(Some((checked, from)))
    }
}

#[derive(Subcommand)]
enum ListenCommand {
    /// Save where `fotela serve` listens, from its next start: --port, or --listen with
    /// --origin and --trust-proxy, checked as `serve` checks them. Only while no server
    /// runs; while it runs, an administrator changes it on the page.
    Set(ListenArgs),
    /// Say where `fotela serve` listens when started with none of its listening flags.
    Show,
}

/// Each is a question of the channel, by its name.
#[derive(Subcommand)]
enum OperatorCommand {
    /// Its version and health, the room photos and backups take, the last good backup, the last failure.
    State,
    /// Make the link with which the first administrator sets their password: for an account made with
    /// `fotela account create <login> --admin --no-password`, until it has one.
    FirstLink,
    /// Have it read [operator] in config.toml again, after look_only was changed there: with
    /// look_only = true the libraries can be looked at and downloaded, and nothing in them changed.
    Reload,
}

/// What `fotela listen set` and `show` say.
#[derive(Serialize)]
struct ListenReport {
    listen: String,
    origins: Vec<String>,
    trust_proxy: Vec<String>,
    /// `saved` or `default`.
    from: &'static str,
    /// Where it is reached from this computer.
    url: String,
}

impl ListenReport {
    fn of(setting: &listening::Listening, from: &'static str) -> Self {
        ListenReport {
            listen: setting.listen.to_string(),
            origins: setting.origin_texts(),
            trust_proxy: setting.trust_proxy.iter().map(ToString::to_string).collect(),
            from,
            url: listening::local_url(setting.listen),
        }
    }

    fn say(&self) {
        let whence = if self.from == "saved" {
            "saved in config.toml"
        } else {
            "the default: nothing is saved"
        };
        println!("fotela serve listens on {} ({whence})", self.listen);
        for origin in &self.origins {
            println!("  reached as {origin}");
        }
        for proxy in &self.trust_proxy {
            println!("  trusting the reverse proxy at {proxy}");
        }
    }
}

#[derive(Subcommand)]
enum LibraryCommand {
    /// Create a library. The slug becomes its directory name and cannot be changed.
    Create {
        slug: String,
        #[arg(long)]
        name: Option<String>,
        /// Index the photos in DIR where they are instead of copying them in.
        /// fotela never creates, changes, renames or removes anything in DIR;
        /// run `fotela scan` to index it.
        #[arg(long, value_name = "DIR")]
        external: Option<PathBuf>,
    },
    List,
}

#[derive(Args)]
struct RepairArgs {
    /// Also give a sidecar to originals that have none.
    #[arg(long)]
    adopt_orphans: bool,
    #[arg(long, value_name = "SLUG")]
    library: Option<String>,
    /// Also merge pictures and videos that are the two halves of a Live Photo
    /// (the same Apple content identifier in both) but were imported apart.
    /// Reports only, unless --apply is given.
    #[arg(long)]
    pair_live_photos: bool,
    /// With --pair-live-photos: merge what was found.
    #[arg(long, requires = "pair_live_photos")]
    apply: bool,
}

#[derive(Subcommand)]
enum TrashCommand {
    /// Put assets in the trash; they stay there until emptied
    Add {
        #[arg(required = true)]
        assets: Vec<String>,
        #[arg(long, value_name = "SLUG")]
        library: String,
    },
    /// Show what is in the trash
    List {
        #[arg(long, value_name = "SLUG")]
        library: String,
    },
    /// Remove for good what has been in the trash long enough. A dry run
    /// unless --apply is given.
    Empty {
        #[arg(long, value_name = "SLUG")]
        library: String,
        /// Only what has been in the trash for at least this many whole days, as <n>d; 0d is everything.
        #[arg(long, value_name = "<n>d", default_value = "30d")]
        older_than: String,
        /// Remove it. Without it nothing is written.
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Subcommand)]
enum WatchCommand {
    /// Start watching a folder for a library
    Add {
        dir: PathBuf,
        #[arg(long, value_name = "SLUG")]
        library: String,
        /// Remove each file from the folder once it is safely in the library.
        /// A sync tool that mirrors deletions will then remove it from the phone too.
        #[arg(long)]
        delete_after_import: bool,
    },
    /// Show the watched folders and what could not be imported
    List,
    /// Stop watching a folder; what was imported from it stays
    Remove { dir: PathBuf },
    /// Watch without the web server, until stopped
    Run {
        /// Import what is there now and exit
        #[arg(long)]
        once: bool,
    },
}

#[derive(Subcommand)]
enum AccountCommand {
    /// Create an account. The password is read from the first line of standard input,
    /// unless --no-password is given.
    Create {
        /// The name the person logs in with: 1 to 32 of a-z 0-9 . _ -
        login: String,
        /// The name shown for the person; the login name if left out.
        #[arg(long)]
        name: Option<String>,
        /// Make the account an administrator. The first account must be one.
        #[arg(long)]
        admin: bool,
        /// Make the first administrator without a password. Nobody can log in until they have set one
        /// with the link of `fotela operator first-link`.
        #[arg(long, requires = "admin")]
        no_password: bool,
        /// Make the account without a password, tied to this id at the sign-in service of `[sign_in]`
        /// in config.toml: the service signs the person in.
        #[arg(long, value_name = "ID", conflicts_with = "no_password", allow_hyphen_values = true)]
        outside_id: Option<String>,
    },
    /// Set the password of an account, read from the first line of standard input;
    /// how an administrator who forgot theirs gets back in. Only while no server runs.
    /// The account's devices are signed out, and an account tied to an id at a sign-in
    /// service is untied from it.
    Password {
        /// The account's login name.
        login: String,
    },
    /// Tie an account to an id at the sign-in service of `[sign_in]` in config.toml, which signs the
    /// person in from then on. Only while no server runs. The account's password is gone, and its
    /// devices are signed out; `fotela account password` unties it.
    Tie {
        /// The account's login name.
        login: String,
        /// The id by which the service names the person (`sub`): 1 to 255 visible ASCII characters.
        #[arg(allow_hyphen_values = true)]
        id: String,
    },
    /// List the accounts
    List,
}

#[derive(Subcommand)]
enum DeviceCommand {
    /// List the devices
    List {
        /// Only the devices of this login name
        #[arg(long)]
        login: Option<String>,
    },
    /// Revoke a device: its token stops working. The id is the one `fotela device list` shows.
    Revoke { device_id: String },
}

#[derive(Subcommand)]
enum DebugCommand {
    /// Print the canonical dump of the index.
    Dump,
    /// Print every route the server has and what it needs.
    Routes,
    /// Append one operation to a library's journal, e.g.
    /// `debug op --library family tag.add '{"assets":["01J..."],"tag":"beach"}'`.
    Op {
        #[arg(long, value_name = "SLUG")]
        library: String,
        /// Operation name, such as tag.add or asset.trash.
        op: String,
        /// Arguments as a JSON object.
        args: String,
        /// Idempotency key (a ULID). Generated if absent.
        #[arg(long)]
        op_id: Option<String>,
    },
}

/// Something went wrong in a way that is the caller's or the environment's
/// doing (exit 2), as opposed to a problem found in the data (exit 1).
enum Failure {
    Usage(String),
    Data(String),
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        match e {
            Error::Damaged(_) | Error::Format(_) => Failure::Data(e.to_string()),
            other => Failure::Usage(other.to_string()),
        }
    }
}

/// The environment every command runs in. `FOTELA_DEBUG_TUNING` (for tests
/// and benchmarks, e.g. `batch_files=4,durable=0`) overrides tuning values.
/// `FOTELA_LOCK` (flock, lease or auto), `FOTELA_CACHE` (a folder for the
/// index and thumbnails), `FOTELA_FS_CHECKS` (warn or strict) and
/// `FOTELA_DEBUG_FSTYPE` (tests: `data=<name>`, `cache=<name>`, and `flock=none`
/// for a lease mode without `flock`) set the storage options.
fn env() -> Result<Env, Failure> {
    let mut env = Env::default();
    env.storage.command = COMMAND.get().cloned();
    // In lease mode only: a signal then stops writing and releases the lease.
    env.on_lease = Some(Box::new(signals::install));
    env.passphrase = Some(Box::new(passphrase::ask));
    if let Ok(spec) = std::env::var("FOTELA_DEBUG_TUNING") {
        for pair in spec.split(',').filter(|p| !p.is_empty()) {
            let bad = || Failure::Usage(format!("FOTELA_DEBUG_TUNING: cannot use {pair:?}"));
            let (key, value) = pair.split_once('=').ok_or_else(bad)?;
            let number: u64 = value.parse().map_err(|_| bad())?;
            let t = &mut env.tuning;
            match key {
                "batch_files" => t.batch_files = number as usize,
                "workers" => t.workers = number as usize,
                "segment_max_records" => t.segment_max_records = number,
                "op_window" => t.op_window = number,
                "durable" => t.durable = number != 0,
                "watch_settle_ms" => t.watch_settle_ms = number,
                "watch_scan_every_ms" => t.watch_scan_every_ms = number,
                "watch_batch_files" => t.watch_batch_files = number as usize,
                "upload_pair_wait_ms" => t.upload_pair_wait_ms = number,
                "upload_abandon_ms" => t.upload_abandon_ms = number,
                "upload_sweep_every_ms" => t.upload_sweep_every_ms = number,
                "originals_pause_ms" => t.originals_pause_ms = number,
                "restore_wait_ms" => t.restore_wait_ms = number,
                "restore_look_ms" => t.restore_look_ms = number,
                "originals_waiting_bytes" => t.originals_waiting_bytes = Some(number),
                "upload_recent_ms" => t.upload_recent_ms = number,
                "trash_empty_first_ms" => t.trash_empty_first_ms = number,
                "trash_empty_every_ms" => t.trash_empty_every_ms = number,
                "trash_retention_s" => t.trash_retention_s = number,
                "password_memory_kib" => t.password_memory_kib = number as u32,
                "password_passes" => t.password_passes = number as u32,
                "keyring_costs_nothing" => t.keyring_costs_nothing = number != 0,
                "login_delay_after" => t.login_delay_after = number as u32,
                "login_delay_max_ms" => t.login_delay_max_ms = number,
                "login_lock_after" => t.login_lock_after = number as u32,
                "login_lock_ms" => t.login_lock_ms = number,
                "session_idle_ms" => t.session_idle_ms = number,
                "listen_keep_ms" => t.listen_keep_ms = number,
                "sign_in_life_ms" => t.sign_in_life_ms = number,
                "sign_in_wait_ms" => t.sign_in_wait_ms = number,
                "outside_life_ms" => t.outside_life_ms = number,
                "outside_confirm_ms" => t.outside_confirm_ms = number,
                "login_queue" => t.login_queue = number as usize,
                "lease_ttl_ms" => t.lease_ttl_ms = number,
                "worker_again_ms" => t.worker_again_ms = number,
                "worker_idle_ms" => t.worker_idle_ms = number,
                "guest_files_per_link" => t.guest_files_per_link = number,
                "guest_bytes_per_link" => t.guest_bytes_per_link = number,
                "guest_floor_bytes" => t.guest_floor_bytes = number,
                "guest_floor_percent" => t.guest_floor_percent = number,
                "guest_uploads_at_once" => t.guest_uploads_at_once = number,
                "guest_files_per_hour" => t.guest_files_per_hour = number,
                "guest_idle_ms" => t.guest_idle_ms = number,
                _ => return Err(bad()),
            }
        }
    }
    // An unset or empty variable keeps the default.
    let set = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    if let Some(value) = set("FOTELA_LOCK") {
        env.storage.lock = match value.as_str() {
            "auto" => LockChoice::Auto,
            "flock" => LockChoice::Flock,
            "lease" => LockChoice::Lease,
            "none" => LockChoice::None,
            _ => {
                return Err(Failure::Usage(format!(
                    "FOTELA_LOCK: expected flock, lease or auto, not {value:?}"
                )));
            }
        };
    }
    // Read as an OsString: a path need not be valid Unicode.
    if let Some(value) = std::env::var_os("FOTELA_CACHE").filter(|v| !v.is_empty()) {
        let path = std::path::absolute(&value).map_err(|e| Failure::Usage(format!("FOTELA_CACHE: {e}")))?;
        env.storage.cache_root = Some(path);
    }
    if let Some(value) = std::env::var_os("FOTELA_MEMORY_DIR").filter(|v| !v.is_empty()) {
        let path = std::path::absolute(&value).map_err(|e| Failure::Usage(format!("FOTELA_MEMORY_DIR: {e}")))?;
        env.storage.memory_dir = Some(path);
    }
    env.storage.originals = match set("FOTELA_DEBUG_ORIGINALS").as_deref() {
        Some("on") => OriginalsChoice::Moved,
        Some("at_once") => OriginalsChoice::AtOnce,
        _ => OriginalsChoice::Refused,
    };
    if let Some(value) = set("FOTELA_FS_CHECKS") {
        env.storage.fs_checks = match value.as_str() {
            "warn" => FsChecks::Warn,
            "strict" => FsChecks::Strict,
            _ => {
                return Err(Failure::Usage(format!(
                    "FOTELA_FS_CHECKS: expected warn or strict, not {value:?}"
                )));
            }
        };
    }
    // The one folder restic is looked for in; read as an OsString, made absolute.
    if let Some(value) = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").filter(|v| !v.is_empty()) {
        let path = std::path::absolute(&value).map_err(|e| Failure::Usage(format!("FOTELA_BACKUP_TOOL_DIR: {e}")))?;
        env.storage.backup_tool = Some(path);
    }
    if let Some(spec) = set("FOTELA_DEBUG_FSTYPE") {
        for part in spec.split(',') {
            let bad = || Failure::Usage(format!("FOTELA_DEBUG_FSTYPE: cannot use {part:?}"));
            let (key, value) = part.split_once('=').ok_or_else(bad)?;
            match key {
                "data" => env.storage.fstype_data = Some(value.to_owned()),
                "cache" => env.storage.fstype_cache = Some(value.to_owned()),
                "flock" if value == "none" => env.storage.no_flock = true,
                _ => return Err(bad()),
            }
        }
    }
    Ok(env)
}

fn print<T: Serialize>(json: bool, value: &T, human: impl FnOnce()) {
    if json {
        println!("{}", serde_json::to_string_pretty(value).expect("reports serialise"));
    } else {
        human();
    }
}

/// The next line of standard input, checked as a password.
fn read_password() -> Result<String, Failure> {
    let line = passphrase::line("Password (it will be shown as you type): ")?;
    let password = line.ok_or_else(|| Failure::Usage("no password on standard input".into()))?;
    fotela_core::accounts::check_password(&password).map_err(|r| Failure::Usage(r.to_string()))?;
    Ok(password.to_string())
}

/// `-300` as `UTC-05:00`.
fn utc_offset(minutes: i32) -> String {
    let sign = if minutes < 0 { '-' } else { '+' };
    let m = minutes.unsigned_abs();
    format!("UTC{sign}{:02}:{:02}", m / 60, m % 60)
}

fn photos(n: u64) -> String {
    format!("{n} {}", if n == 1 { "photo" } else { "photos" })
}

fn count_assets(n: u64) -> String {
    format!("{n} {}", if n == 1 { "asset" } else { "assets" })
}

fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

const NO_WATCHED_FOLDERS: &str = "no watched folders; add one with: fotela watch add <dir> --library <slug>";

/// The watched folders and what could not be imported, in words.
fn print_watch(status: &[fotela_core::watch::FolderStatus]) {
    if status.is_empty() {
        println!("{NO_WATCHED_FOLDERS}");
        return;
    }
    for folder in status {
        let mut line = format!("{} -> {}", folder.dir, folder.library);
        if folder.delete_after_import {
            line.push_str(" (files are removed after import)");
        }
        if !folder.reachable {
            line.push_str(" OFFLINE");
        }
        println!("{line}");
        println!(
            "  {} imported, {} already in the library, {} skipped, {} failed",
            folder.imported,
            folder.duplicates,
            folder.skipped.len(),
            folder.failed.len()
        );
        if let Some(problem) = &folder.problem {
            println!("  {problem}");
        }
        for s in &folder.skipped {
            println!("  skipped {}: {}", s.path, s.reason);
        }
        for s in &folder.failed {
            println!("  FAILED  {}: {}", s.path, s.reason);
        }
    }
}

fn run(cli: Cli) -> Result<bool, Failure> {
    let json = cli.json;
    let data = || {
        cli.data
            .clone()
            .ok_or_else(|| Failure::Usage("no data directory: pass --data <DIR> or set FOTELA_DATA".into()))
    };
    let note_recovery = |inst: &Instance| {
        if !json {
            for note in inst.recovery_notes() {
                eprintln!("recovery: {note}");
            }
        }
    };

    match cli.command {
        Command::Init { dir, encrypted: true } => passphrase::init(&dir, &env()?, json)?,
        Command::Passphrase { command } => passphrase::run(command, &data()?, &env()?, json)?,
        Command::Init { dir, encrypted: false } => {
            let doc = Instance::init(&dir, &env()?)?;
            print(json, &doc, || {
                println!("created data directory {} (plain mode)", dir.display())
            });
        }
        Command::Library {
            command: LibraryCommand::Create { slug, name, external },
        } => {
            let mut inst = Instance::open(&data()?, env()?)?;
            note_recovery(&inst);
            if let Some(dir) = external {
                let folder = ExternalFolder::check(&dir)?;
                let around = Resolved::around(inst.libraries(), &inst.watch_folders()?);
                let doc = inst.create_external_library(&slug, name.as_deref(), &folder, &around)?;
                print(json, &doc, || {
                    println!(
                        "created external library {} ({}) on {}",
                        doc.slug,
                        doc.name,
                        doc.external_root.as_deref().unwrap_or_default()
                    )
                });
            } else {
                let doc = inst.create_library(&slug, name.as_deref())?;
                print(json, &doc, || println!("created library {} ({})", doc.slug, doc.name));
            }
        }
        Command::Library {
            command: LibraryCommand::List,
        } => {
            let inst = Instance::open_read_only(&data()?, env()?)?;
            print(json, &inst.libraries(), || {
                for lib in inst.libraries() {
                    println!("{}\t{}", lib.slug, lib.name);
                }
            });
        }
        Command::Import { path, library } => {
            let inst = Instance::open(&data()?, env()?)?;
            note_recovery(&inst);
            let report = inst.import(&library, &path)?;
            print(json, &report, || {
                println!(
                    "{} files scanned: {} new assets ({} files, {}), {} already in the library",
                    report.scanned,
                    report.assets,
                    report.blobs,
                    human_bytes(report.bytes),
                    report.duplicates
                );
                if report.healed > 0 {
                    println!("{} missing or damaged originals were restored", report.healed);
                }
                if report.restored > 0 {
                    println!("{} restored from the trash", report.restored);
                }
                for s in &report.skipped {
                    println!("skipped {}: {}", s.path, s.reason);
                }
                for s in &report.failed {
                    println!("FAILED  {}: {}", s.path, s.reason);
                }
            });
            return Ok(report.failed.is_empty());
        }
        Command::Scan {
            library,
            full,
            accept_empty,
        } => {
            let inst = Instance::open(&data()?, env()?)?;
            note_recovery(&inst);
            let report = inst.scan(
                &library,
                ScanOptions {
                    full,
                    accept_empty,
                    from_page: false,
                },
            )?;
            print(json, &report, || {
                println!(
                    "{} files scanned ({} read): {} new assets, {} already in the library",
                    report.scanned, report.hashed, report.assets, report.duplicates
                );
                if report.moved > 0 {
                    println!("{} moved or renamed", report.moved);
                }
                if report.missing > 0 {
                    println!(
                        "{} assets lost their file and are now tagged \"original missing\"",
                        report.missing
                    );
                }
                if report.found > 0 {
                    println!("{} assets have their file back", report.found);
                }
                if report.missing_not_checked {
                    println!("some files could not be read, so no asset was marked as missing this time");
                }
                for s in &report.skipped {
                    println!("skipped {}: {}", s.path, s.reason);
                }
                for s in &report.failed {
                    println!("FAILED  {}: {}", s.path, s.reason);
                }
            });
            return Ok(report.failed.is_empty());
        }
        Command::Watch { command } => match command {
            WatchCommand::Add {
                dir,
                library,
                delete_after_import,
            } => {
                let inst = Instance::open(&data()?, env()?)?;
                note_recovery(&inst);
                let around = Resolved::around(inst.libraries(), &inst.watch_folders()?);
                let folder = inst.watch_add(&Named::look(&dir), &library, delete_after_import, &around)?;
                print(json, &folder, || {
                    println!("watching {} for library {}", folder.dir, library);
                    if folder.delete_after_import {
                        println!("files are removed from it once they are safely in the library");
                    }
                });
            }
            WatchCommand::List => {
                let inst = Instance::open_read_only(&data()?, env()?)?;
                let status = inst.watch_status()?;
                print(json, &serde_json::json!({ "folders": status }), || print_watch(&status));
            }
            WatchCommand::Remove { dir } => {
                let inst = Instance::open(&data()?, env()?)?;
                note_recovery(&inst);
                let folder = inst.watch_remove(&Named::among(&dir, &inst.watch_folders()?))?;
                print(json, &folder, || {
                    println!("no longer watching {}; what was imported from it stays", folder.dir)
                });
            }
            WatchCommand::Run { once } => {
                let instance = Instance::open(&data()?, env()?)?;
                note_recovery(&instance);
                let lease = instance.lease();
                let writer = fotela_core::Writer::start(instance);
                if lease.is_some() {
                    let w = writer.clone();
                    signals::on_stop(move || w.shutdown());
                }
                if once {
                    let status = fotela_core::watch::run::run_once(&writer)?;
                    if status.is_empty() {
                        return Err(Failure::Usage(NO_WATCHED_FOLDERS.into()));
                    }
                    print(json, &serde_json::json!({ "folders": status }), || print_watch(&status));
                    return Ok(status
                        .iter()
                        .all(|f| f.reachable && f.problem.is_none() && f.failed.is_empty()));
                }
                let handle = fotela_core::watch::run::WatchHandle::start(writer.clone())?;
                let n = handle.folders();
                if n == 0 {
                    return Err(Failure::Usage(NO_WATCHED_FOLDERS.into()));
                }
                print(json, &serde_json::json!({ "watching": n }), || {
                    let noun = if n == 1 { "folder" } else { "folders" };
                    println!("watching {n} {noun}; Ctrl-C to stop")
                });
                {
                    use std::io::Write;
                    let _ = std::io::stdout().flush();
                }
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    if let Some(why) = lease.as_ref().and_then(|l| l.lost()) {
                        // The writer may be stuck in a `hard` mount: wait a little, then go anyway.
                        let w = writer.clone();
                        signals::within(std::time::Duration::from_secs(5), move || w.shutdown());
                        return Err(Failure::Usage(why));
                    }
                    if writer.stopped() {
                        return Err(Failure::Usage("the writer has stopped after an error".into()));
                    }
                }
            }
        },
        Command::Account { command } => match command {
            AccountCommand::Create {
                login,
                name,
                admin,
                no_password,
                outside_id,
            } => {
                let login = fotela_core::accounts::check_login(&login).map_err(|r| Failure::Usage(r.to_string()))?;
                let name = name.unwrap_or_else(|| login.clone());
                fotela_core::accounts::check_name(&name).map_err(|r| Failure::Usage(r.to_string()))?;
                if let Some(id) = &outside_id {
                    fotela_core::accounts::check_outside_id(id).map_err(|r| Failure::Usage(r.to_string()))?;
                }
                let role = if admin {
                    fotela_protocol::Role::Administrator
                } else {
                    fotela_protocol::Role::Member
                };
                let (data, env) = (data()?, passphrase::asked(env()?, &data()?)?);
                let password = if no_password || outside_id.is_some() {
                    None
                } else {
                    Some(read_password()?)
                };
                let inst = Instance::open(&data, env)?;
                note_recovery(&inst);
                let created = match (password, &outside_id) {
                    (None, Some(id)) => inst.account_outside(login, name, role, id)?,
                    (None, None) => inst.account_without_password(login, name)?,
                    (Some(password), _) => {
                        let cost = fotela_core::accounts::PasswordCost::from(inst.tuning());
                        inst.account_create(fotela_core::accounts::NewAccount {
                            login,
                            name,
                            role,
                            password_hash: fotela_core::accounts::hash_password(&password, cost)?,
                        })?
                    }
                };
                let (doc, id) = match created {
                    Ok(created) => created,
                    Err(refusal) => return Err(Failure::Usage(refusal.to_string())),
                };
                let Some(view) = fotela_core::accounts::views(&doc, inst.libraries())
                    .into_iter()
                    .find(|v| v.account_id == id.to_string())
                else {
                    return Err(Failure::Data("the new account is not in the accounts document".into()));
                };
                print(json, &view, || {
                    let role = match view.role {
                        fotela_protocol::Role::Administrator => "administrator",
                        fotela_protocol::Role::Member => "member",
                    };
                    println!("created {role} {}", view.login);
                    if view.no_password {
                        println!("nobody can log in until a password is set");
                    }
                    if view.outside {
                        println!("tied to an id at the sign-in service of [sign_in] in config.toml; it has no password");
                    }
                    if view.role == fotela_protocol::Role::Member {
                        println!(
                            "{} sees no library yet: an administrator grants them on the Accounts page",
                            view.login
                        );
                    }
                });
            }
            AccountCommand::Password { login } => {
                let login = fotela_core::accounts::check_login(&login).map_err(|r| Failure::Usage(r.to_string()))?;
                let (data, env) = (data()?, passphrase::asked(env()?, &data()?)?);
                let password = read_password()?;
                let inst = Instance::open(&data, env)?;
                note_recovery(&inst);
                let doc = inst.accounts()?;
                let Some(account) = doc.accounts.iter().find(|a| a.login.to_ascii_lowercase() == login) else {
                    return Err(Failure::Usage(format!("no account has the login {login}")));
                };
                let now = fotela_protocol::Timestamp::from_unix_seconds(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs() as i64),
                );
                if !fotela_core::accounts::usable(account, now) {
                    return Err(Failure::Usage(format!(
                        "{login} cannot log in (removed, turned off or ended): an administrator turns it on again on the page first"
                    )));
                }
                let (id, was_outside) = (account.account_id.clone(), account.is_outside());
                let cost = fotela_core::accounts::PasswordCost::from(inst.tuning());
                let change = fotela_core::accounts::AccountChange {
                    password_hash: Some(fotela_core::accounts::hash_password(&password, cost)?),
                    untie: true,
                    ..Default::default()
                };
                if let Err(refusal) = inst.account_change(&id, change)? {
                    return Err(Failure::Usage(refusal.to_string()));
                }
                print(json, &serde_json::json!({ "login": login, "untied": was_outside }), || {
                    println!("new password set for {login}; its devices are signed out");
                    if was_outside {
                        println!(
                            "{login} was tied to an id at a sign-in service and no longer is: it logs in with its login name and this password"
                        );
                    }
                });
            }
            AccountCommand::Tie { login, id } => {
                let login = fotela_core::accounts::check_login(&login).map_err(|r| Failure::Usage(r.to_string()))?;
                let inst = Instance::open(&data()?, env()?)?;
                note_recovery(&inst);
                let doc = inst.accounts()?;
                let Some(account) = doc.accounts.iter().find(|a| a.login.to_ascii_lowercase() == login) else {
                    return Err(Failure::Usage(format!("no account has the login {login}")));
                };
                let already = account.proof() == fotela_protocol::accounts::Proof::Outside(&id);
                if let Err(refusal) = inst.account_tie(&account.account_id, &id)? {
                    return Err(Failure::Usage(refusal.to_string()));
                }
                print(json, &serde_json::json!({ "login": login, "outside": true }), || {
                    if already {
                        println!("{login} is tied to that id already; nothing was changed");
                    } else {
                        println!(
                            "{login} is tied to that id: it signs in with the sign-in service of [sign_in] in config.toml, has no password any more, and its devices are signed out"
                        );
                    }
                });
            }
            AccountCommand::List => {
                let inst = Instance::open_read_only(&data()?, env()?)?;
                let doc = inst.accounts()?;
                let views = fotela_core::accounts::views(&doc, inst.libraries());
                print(json, &serde_json::json!({ "accounts": views }), || {
                    if views.is_empty() {
                        println!(
                            "no accounts: anyone using this computer can open the library; create the first administrator with: fotela account create <login> --admin"
                        );
                    }
                    for view in &views {
                        let role = match view.role {
                            fotela_protocol::Role::Administrator => "administrator",
                            fotela_protocol::Role::Member => "member",
                        };
                        let state = if view.removed {
                            "\tremoved"
                        } else if view.disabled {
                            "\tdisabled"
                        } else if view.no_password {
                            "\tno password yet"
                        } else if view.outside {
                            "\toutside sign-in"
                        } else {
                            ""
                        };
                        let now = fotela_protocol::Timestamp::from_unix_seconds(
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map_or(0, |d| d.as_secs() as i64),
                        );
                        let ends = match view.ends {
                            Some(at) if at <= now => format!("\tended {at}"),
                            Some(at) => format!("\tends {at}"),
                            None => String::new(),
                        };
                        println!("{}\t{}\t{role}{state}{ends}", view.login, view.name);
                        for grant in &view.grants {
                            let level = match grant.level {
                                fotela_protocol::Level::Reader => "reader",
                                fotela_protocol::Level::Writer => "writer",
                                fotela_protocol::Level::Owner => "owner",
                            };
                            println!("  {}: {level}", grant.library);
                        }
                    }
                });
            }
        },
        Command::Device { command } => match command {
            DeviceCommand::List { login } => {
                let inst = Instance::open_read_only(&data()?, env()?)?;
                let doc = inst.accounts()?;
                let mut views = fotela_core::accounts::device_views(&doc);
                if let Some(login) = login {
                    let login = fotela_core::accounts::check_login(&login).map_err(|r| Failure::Usage(r.to_string()))?;
                    views.retain(|view| view.login == login);
                }
                print(json, &serde_json::json!({ "devices": views }), || {
                    if views.is_empty() {
                        println!("no devices");
                    }
                    for view in &views {
                        let created = serde_json::to_string(&view.created).expect("timestamps serialise");
                        let created = created.trim_matches('"');
                        println!("{}\t{}\t{}\t{created}", view.login, view.name, view.device_id);
                    }
                });
            }
            DeviceCommand::Revoke { device_id } => {
                let Ok(id) = fotela_protocol::DeviceId::parse(&device_id) else {
                    return Err(Failure::Usage("that is not a device id".into()));
                };
                let inst = Instance::open(&data()?, env()?)?;
                note_recovery(&inst);
                let view = fotela_core::accounts::device_views(&inst.accounts()?)
                    .into_iter()
                    .find(|view| view.device_id == id.as_str());
                let Some(view) = view else {
                    return Err(Failure::Usage(format!("no device {device_id}")));
                };
                if let Err(refusal) = inst.device_remove(&id, None)? {
                    return Err(Failure::Usage(refusal.to_string()));
                }
                print(json, &serde_json::json!({ "revoked": view }), || {
                    println!("revoked {} of {}", view.name, view.login);
                });
            }
        },
        Command::Takeout { dir, library, apply } => {
            let inst = Instance::open(&data()?, env()?)?;
            note_recovery(&inst);
            let report = fotela_core::takeout::run(&inst, &library, &dir, apply)?;
            print(json, &report, || {
                let rec = if report.applied { "recorded" } else { "to record" };
                println!(
                    "{} media files: {} in the library, {} not in it, {} with the same name but other content",
                    report.media_files, report.matched, report.not_in_library, report.different_content
                );
                println!(
                    "  {} without a sidecar, {} with an unreadable sidecar, {} copies of an asset already handled",
                    report.no_sidecar, report.unreadable_sidecar, report.already_decided
                );
                let c = &report.captured;
                println!(
                    "capture time: {} {rec} ({} within a day of the upload, tagged \"date near upload\"), {} already dated, {} only an upload time, {} none in the sidecar",
                    c.recorded, c.near_upload, c.already_had, c.upload_time, c.sidecar_has_none
                );
                let d = &report.description;
                println!(
                    "description:  {} {rec}, {} already had one, {} none in the sidecar",
                    d.recorded, d.already_had, d.sidecar_has_none
                );
                let p = &report.place;
                println!(
                    "place:        {} {rec}, {} already had one, {} none in the sidecar",
                    p.recorded, p.already_had, p.sidecar_has_none
                );
                let f = &report.favorite;
                println!(
                    "favourite:    {} {rec}, {} already a favourite, {} not favourited",
                    f.recorded, f.already_had, f.sidecar_has_none
                );
                migrate_cli::print_months(&report.months);
                if !report.applied {
                    println!("dry run: nothing was written; run again with --apply to record this");
                }
            });
        }
        Command::Reextract { library, apply } => {
            let inst = Instance::open(&data()?, env()?)?;
            note_recovery(&inst);
            let report = inst.reextract(&library, apply)?;
            print(json, &report, || {
                println!(
                    "{} sidecars: {} already at extractor {}, {} from a newer extractor (left alone)",
                    report.sidecars, report.current, report.extractor, report.newer
                );
                println!(
                    "{} {} ({} get a picture size, {} have their size corrected from the file header, {} get a content identifier, {} videos get their rotation, {} pictures get their lens and exposure)",
                    report.rewritten,
                    if report.applied { "rewritten" } else { "to rewrite" },
                    report.size_filled,
                    report.size_corrected,
                    report.identifier_filled,
                    report.rotation_filled,
                    report.exposure_filled
                );
                for h in &report.held {
                    println!("held    {} ({}): {}", h.sidecar, h.asset_id, h.reason);
                }
                for h in &report.unreadable {
                    println!("FAILED  {} ({}): {}", h.sidecar, h.asset_id, h.reason);
                }
                if !report.applied {
                    println!("dry run: nothing was written; run again with --apply to rewrite");
                }
            });
            return Ok(report.held.is_empty() && report.unreadable.is_empty());
        }
        Command::Merge {
            kept,
            absorbed,
            library,
            apply,
        } => {
            let mut inst = Instance::open(&data()?, env()?)?;
            note_recovery(&inst);
            let report = inst.merge(&library, &[MergePair { kept, absorbed }], apply)?;
            print(json, &report, || {
                for m in &report.merged {
                    println!(
                        "{} {} into {} as its {}",
                        if report.applied { "merged" } else { "would merge" },
                        m.absorbed,
                        m.kept,
                        m.role
                    );
                }
                if !report.applied {
                    println!("dry run: nothing was written; run again with --apply to merge");
                }
            });
        }
        Command::Migrate {
            from,
            folder,
            library,
            apply,
        } => return migrate_cli::run(&from, folder, &library, apply, json, cli.data.clone()),
        Command::Backup { command } => return backup_cli::run(command, json, cli.data.clone()),
        Command::Faces { command } => return faces_cli::run(command, json, cli.data.clone()),
        Command::Search { command } => return search_cli::run(command, json, cli.data.clone()),
        Command::Trash { command } => match command {
            TrashCommand::Add { assets, library } => {
                let inst = Instance::open(&data()?, env()?)?;
                note_recovery(&inst);
                fotela_core::trash::trash(&inst, &library, &assets, "cli")?;
                print(json, &serde_json::json!({ "trashed": assets }), || {
                    println!("{} in the trash", count_assets(assets.len() as u64));
                });
            }
            TrashCommand::List { library } => {
                // Not read-only: the index may be missing or behind, and only
                // an open for writing brings it up to date.
                let inst = Instance::open(&data()?, env()?)?;
                note_recovery(&inst);
                let listed = fotela_core::trash::list(&inst, &library)?;
                print(json, &listed, || {
                    if listed.is_empty() {
                        println!("the trash is empty");
                    }
                    for l in &listed {
                        println!(
                            "{}\t{}\ttrashed {}\tkept until {}\t{}",
                            l.asset_id,
                            l.name.as_deref().unwrap_or("-"),
                            l.trashed_at,
                            l.kept_until,
                            human_bytes(l.bytes)
                        );
                    }
                });
            }
            TrashCommand::Empty {
                library,
                older_than,
                apply,
            } => {
                let days = older_than
                    .strip_suffix('d')
                    .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                    .and_then(|n| n.parse::<u64>().ok())
                    .and_then(|n| n.checked_mul(86_400))
                    .ok_or_else(|| {
                        Failure::Usage(format!("--older-than takes whole days as <n>d, e.g. 30d, not {older_than:?}"))
                    })?;
                let inst = Instance::open(&data()?, env()?)?;
                note_recovery(&inst);
                if !apply {
                    let plan = fotela_core::trash::plan(&inst, &library, days)?;
                    let mut doc = serde_json::to_value(&plan).expect("reports serialise");
                    doc["applied"] = false.into();
                    print(json, &doc, || {
                        for a in &plan.assets {
                            println!(
                                "would remove {} (trashed {}, {})",
                                a.asset_id,
                                a.trashed_at,
                                human_bytes(a.bytes)
                            );
                        }
                        println!(
                            "{}, {} in all",
                            count_assets(plan.assets.len() as u64),
                            human_bytes(plan.bytes)
                        );
                        for l in &plan.leftovers {
                            println!("would try again to remove {} ({}): {}", l.locator, l.asset_id, l.reason);
                        }
                        println!("dry run: nothing was removed; run again with --apply to remove this for good");
                    });
                    return Ok(true);
                }
                let report = fotela_core::trash::empty(&inst, &library, days, "cli")?;
                let Some(report) = report else {
                    print(
                        json,
                        &serde_json::json!({ "applied": true, "purged": 0, "leftovers": [] }),
                        || println!("nothing to remove"),
                    );
                    return Ok(true);
                };
                let mut doc = serde_json::to_value(&report).expect("reports serialise");
                doc["applied"] = true.into();
                print(json, &doc, || {
                    println!(
                        "removed {} for good ({}), kept {}",
                        count_assets(report.purged),
                        human_bytes(report.bytes),
                        report.kept
                    );
                    if report.removed_leftovers > 0 {
                        println!("{} files of earlier removals are gone now", report.removed_leftovers);
                    }
                    for l in &report.leftovers {
                        println!("LEFT    {} ({}): {}", l.locator, l.asset_id, l.reason);
                    }
                });
                return Ok(report.leftovers.is_empty());
            }
        },
        Command::Restore { assets, library } => {
            let inst = Instance::open(&data()?, env()?)?;
            note_recovery(&inst);
            fotela_core::trash::restore(&inst, &library, &assets, "cli")?;
            print(json, &serde_json::json!({ "restored": assets }), || {
                println!("{} restored", count_assets(assets.len() as u64));
            });
        }
        Command::TimeZone {
            zone,
            library,
            from,
            to,
            apply,
        } => {
            let inst = Instance::open(&data()?, env()?)?;
            note_recovery(&inst);
            let report = fotela_core::time_zone::run(&inst, &library, &zone, from.as_deref(), to.as_deref(), apply)?;
            print(json, &report, || {
                println!("zone {} ({})", report.zone, report.zone_data);
                println!(
                    "{} {}, {} outside the dates given, {} changed since and left alone",
                    report.converted,
                    if report.applied { "converted" } else { "to convert" },
                    report.outside_range,
                    report.changed_since
                );
                if !report.applied {
                    println!("dry run: nothing was written; run again with --apply to record this");
                }
            });
        }
        Command::Verify { full, library } => {
            let inst = Instance::open_read_only(&data()?, env()?)?;
            let report = inst.verify(library.as_deref(), VerifyOptions { full })?;
            print(json, &report, || {
                for issue in &report.errors {
                    println!(
                        "ERROR   [{}] {} {}: {}",
                        issue.library, issue.kind, issue.subject, issue.detail
                    );
                }
                for issue in &report.warnings {
                    println!(
                        "warning [{}] {} {}: {}",
                        issue.library, issue.kind, issue.subject, issue.detail
                    );
                }
                println!("{}", report.summary());
            });
            return Ok(report.ok());
        }
        Command::Rebuild => {
            let mut inst = Instance::open(&data()?, env()?)?;
            note_recovery(&inst);
            let report = inst.rebuild_index()?;
            print(json, &report, || {
                for lib in &report.libraries {
                    println!(
                        "{}: {} assets, {} journal records ({} references to things that no longer exist)",
                        lib.slug, lib.sidecars, lib.journal_records, lib.skipped_refs
                    );
                    for p in &lib.problems {
                        println!("  problem: {p}");
                    }
                }
                println!("index rebuilt in {} ms", report.elapsed_ms);
            });
            return Ok(report.libraries.iter().all(|l| l.problems.is_empty()));
        }
        Command::Repair(args) => {
            let mut inst = Instance::open(&data()?, env()?)?;
            note_recovery(&inst);
            let report = if args.adopt_orphans {
                inst.adopt_orphans(args.library.as_deref())?
            } else {
                Default::default()
            };
            let pairing = if args.pair_live_photos {
                Some(inst.pair_live_photos(args.library.as_deref(), args.apply)?)
            } else {
                None
            };
            let show_adopted = || {
                for a in &report.adopted {
                    println!("adopted {a}");
                }
                for (what, why) in &report.left {
                    println!("left    {what}: {why}");
                }
                println!("{} adopted, {} left alone", report.adopted.len(), report.left.len());
            };
            match &pairing {
                None => print(json, &report, || {
                    if !args.adopt_orphans {
                        if inst.recovery_notes().is_empty() {
                            println!("nothing to repair");
                        }
                        return;
                    }
                    show_adopted();
                }),
                Some(pairing) if json && args.adopt_orphans => {
                    print(json, &serde_json::json!({ "adopt": report, "pair": pairing }), || {})
                }
                Some(pairing) => print(json, pairing, || {
                    if args.adopt_orphans {
                        show_adopted();
                    }
                    for p in &pairing.paired {
                        let said = if pairing.applied { "paired " } else { "would pair" };
                        println!("{said} {} into {}", p.absorbed, p.kept);
                    }
                    for s in &pairing.skipped {
                        println!("skipped {}: {} ({})", s.content_identifier, s.reason, s.assets.join(", "));
                    }
                    println!("{} paired, {} groups left alone", pairing.paired.len(), pairing.skipped.len());
                    if !pairing.applied {
                        println!("dry run: nothing was written; run again with --apply to merge");
                    }
                }),
            }
        }
        Command::Status => {
            let inst = Instance::open_read_only(&data()?, env()?)?;
            let status = inst.status()?;
            print(json, &status, || {
                println!(
                    "{} ({:?} mode, format {})",
                    status.data_dir, status.mode, status.format_version
                );
                for lib in &status.libraries {
                    println!(
                        "  {}: {} assets ({} in trash), {} files, {}, {} albums, journal at {}",
                        lib.slug,
                        lib.assets,
                        lib.trashed,
                        lib.blobs,
                        human_bytes(lib.bytes),
                        lib.albums,
                        lib.journal_seq
                    );
                }
            });
        }
        Command::Serve {
            listening,
            share_listen,
            share_origin,
            no_login,
            empty_trash,
        } => {
            let instance = Instance::open(&data()?, env()?)?;
            // Never served without it: a document that cannot be read says nothing about who may see what.
            let accounts = instance.accounts()?;
            // Nor without the links: a damaged document is not taken as one with no links.
            let links = instance.links()?;
            // Nor without the family: a damaged document is not taken as a family with no members.
            let family = instance.family()?;
            let has_accounts = !accounts.accounts.is_empty();
            // A flag wins, and with one config.toml is not read: it is the way past a saved setting.
            // The share address saved in it: read only when no listening flag is given, and used
            // only when --share-listen is not.
            let mut saved_share = None;
            let (setting, from) = match listening.check(has_accounts, no_login)? {
                Some(given) => given,
                None => match instance.serve_settings()? {
                    Some(saved) => {
                        saved_share = saved.share_listen.map(|at| (at, saved.share_origins.clone()));
                        let checked = listening::Listening::check(
                            saved.listen,
                            &saved.origins,
                            saved.trust_proxy,
                            has_accounts,
                            no_login,
                        )
                        .map_err(|why| {
                            Failure::Usage(format!(
                                "{why}; this is the listening setting saved in config.toml: start with --port <n> (this computer only) or --listen to use another for this run"
                            ))
                        })?;
                        (checked, listening::Sources::all(listening::Source::Saved))
                    }
                    None => (
                        listening::Listening::default_setting(),
                        listening::Sources::all(listening::Source::Default),
                    ),
                },
            };
            let share = match (share_listen, saved_share) {
                (Some(at), _) => {
                    let origins: Vec<String> = share_origin.iter().cloned().collect();
                    let from = listening::Sources::flags("--share-listen", share_origin.is_some(), false);
                    let checked = listening::Listening::check_share(at, &origins, &setting, has_accounts, no_login)
                        .map_err(|why| Failure::Usage(format!("--share-listen: {why}")))?;
                    Some((checked, from))
                }
                (None, Some((at, origins))) => {
                    let checked = listening::Listening::check_share(at, &origins, &setting, has_accounts, no_login).map_err(|why| {
                        Failure::Usage(format!(
                            "{why}; this is the share address saved in config.toml: start with --share-listen to use another, or --port <n> to leave it out, for this run"
                        ))
                    })?;
                    Some((checked, listening::Sources::all(listening::Source::Saved)))
                }
                (None, None) => None,
            };
            if instance.mode() == fotela_protocol::Mode::Encrypted {
                passphrase::say_what_may_reach_the_disk();
            }
            let listen = setting.listen;
            let local_only = setting.listen.ip().is_loopback() && setting.origins.is_empty();
            let backup_tool_dir = env()?.storage.backup_tool;
            let backup_tool = fotela_core::backup::included(backup_tool_dir.as_deref());
            if !json {
                for o in setting.origins.iter().filter(|o| !o.https && !o.loopback) {
                    println!("{} is plain http: passwords and photos cross the network unencrypted", o.text);
                }
                for o in share.iter().flat_map(|(s, _)| &s.origins).filter(|o| !o.https && !o.loopback) {
                    println!("{} is plain http: guests' photos cross the network unencrypted", o.text);
                }
                for note in instance.recovery_notes() {
                    println!("{note}");
                }
                if !embedded::BUILT {
                    println!("This build came without the web page: the browser shows how to build it");
                }
                if !embedded::GUEST_BUILT {
                    println!("This build came without the guests' page: collect links open a page saying so");
                }
                match fotela_core::heif_decoder() {
                    Some(program) => println!("HEIC photos are decoded by {program}"),
                    None => println!("HEIC photos will show a placeholder: this build came without a decoder and none was found"),
                }
                match fotela_core::raw_helper() {
                    Some(program) => println!("DNG photos are developed by {program}"),
                    None => println!(
                        "DNG photos will show a placeholder: the RAW helper (fotela-raw) that comes with fotela was not found next to it or did not pass its check"
                    ),
                }
                match fotela_core::video_decoder() {
                    Some(program) => println!("Video thumbnails are made by {program}"),
                    None => println!(
                        "Video tiles will show a placeholder: this build came without a video decoder and none was found; videos still play"
                    ),
                }
                match &backup_tool {
                    Some(program) => println!("Backups are made by {program}"),
                    None => println!("Backups cannot be made: this build came without restic"),
                }
                if no_login {
                    println!("login is off for this run (--no-login): anyone using this computer is the administrator");
                }
                if empty_trash {
                    println!("Trash older than 30 days is emptied every day");
                }
            }
            let options = serve::Options {
                listening: setting,
                from,
                share,
                no_login,
                accounts,
                links,
                family,
                empty_trash,
                backup_tool,
                backup_tool_dir,
            };
            serve::serve(instance, options, |said| {
                use std::io::Write;
                let url = &said.url;
                let value = serde_json::json!({
                    "url": url,
                    "no_login": no_login,
                    "listen": said.listen,
                    "origins": said.origins,
                    "fixed": said.fixed,
                    "operator": said.operator,
                });
                let mut value = value;
                if let Some((at, names)) = &said.share {
                    value["share"] = serde_json::json!({ "listen": at, "origins": names });
                }
                print(json, &value, || {
                    if !said.fixed.is_empty() {
                        println!(
                            "an administrator cannot change what config.toml fixes: {}",
                            said.fixed.join(", ")
                        );
                    }
                    if let Some(socket) = &said.operator {
                        println!("whoever runs this server is answered at {socket}");
                    }
                    if let Some((at, names)) = &said.share {
                        match names.is_empty() {
                            true => println!("guests come in at {at}"),
                            false => println!("guests come in at {at} (reached as {})", names.join(", ")),
                        }
                    }
                    if local_only {
                        println!("serving at {url} (this computer only); Ctrl-C to stop")
                    } else if said.origins.is_empty() {
                        println!("serving at {url} (listening on {}); Ctrl-C to stop", said.listen)
                    } else {
                        println!(
                            "serving at {url} (listening on {}; reached as {}); Ctrl-C to stop",
                            said.listen,
                            said.origins.join(", ")
                        )
                    }
                });
                // A script waiting for the address reads it through a pipe.
                let _ = std::io::stdout().flush();
            })
            .map_err(|e| Failure::Usage(format!("cannot serve on {listen}: {e}")))?;
        }
        Command::Listen {
            command: ListenCommand::Set(asked),
        } => {
            if asked.address().is_none() {
                return Err(Failure::Usage(
                    "say where to listen: --port <n>, or --listen <address:port> with --origin".into(),
                ));
            }
            let inst = Instance::open(&data()?, env()?)?;
            let accounts = !inst.accounts()?.accounts.is_empty();
            let (setting, _) = asked.check(accounts, false)?.expect("an address was given");
            let mut saved = setting.saved();
            // The share address is not part of what is set here: the one saved stays.
            if let Some(old) = inst.serve_settings()? {
                (saved.share_listen, saved.share_origins) = (old.share_listen, old.share_origins);
            }
            inst.save_serve_settings(&saved)?;
            let report = ListenReport::of(&setting, "saved");
            print(json, &report, || {
                report.say();
                println!("fotela serve listens there from its next start");
            });
        }
        Command::Listen {
            command: ListenCommand::Show,
        } => {
            let inst = Instance::open_read_only(&data()?, env()?)?;
            let report = match inst.serve_settings()? {
                Some(saved) => ListenReport {
                    listen: saved.listen.to_string(),
                    origins: saved.origins,
                    trust_proxy: saved.trust_proxy.iter().map(ToString::to_string).collect(),
                    from: "saved",
                    url: listening::local_url(saved.listen),
                },
                None => ListenReport::of(&listening::Listening::default_setting(), "default"),
            };
            print(json, &report, || report.say());
        }
        Command::Operator { command } => {
            let settings = fotela_core::operator_settings_at(&data()?)?.ok_or_else(|| {
                Failure::Usage(
                    "config.toml has no [operator]: add it with socket = \"/an/absolute/path\" and start fotela serve again"
                        .into(),
                )
            })?;
            let (question, say): (_, fn(&serde_json::Value)) = match command {
                OperatorCommand::State => ("state", operator_cli::say_state),
                OperatorCommand::FirstLink => ("first_link", operator_cli::say_first_link),
                OperatorCommand::Reload => ("reload", operator_cli::say_reload),
            };
            let answer = operator_cli::ask(&settings.socket, question).map_err(Failure::Usage)?;
            print(json, &answer, || say(&answer));
        }
        Command::Originals { command } => {
            return match command {
                originals_cli::OriginalsCommand::Check(args) => originals_cli::check(args, json),
                originals_cli::OriginalsCommand::Status => {
                    originals_cli::status(&Instance::open_read_only(&data()?, env()?)?, json)
                }
                originals_cli::OriginalsCommand::TakeOver => originals_cli::take_over(&Instance::open(&data()?, env()?)?, json),
            };
        }
        Command::Debug {
            command: DebugCommand::Routes,
        } => {
            let routes: Vec<serde_json::Value> = serve::routes()
                .iter()
                .map(
                    |r| serde_json::json!({ "method": r.method, "path": r.path, "needs": r.needs.name(), "from": r.from.name(), "body": r.body.name(), "fixed_by": r.fixed_by.map(|s| s.name()), "goes_on": r.goes_on }),
                )
                .collect();
            println!("{}", serde_json::to_string_pretty(&routes).expect("routes serialise"));
        }
        Command::Debug {
            command: DebugCommand::Dump,
        } => {
            let inst = Instance::open_read_only(&data()?, env()?)?;
            print!("{}", inst.dump()?);
        }
        Command::Debug {
            command:
                DebugCommand::Op {
                    library,
                    op,
                    args,
                    op_id,
                },
        } => {
            let args: serde_json::Value =
                serde_json::from_str(&args).map_err(|e| Failure::Usage(format!("the arguments are not JSON: {e}")))?;
            let parsed = Op::parse(&op, &args)
                .map_err(|e| Failure::Usage(format!("bad arguments for {op}: {e}")))?
                .ok_or_else(|| Failure::Usage(format!("unknown operation {op:?}")))?;
            let inst = Instance::open(&data()?, env()?)?;
            note_recovery(&inst);
            let done = inst.submit(&library, parsed, op_id.as_deref(), "user:local")?;
            print(json, &done, || {
                if done.duplicate {
                    println!("already recorded as journal record {}", done.seq);
                } else {
                    println!("journal record {}", done.seq);
                }
            });
        }
    }
    Ok(true)
}

/// The command being run, as typed (`serve`, `library create`), for the lease record.
static COMMAND: std::sync::OnceLock<String> = std::sync::OnceLock::new();

fn main() -> ExitCode {
    let matches = <Cli as clap::CommandFactory>::command().get_matches();
    let mut names = Vec::new();
    let mut m = &matches;
    while let Some((name, sub)) = m.subcommand() {
        names.push(name.to_owned());
        m = sub;
    }
    let _ = COMMAND.set(names.join(" "));
    let cli = match <Cli as clap::FromArgMatches>::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(e) => e.exit(),
    };
    match run(cli) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(Failure::Data(message)) => {
            eprintln!("error: {message}");
            ExitCode::from(1)
        }
        Err(Failure::Usage(message)) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::utc_offset;

    #[test]
    fn offsets_are_written_as_utc_sign_hours_minutes() {
        assert_eq!(utc_offset(330), "UTC+05:30");
        assert_eq!(utc_offset(-300), "UTC-05:00");
        assert_eq!(utc_offset(0), "UTC+00:00");
        assert_eq!(utc_offset(-570), "UTC-09:30");
    }
}
