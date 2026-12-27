//! `fotela originals check`: whether an S3-compatible storage does what keeping originals there
//! needs. It uses no data directory and leaves nothing in the storage.
//! `fotela originals status`: what of a data directory is not in its storage yet.

use crate::{Failure, human_bytes, print};
use clap::{Args, Subcommand};
use fotela_core::Instance;
use fotela_core::s3::{self, Access, Client, Fault, Grade, Patience};
use serde::Serialize;
use std::path::PathBuf;
use std::time::Duration;

/// How long a listing may be behind before that counts against the storage.
const LATE: Duration = Duration::from_secs(20);

#[derive(Subcommand)]
pub enum OriginalsCommand {
    /// Try whether an S3-compatible storage does what fotela needs. It makes a few files in a
    /// folder of its own there, about 60 MiB, and removes them again.
    Check(CheckArgs),
    /// How many originals are not in the storage yet, before the data directory goes to another
    /// server. While `fotela serve` runs, the page and `fotela operator state` say it.
    Status,
    /// Makes the folder in the storage this data directory's, on its new server or after it was
    /// restored from a backup. A server that had it ends within a minute, or when the file it is
    /// sending has gone, and deletes nothing there any more. Stop it first where you can.
    TakeOver,
}

#[derive(Args)]
pub struct CheckArgs {
    /// The storage's address, e.g. https://s3.example.
    #[arg(long, value_name = "URL")]
    endpoint: String,
    #[arg(long, default_value = "auto")]
    region: String,
    #[arg(long)]
    bucket: String,
    /// The folder in the bucket.
    #[arg(long, default_value = "fotela")]
    folder: String,
    /// A file with the key: its id on the first line and its secret on the second.
    #[arg(long, value_name = "FILE")]
    key_file: PathBuf,
}

#[derive(Serialize)]
struct Finding {
    question: &'static str,
    result: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    detail: String,
}

#[derive(Serialize)]
struct Report {
    usable: bool,
    findings: Vec<Finding>,
}

fn word(grade: Grade) -> &'static str {
    match grade {
        Grade::Good => "good",
        Grade::Weak => "weak",
        Grade::Bad => "bad",
    }
}

#[derive(Serialize)]
struct Status {
    /// Whether originals go to a storage at all.
    storage: bool,
    waiting: u64,
    waiting_bytes: u64,
    /// Files in the storage that are still to be deleted.
    to_delete: u64,
}

#[derive(Serialize)]
struct TakenOver {
    /// Whether another data directory had it before.
    from_another: bool,
}

pub fn take_over(inst: &Instance, json: bool) -> Result<bool, Failure> {
    let from_another = inst.take_over_originals()?;
    print(json, &TakenOver { from_another }, || match from_another {
        true => println!("The folder in the storage is this data directory's now. The other one's server stops."),
        false => println!("The folder in the storage is this data directory's."),
    });
    Ok(true)
}

/// `false`: something is not in the storage yet.
pub fn status(inst: &Instance, json: bool) -> Result<bool, Failure> {
    let found = inst.originals_waiting()?;
    let storage = found.is_some();
    let (waits, problem) = found.unwrap_or_default();
    if let Some(why) = problem {
        let most = waits.originals;
        return Err(Failure::Usage(format!(
            "the storage cannot be asked: {why}; {most} originals lie here, and some of them may be there too"
        )));
    }
    let status = Status {
        storage,
        waiting: waits.originals,
        waiting_bytes: waits.bytes,
        to_delete: waits.leaving,
    };
    print(json, &status, || {
        if !storage {
            println!("Originals stay in the data directory.");
            return;
        }
        match status.waiting {
            0 => println!("Every original is in the storage."),
            n => println!("{n} originals ({}) are only here.", human_bytes(status.waiting_bytes)),
        }
        if status.to_delete > 0 {
            println!("{} files are still to be deleted in the storage.", status.to_delete);
        }
    });
    Ok(status.waiting == 0)
}

/// `false`: originals cannot be kept there.
pub fn check(args: CheckArgs, json: bool) -> Result<bool, Failure> {
    let (key_id, secret) = Access::read_key(&args.key_file).map_err(Failure::Usage)?;
    let access = Access {
        endpoint: args.endpoint,
        region: args.region,
        bucket: args.bucket,
        folder: args.folder,
        key_id,
        secret,
    };
    let client = Client::new(access, Patience::default()).map_err(Failure::Usage)?;

    let mut findings = Vec::new();
    let ended = s3::check(&client, LATE, &mut |found| {
        let (result, detail) = (word(found.grade), found.detail);
        if !json {
            let more = if detail.is_empty() { "" } else { ": " };
            println!("{result:<5} {}{more}{detail}", found.what);
        }
        findings.push(Finding {
            question: found.what,
            result,
            detail,
        });
    });
    ended.map_err(|fault: Fault| Failure::Usage(format!("the storage cannot be checked: {fault}")))?;
    let usable = findings.iter().all(|f| f.result != word(Grade::Bad));
    let report = Report { usable, findings };
    print(json, &report, || match usable {
        true => println!("Originals can be kept there."),
        false => println!("Originals cannot be kept there."),
    });
    Ok(usable)
}
