//! `fotela backup set|unset|push|status`: a backup of the data directory in a
//! folder, while no server runs. Brief 05.

use crate::{Failure, env, human_bytes, print};
use clap::{Subcommand, ValueEnum};
use fotela_core::backup::{
    Copying, InStorage, OriginalsPlace, OriginalsTo, Progress, Report, RestoreOptions, Setup, Step, ToStorage, Whose,
};
use fotela_core::{Instance, OriginalsChoice};
use fotela_protocol::{InstanceId, Mode};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

#[derive(Subcommand)]
pub enum BackupCommand {
    /// Back up into a folder that is empty or already holds this data
    /// directory's backup. The folder is never created.
    Set {
        dir: PathBuf,
        /// Encrypt the backup with the password on the first line of standard
        /// input (at least 8 characters). Without it anyone who can read the folder can read the backup.
        #[arg(long)]
        password_stdin: bool,
        /// Also back up the files of external libraries (without it, their
        /// metadata only). Setting the same folder again without it turns it off.
        #[arg(long)]
        external: bool,
    },
    /// Stop backing up. What is in the folder stays.
    Unset,
    /// Make a backup now: exit 1 when it is incomplete.
    Push {
        /// Accept that metadata the last complete backup has is gone, for this backup.
        #[arg(long)]
        accept_gone: bool,
    },
    /// Where the backup goes and the newest backup there.
    Status,
    /// The backups in a folder, newest first. Needs neither the data directory nor a stopped server.
    List {
        /// The backup folder.
        #[arg(long, value_name = "DIR")]
        from: PathBuf,
        /// The folder's password, on the first line of standard input.
        #[arg(long)]
        password_stdin: bool,
    },
    /// Check that a backup folder is whole; with --full, read every stored byte. Exit 1 when it is not.
    Verify {
        #[arg(long, value_name = "DIR")]
        from: PathBuf,
        #[arg(long)]
        password_stdin: bool,
        /// Read all data, not only the structure. Slow.
        #[arg(long)]
        full: bool,
    },
    /// Restore a backup into a new data directory (one that does not exist or is empty) and verify it.
    /// Needs neither the data directory nor a stopped server. The copy has no watched folders: the
    /// original's are listed and set aside as `watch.json.restored`. It listens on the default: where
    /// the original listened is set aside as `config.toml.restored`.
    Restore {
        /// The backup folder.
        #[arg(long, value_name = "DIR")]
        from: PathBuf,
        /// The new data directory.
        target: PathBuf,
        /// A backup id (see `fotela backup list`); the newest by default.
        #[arg(long, value_name = "BACKUP_ID")]
        at: Option<String>,
        /// Where the files of external libraries go, into a folder per library; it must not exist or be empty.
        #[arg(long, value_name = "DIR")]
        external_to: Option<PathBuf>,
        /// The first line of standard input is the backup's password. For an encrypted backup the
        /// next line, or the first without this, is the passphrase from the day it was made.
        #[arg(long)]
        password_stdin: bool,
        /// That line is the recovery code in place of the passphrase.
        #[arg(long)]
        recovery_code: bool,
        /// Hash every original when verifying. Slow.
        #[arg(long)]
        full: bool,
        /// Where the originals go. Needed for a backup that has them beside restic's files, when
        /// there is no terminal to ask at.
        #[arg(long, value_name = "WHERE")]
        originals: Option<Originals>,
        #[command(flatten)]
        storage: Box<StorageArgs>,
    },
    /// Remove backups more than 30 days older than the newest: a dry run unless --apply. The newest
    /// backup and the newest complete one always stay, and while the newest is incomplete so does
    /// everything from the newest complete one onward.
    Prune {
        #[arg(long, value_name = "DIR")]
        from: PathBuf,
        #[arg(long)]
        password_stdin: bool,
        /// Remove them for good.
        #[arg(long)]
        apply: bool,
    },
}

/// With `--originals storage`. None of them but `--take-over` where it is the storage the backup
/// names and its key file is here.
#[derive(clap::Args)]
pub struct StorageArgs {
    /// Use the folder in the storage although a server has it, which then stops. Where it
    /// has libraries, at least one of them has to be in the backup.
    #[arg(long)]
    take_over: bool,
    /// Another storage than the backup names: its address, e.g. https://s3.example.
    #[arg(long, value_name = "URL", requires_all = ["bucket", "key_file"])]
    endpoint: Option<String>,
    #[arg(long, requires = "endpoint")]
    bucket: Option<String>,
    /// The folder in the bucket [default: fotela].
    #[arg(long, requires = "endpoint")]
    folder: Option<String>,
    /// [default: auto]
    #[arg(long, requires = "endpoint")]
    region: Option<String>,
    /// A file with the storage's key: its id on the first line and its secret on the second. The
    /// new data directory reads it there from then on.
    #[arg(long, value_name = "FILE")]
    key_file: Option<PathBuf>,
}

impl StorageArgs {
    fn is_empty(&self) -> bool {
        !self.take_over && self.endpoint.is_none() && self.key_file.is_none()
    }

    fn to_storage(&self) -> ToStorage {
        let place = self.endpoint.clone().zip(self.bucket.clone());
        ToStorage {
            place: place.map(|(endpoint, bucket)| OriginalsPlace {
                endpoint,
                bucket,
                region: self.region.clone().unwrap_or_else(|| "auto".into()),
                folder: self.folder.clone().unwrap_or_else(|| "fotela".into()),
            }),
            key_file: self.key_file.clone(),
            take_over: self.take_over,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Originals {
    /// Into the new data directory
    Disk,
    /// Into a storage
    Storage,
}

const PASSWORD_MIN: usize = 8;
/// So many are named of the originals that are damaged or missing.
const NAMED: usize = 100;

/// Asked at a terminal only, for an encrypted backup.
fn ask_originals(env: &fotela_core::Env, options: &RestoreOptions) -> Result<Option<OriginalsTo>, Failure> {
    let asked = fotela_core::backup::restore_look(env, options)?;
    if !asked.encrypted {
        return Ok(None);
    }
    eprintln!(
        "This backup has {} originals, {}{}.",
        asked.originals,
        human_bytes(asked.bytes),
        if asked.copies { ", beside its files" } else { "" }
    );
    // Suggested is what the backup had, as far as this version can.
    let storage = asked.had_storage && env.storage.originals != OriginalsChoice::Refused;
    if storage {
        eprintln!("They were in a storage. `storage` uses that one again; for another one see --endpoint.");
    }
    let question = format!("Where do the originals go? [{}] ", if storage { "storage" } else { "disk" });
    let answer = crate::passphrase::line(&question)?;
    match where_to(answer.as_ref().map(|line| line.as_str()), storage) {
        Some(to) => Ok(Some(to)),
        None => Err(Failure::Usage("the originals go to `disk` or to `storage`".into())),
    }
}

/// `answer`: none for an empty line, which takes what was suggested.
fn where_to(answer: Option<&str>, storage_suggested: bool) -> Option<OriginalsTo> {
    let suggested = if storage_suggested { "storage" } else { "disk" };
    match answer.map(str::trim).filter(|line| !line.is_empty()).unwrap_or(suggested) {
        "disk" => Some(OriginalsTo::Disk),
        "storage" => Some(OriginalsTo::Storage(ToStorage::default())),
        _ => None,
    }
}

/// Asked at a terminal only: whether the folder in the storage may be used although a server has it.
fn ask_take_over(env: &fotela_core::Env, options: &RestoreOptions, storage: &mut ToStorage) -> Result<(), Failure> {
    let look = fotela_core::backup::restore_storage_look(env, options, storage)?;
    let Whose::Somebodys { libraries, unknown } = look else {
        return Ok(());
    };
    match libraries {
        0 => eprintln!(
            "The folder in the storage has no originals, but somebody has it: a server that was just set up, or a restore that stopped early."
        ),
        1 => eprintln!("The folder in the storage has the originals of one library, and another server may use it."),
        n => eprintln!("The folder in the storage has the originals of {n} libraries, and another server may use it."),
    }
    if unknown > 0 {
        eprintln!("Not in this backup: {unknown} of them, made after it. They stay as they are there.");
    }
    eprintln!("If it is taken over, that server stops, and only this copy goes on.");
    let answer = crate::passphrase::line("Take it over? [no] ")?;
    match answer.as_ref().map(|line| line.trim()) {
        Some("y" | "yes") => {
            storage.take_over = true;
            Ok(())
        }
        _ => Err(Failure::Usage(
            "nothing was restored: the folder in the storage stays as it is".into(),
        )),
    }
}

/// The first line of standard input; `minimum` is for a password being chosen, not one that exists.
fn read_password(minimum: bool) -> Result<String, Failure> {
    if std::io::stdin().is_terminal() {
        use std::io::Write;
        eprint!("Backup password (it will be shown as you type): ");
        let _ = std::io::stderr().flush();
    }
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| Failure::Usage(format!("cannot read standard input: {e}")))?;
    let password = match line.strip_suffix('\n') {
        Some(rest) => rest.strip_suffix('\r').unwrap_or(rest),
        None => line.as_str(),
    };
    if password.is_empty() {
        return Err(Failure::Usage("no password on standard input".into()));
    }
    if minimum && password.chars().count() < PASSWORD_MIN {
        return Err(Failure::Usage(format!(
            "the backup password must be at least {PASSWORD_MIN} characters"
        )));
    }
    Ok(password.to_owned())
}

fn seconds(n: u64) -> String {
    match n {
        0..=59 => format!("{n} s"),
        _ => format!("{} min {} s", n / 60, n % 60),
    }
}

/// `data` is what `--data` or `FOTELA_DATA` said; only the commands about this data directory need it.
pub fn run(command: BackupCommand, json: bool, data: Option<PathBuf>) -> Result<bool, Failure> {
    let data = || {
        data.clone()
            .ok_or_else(|| Failure::Usage("no data directory: pass --data <DIR> or set FOTELA_DATA".into()))
    };
    let note_recovery = |inst: &Instance| {
        if !json {
            for note in inst.recovery_notes() {
                eprintln!("recovery: {note}");
            }
        }
    };
    match command {
        BackupCommand::Set {
            dir,
            password_stdin,
            external,
        } => {
            let (data, env) = (data()?, crate::passphrase::asked(env()?, &data()?)?);
            let password = if password_stdin { Some(read_password(true)?) } else { None };
            let tool = env.storage.backup_tool.clone();
            let inst = Instance::open(&data, env)?;
            note_recovery(&inst);
            let encrypted = inst.mode() == Mode::Encrypted;
            let folder = inst.backup_check_folder(&dir)?;
            let recorded = inst.backup_recorded()?;
            let instance = InstanceId::parse(&inst.status()?.instance_id)
                .map_err(|_| Failure::Data("the instance document holds no usable id".into()))?;
            let doc = fotela_core::backup::prepare_known(
                tool.as_deref(),
                &instance,
                &folder,
                Setup {
                    password: password.as_deref(),
                    external,
                    encrypted,
                },
                recorded.as_ref(),
            )?;
            inst.backup_record(&doc)?;
            let view = inst
                .backup()?
                .ok_or_else(|| Failure::Data("backup.json was not written".into()))?;
            print(json, &view, || {
                println!("backing up to {}", view.dir);
                if view.password {
                    println!("Losing the password loses the backup: keep it somewhere else too.");
                } else if encrypted {
                    println!(
                        "The backup is encrypted: it opens with the passphrase of this data directory from the day it is made."
                    );
                } else {
                    println!("There is no password: anyone who can read that folder can read the backup.");
                }
                if view.external {
                    println!("The files of external libraries are in the backup too.");
                } else {
                    println!("The files of external libraries are not in the backup; add --external for that.");
                }
                println!("Make the first backup with: fotela backup push");
            });
        }
        BackupCommand::Unset => {
            let inst = Instance::open(&data()?, env()?)?;
            note_recovery(&inst);
            // A document that cannot be read can still be removed.
            let before = inst.backup().ok().flatten();
            let was_set = inst.backup_unset()?;
            print(json, &serde_json::json!({ "was_set": was_set }), || match &before {
                Some(view) if was_set => println!("no longer backing up; what is in {} stays", view.dir),
                _ => println!("no backup was set up"),
            });
        }
        BackupCommand::Push { accept_gone } => {
            let inst = Instance::open(&data()?, env()?)?;
            note_recovery(&inst);
            let tty = !json && std::io::stderr().is_terminal();
            let progress = move |_: Step, p: Progress| {
                // A step that only begins says nothing to count.
                if tty && p.files_total > 0 {
                    eprint!(
                        "\r{} of {} files, {} of {}   ",
                        p.files_done,
                        p.files_total,
                        human_bytes(p.bytes_done),
                        human_bytes(p.bytes_total)
                    );
                }
            };
            // The lock on the data directory is held until the push has ended.
            let stop = AtomicBool::new(false);
            let push = || {
                let copied = match inst.backup_ahead()? {
                    Some(mut ahead) => {
                        if tty {
                            let to_fetch = ahead.to_fetch()?;
                            eprintln!(
                                "originals to be copied into the backup folder: {} ({})",
                                to_fetch.originals,
                                human_bytes(to_fetch.bytes)
                            );
                        }
                        Some(ahead.run(&progress, &stop)?)
                    }
                    None => None,
                };
                let begun = inst.backup_begin()?.accept_gone(accept_gone);
                begun.with(copied).run(&progress, &stop)
            };
            let result = push();
            if tty {
                eprintln!();
            }
            let report: Report = result?;
            print(json, &report, || print_report(&report));
            return Ok(report.complete);
        }
        BackupCommand::Status => {
            let inst = Instance::open_read_only(&data()?, env()?)?;
            let Some(status) = inst.backup_status()? else {
                print(json, &serde_json::json!({ "configured": false }), || {
                    println!("no backup is set up; set one up with: fotela backup set <dir>")
                });
                return Ok(true);
            };
            let mut doc = serde_json::to_value(&status).expect("reports serialise");
            doc["configured"] = true.into();
            print(json, &doc, || {
                println!("backing up to {}", status.dir);
                println!("password: {}", if status.password { "yes" } else { "no" });
                if let Some(problem) = &status.problem {
                    println!("the folder could not be read: {problem}");
                }
                match &status.newest {
                    Some(n) => println!(
                        "newest backup {} from {}: {}",
                        n.backup_id,
                        n.time,
                        if n.complete { "complete" } else { "INCOMPLETE" }
                    ),
                    None if status.problem.is_none() => println!("no backup has been made yet"),
                    None => {}
                }
                if status.lacks_copies {
                    println!(
                        "copies of originals that this backup needs are missing in the folder: make a backup, which copies them again"
                    );
                }
            });
        }
        BackupCommand::List { from, password_stdin } => {
            let password = if password_stdin { Some(read_password(false)?) } else { None };
            let tool = env()?.storage.backup_tool;
            let listing = fotela_core::backup::list(tool.as_deref(), &from, password.as_deref())?;
            print(json, &listing, || {
                for b in &listing.backups {
                    let parts: Vec<&str> = b.parts.iter().map(|p| p.part.as_str()).collect();
                    println!(
                        "{} {} {} of {}: {}",
                        b.backup_id,
                        b.time,
                        if b.complete { "complete" } else { "INCOMPLETE" },
                        b.instance,
                        parts.join(", ")
                    );
                }
                if listing.backups.is_empty() {
                    println!("no backup in {}", from.display());
                }
                if listing.without_cut > 0 {
                    println!(
                        "{} snapshot(s) of backups that were not finished (they have no cut, so they cannot be restored)",
                        listing.without_cut
                    );
                }
                if listing.foreign > 0 {
                    println!("{} snapshot(s) that are not fotela's, left alone", listing.foreign);
                }
            });
        }
        BackupCommand::Verify {
            from,
            password_stdin,
            full,
        } => {
            let password = if password_stdin { Some(read_password(false)?) } else { None };
            let tool = env()?.storage.backup_tool;
            let verified = fotela_core::backup::verify(tool.as_deref(), &from, password.as_deref(), full)?;
            print(json, &verified, || {
                for problem in &verified.problems {
                    println!("PROBLEM {problem}");
                }
                if verified.ok {
                    println!(
                        "{} is whole{}",
                        from.display(),
                        if full {
                            " (all data was read)"
                        } else {
                            " (use --full to read all data)"
                        }
                    );
                } else {
                    println!("{} has {} problem(s)", from.display(), verified.problems.len());
                }
            });
            return Ok(verified.ok);
        }
        BackupCommand::Restore {
            from,
            target,
            at,
            external_to,
            password_stdin,
            recovery_code,
            full,
            originals,
            storage,
        } => {
            let originals = match originals {
                Some(Originals::Storage) => Some(OriginalsTo::Storage(storage.to_storage())),
                _ if !storage.is_empty() => {
                    return Err(Failure::Usage(
                        "--take-over, --endpoint and --key-file are for --originals storage".into(),
                    ));
                }
                Some(Originals::Disk) => Some(OriginalsTo::Disk),
                None => None,
            };
            let password = if password_stdin { Some(read_password(false)?) } else { None };
            let mut env = env()?;
            if recovery_code {
                env.passphrase = Some(Box::new(crate::passphrase::ask_recovery_code));
            }
            let had_external_to = external_to.is_some();
            let mut options = RestoreOptions {
                from,
                target: target.clone(),
                at,
                external_to,
                password,
                keys: None,
                recovery_code,
                full,
                originals,
            };
            if std::io::stdin().is_terminal() {
                if options.originals.is_none() {
                    options.originals = ask_originals(&env, &options)?;
                }
                if let Some(OriginalsTo::Storage(mut storage)) = options.originals.clone()
                    && !storage.take_over
                {
                    ask_take_over(&env, &options, &mut storage)?;
                    options.originals = Some(OriginalsTo::Storage(storage));
                }
            }
            if full && matches!(options.originals, Some(OriginalsTo::Storage(_))) && !json {
                let asked = fotela_core::backup::restore_look(&env, &options)?;
                eprintln!(
                    "--full: at the end {} originals, {}, are fetched from the storage to look at them",
                    asked.originals,
                    human_bytes(asked.bytes)
                );
            }
            let tty = !json && std::io::stderr().is_terminal();
            let how = Copying {
                progress: &|p| {
                    if tty && p.files_total == 0 && p.bytes_total > 0 {
                        eprint!("\r{} of {}   ", human_bytes(p.bytes_done), human_bytes(p.bytes_total));
                    }
                },
                waiting: &|time| {
                    if !json {
                        eprintln!(
                            "the folder in the storage is taken over; waiting {} seconds, so that the server that had it sees that and stops",
                            time.as_secs()
                        );
                    }
                },
                stop: &AtomicBool::new(false),
            };
            let restored = fotela_core::backup::restore_with(env, options, &how);
            if tty {
                eprintln!();
            }
            let restored = restored?;
            print(json, &restored, || {
                print_restored(&restored, &target, had_external_to);
                if recovery_code {
                    println!("set a new passphrase for the copy with: fotela passphrase reset --recovery-code");
                }
            });
            // Also where the copy could not be checked.
            let has_all = restored.originals_damaged.is_empty() && restored.originals_missing.is_empty();
            return Ok(restored.verify.ok() && has_all);
        }
        BackupCommand::Prune {
            from,
            password_stdin,
            apply,
        } => {
            let password = if password_stdin { Some(read_password(false)?) } else { None };
            let tool = env()?.storage.backup_tool;
            let pruned = fotela_core::backup::prune(tool.as_deref(), &from, password.as_deref(), apply)?;
            print(json, &pruned, || print_pruned(&pruned));
        }
    }
    Ok(true)
}

fn print_restored(restored: &fotela_core::backup::RestoreReport, target: &std::path::Path, had_external_to: bool) {
    println!(
        "restored backup {} from {} ({}) into {}",
        restored.backup_id,
        restored.time,
        if restored.complete { "complete" } else { "INCOMPLETE" },
        target.display()
    );
    if !restored.complete {
        println!("this backup was incomplete: some originals may be missing from the copy");
        if let Some(id) = &restored.newest_complete {
            println!("the newest complete backup is {id}: restore it into another folder with --at {id}");
        }
    }
    for w in &restored.watched {
        let library = w.library.as_deref().map(|l| format!(" for library {l}")).unwrap_or_default();
        println!(
            "watched folder {}{library}{} is not watched in the copy; the list is in watch.json.restored",
            w.dir,
            if w.delete_after_import {
                " (it removes files after import)"
            } else {
                ""
            }
        );
    }
    if restored.listening_set_aside {
        println!(
            "where the original listened is not used by the copy, which listens on 127.0.0.1:8470; the setting is in config.toml.restored, and `fotela listen set` changes it"
        );
    }
    if restored.search_helper_set_aside {
        println!("the search helper the original shared is not used by the copy; its setting is in config.toml.restored");
    }
    if restored.workers_set_aside {
        println!(
            "the photo workers of the original are not used by the copy, which sends its photos nowhere; their settings are in config.toml.restored"
        );
    }
    if restored.fixed_set_aside {
        println!(
            "what whoever ran the original had fixed is not fixed in the copy, where an administrator can change every setting; the list is in config.toml.restored"
        );
    }
    if restored.operator_set_aside {
        println!("the copy does not answer on the socket of whoever ran the original; the setting is in config.toml.restored");
    }
    if restored.sign_in_set_aside {
        println!(
            "nobody signs in to the copy with the sign-in service of the original, whose setting is in config.toml.restored; whoever did gets a password with `fotela account password <login>`"
        );
    }
    if let Some(there) = &restored.in_storage {
        print_in_storage(there);
    }
    if restored.originals_set_aside && restored.in_storage.is_some() {
        println!("the storage the original used is another one; its setting is in config.toml.restored");
    } else if restored.originals_set_aside {
        println!(
            "the copy keeps its originals in its own data directory and not in the storage of the original, whose setting is in config.toml.restored; to move it to a storage, back it up and restore that backup with --originals storage"
        );
    }
    let damaged = match restored.in_storage {
        Some(_) => "are damaged: no damaged copy was sent to the storage, and the backup keeps them",
        None => "came back damaged, as they are in the backup",
    };
    print_originals(&restored.originals_damaged, damaged);
    print_originals(&restored.originals_missing, "are missing: the backup has no copy of them");
    for slug in &restored.external {
        println!(
            "the files of the external library {slug} are in its own folder below --external-to; library.json still names the original folder"
        );
    }
    if had_external_to && restored.external.is_empty() && restored.external_not_restored.is_empty() {
        println!("the backup holds no files of external libraries, so there was nothing to put in --external-to");
    }
    for slug in &restored.external_not_restored {
        println!(
            "the files of the external library {slug} are in the backup and were not restored; add --external-to <dir> to restore them"
        );
    }
    let v = &restored.verify;
    for issue in &v.errors {
        println!(
            "ERROR   [{}] {} {}: {}",
            issue.library, issue.kind, issue.subject, issue.detail
        );
    }
    for issue in &v.warnings {
        println!(
            "warning [{}] {} {}: {}",
            issue.library, issue.kind, issue.subject, issue.detail
        );
    }
    println!(
        "verified: {} sidecars, {} originals ({} hashed), {} journal records: {} errors, {} warnings",
        v.sidecars,
        v.blobs,
        v.blobs_hashed,
        v.journal_records,
        v.errors.len(),
        v.warnings.len()
    );
}

fn print_in_storage(there: &InStorage) {
    println!(
        "the originals are in folder {} of bucket {}: {} were there, {} were sent ({})",
        there.folder,
        there.bucket,
        there.there,
        there.sent,
        human_bytes(there.sent_bytes)
    );
    if there.taken_over {
        println!("whoever had that folder deletes nothing there any more; stop that server if it still runs");
    }
    if there.newer > 0 {
        println!(
            "{} originals there are in no photo of this backup. Most are photos newer than it: `fotela repair --adopt-orphans` brings them back, without albums, tags and names. Some may have been deleted on purpose",
            there.newer
        );
    }
}

fn print_originals(all: &[String], what: &str) {
    if all.is_empty() {
        return;
    }
    println!("{} originals {what} (library and name):", all.len());
    for one in all.iter().take(NAMED) {
        println!("  {one}");
    }
    if all.len() > NAMED {
        println!("  and {} more", all.len() - NAMED);
    }
}

fn print_pruned(pruned: &fotela_core::backup::Pruned) {
    for b in &pruned.remove {
        println!(
            "{} {} {} from {}",
            if pruned.applied { "removed" } else { "would remove" },
            b.backup_id,
            if b.complete { "(complete)" } else { "(INCOMPLETE)" },
            b.time
        );
    }
    if !pruned.orphans.is_empty() {
        println!(
            "{} {} snapshot(s) of backups that were never finished",
            if pruned.applied { "removed" } else { "would remove" },
            pruned.orphans.len()
        );
    }
    for k in &pruned.keep {
        println!("keeps {} from {}: {}", k.backup.backup_id, k.backup.time, k.why);
    }
    if pruned.kept_orphans > 0 {
        println!(
            "keeps {} snapshot(s) of unfinished backups, not old enough or held",
            pruned.kept_orphans
        );
    }
    if pruned.foreign > 0 {
        println!("leaves {} snapshot(s) that are not fotela's alone", pruned.foreign);
    }
    if pruned.copies > 0 {
        println!(
            "{} {} copies of originals that no backup needs any more ({})",
            if pruned.applied { "removed" } else { "would remove" },
            pruned.copies,
            human_bytes(pruned.copies_bytes)
        );
    }
    if let Some(why) = &pruned.copies_kept {
        println!("keeps every copy of an original: {why}");
    }
    if pruned.remove.is_empty() && pruned.orphans.is_empty() {
        println!("no backup to remove");
        if pruned.applied {
            println!("data that no backup uses (an interrupted one leaves some) was removed");
        } else {
            println!("with --apply, data that no backup uses (an interrupted one leaves some) is removed");
        }
    } else if !pruned.applied {
        println!("dry run: nothing was removed; run again with --apply to remove");
    } else {
        println!("removed {} snapshot(s)", pruned.removed_snapshots);
    }
}

fn print_report(report: &Report) {
    println!(
        "backup {} is {}: {} added in {}",
        report.backup_id,
        if report.complete { "complete" } else { "INCOMPLETE" },
        human_bytes(report.bytes_added),
        seconds(report.seconds)
    );
    if report.copied > 0 {
        println!("{} originals copied ({})", report.copied, human_bytes(report.copied_bytes));
    }
    for p in &report.problems {
        let library = p.library.as_deref().map(|l| format!("{l}: ")).unwrap_or_default();
        let asset = p.asset_id.as_deref().map(|a| format!(" (asset {a})")).unwrap_or_default();
        println!("  {} {library}{}{asset}", p.wrong.to_uppercase(), p.file);
    }
    if !report.complete {
        println!("until a backup is complete again, nothing since the last complete one is pruned");
        if report.problems.iter().any(|p| p.asset_id.is_none() && p.wrong == "missing") {
            println!(
                "metadata that is gone: put it back from a backup (`fotela backup restore` into another folder), or run `fotela rebuild` and then `fotela repair --adopt-orphans`; `fotela backup push --accept-gone` accepts the loss"
            );
        }
    }
    for p in &report.external {
        let library = p.library.as_deref().map(|l| format!("{l}: ")).unwrap_or_default();
        println!(
            "  {} (external, not held against the backup) {library}{}",
            p.wrong.to_uppercase(),
            p.file
        );
    }
    for slug in &report.not_covered {
        println!("the originals of {slug} are not in this backup");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_answer_takes_what_was_suggested() {
        let storage = Some(OriginalsTo::Storage(ToStorage::default()));
        for empty in [None, Some(""), Some(" ")] {
            assert_eq!(where_to(empty, true), storage);
            assert_eq!(where_to(empty, false), Some(OriginalsTo::Disk));
        }
        assert_eq!(where_to(Some("disk"), true), Some(OriginalsTo::Disk));
        assert_eq!(where_to(Some("storage "), false), storage);
        assert_eq!(where_to(Some("yes"), true), None);
    }
}
