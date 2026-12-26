//! `fotela originals check`: whether an S3-compatible storage does what keeping originals there
//! needs. It uses no data directory and leaves nothing in the storage.

use crate::{Failure, print};
use clap::{Args, Subcommand};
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

/// `false`: originals cannot be kept there.
pub fn run(command: OriginalsCommand, json: bool) -> Result<bool, Failure> {
    let OriginalsCommand::Check(args) = command;
    let shown = args.key_file.display();
    let text = std::fs::read_to_string(&args.key_file).map_err(|e| Failure::Usage(format!("{shown}: {e}")))?;
    let (key_id, secret) = Access::parse_key(&text)
        .ok_or_else(|| Failure::Usage(format!("{shown}: it has to have two lines, the key's id and its secret")))?;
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
