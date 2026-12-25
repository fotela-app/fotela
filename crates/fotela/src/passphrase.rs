//! The passphrase of an encrypted data directory. It comes on standard input and nowhere else: a
//! flag or a variable can be read by others on the computer, and a file would lie beside what it
//! opens. Whoever hands it in, a person or a program, writes it as the first line.

use std::io::{IsTerminal, Write};
use std::path::Path;

use clap::Subcommand;
use fotela_core::{Env, Error, Instance, Opener, Passphrase, RecoveryCode, Typed};
use zeroize::Zeroizing;

use crate::Failure;

#[derive(Subcommand)]
pub enum PassphraseCommand {
    /// Set another passphrase. Standard input holds the current one, and the new one on the next
    /// line; without that line fotela makes it.
    Change,
    /// Set another passphrase when the current one is lost
    Reset {
        /// Standard input holds the recovery code in place of the passphrase
        #[arg(long, required = true)]
        recovery_code: bool,
    },
}

/// The next line of standard input without its end; none for an empty one or at the end. `prompt`
/// is shown at a terminal only.
pub(crate) fn line(prompt: &str) -> Result<Option<Zeroizing<String>>, Failure> {
    if at_a_terminal() {
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
    }
    let mut line = Zeroizing::new(String::new());
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| Failure::Usage(format!("cannot read standard input: {e}")))?;
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    Ok((!line.is_empty()).then_some(line))
}

fn at_a_terminal() -> bool {
    std::io::stdin().is_terminal()
}

/// Keeps the memory of this process, which is about to hold the keys, out of core dumps, and on
/// Linux from the user's other programs.
fn keep_memory_private() {
    #[cfg(unix)]
    {
        use rustix::process::{Resource, Rlimit, setrlimit};
        let none = Rlimit {
            current: Some(0),
            maximum: Some(0),
        };
        if let Err(e) = setrlimit(Resource::Core, none) {
            eprintln!("warning: a crash may write the keys to the disk (core dumps cannot be turned off: {e})");
        }
    }
    #[cfg(target_os = "linux")]
    let _ = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable);
}

/// What `serve` cannot keep off the disk of this computer, said at each start.
pub fn say_what_may_reach_the_disk() {
    #[cfg(target_os = "linux")]
    if std::fs::read_to_string("/proc/swaps").is_ok_and(|s| swaps_to_disk(&s)) {
        eprintln!(
            "warning: this computer has swap, so photos and keys in memory may be written to its disk: turn swap off, or encrypt it"
        );
    }
    #[cfg(target_os = "macos")]
    eprintln!(
        "warning: on macOS a photo or video is written to the disk in the clear for the moment it is decoded: use this for trying things out"
    );
}

/// Whether `/proc/swaps` lists anything but compressed memory.
#[cfg_attr(
    not(target_os = "linux"),
    allow(dead_code, reason = "called on Linux only, tested everywhere")
)]
fn swaps_to_disk(swaps: &str) -> bool {
    let mut names = swaps.lines().skip(1).filter_map(|l| l.split_whitespace().next());
    names.any(|name| !name.starts_with("/dev/zram"))
}

/// For [`Env::passphrase`].
pub fn ask() -> fotela_core::Result<Typed> {
    keep_memory_private();
    let missing = "this data directory is encrypted: give its passphrase as the first line of standard input";
    match line("Passphrase of the data directory (it will be shown as you type): ") {
        Ok(Some(line)) => Ok(Typed::new(&line)),
        Ok(None) => Err(Error::Environment(missing.into())),
        Err(Failure::Usage(why) | Failure::Data(why)) => Err(Error::Environment(why)),
    }
}

/// The same for the recovery code, where that is to open a backup.
pub fn ask_recovery_code() -> fotela_core::Result<Typed> {
    keep_memory_private();
    match line("Recovery code: ") {
        Ok(Some(line)) => Ok(Typed::new(&line)),
        Ok(None) => Err(Error::Environment("no recovery code on standard input".into())),
        Err(Failure::Usage(why) | Failure::Data(why)) => Err(Error::Environment(why)),
    }
}

/// The same environment with the passphrase of `data` already read, where it has one: for a command
/// that reads something else from standard input after it.
pub fn asked(mut env: Env, data: &Path) -> Result<Env, Failure> {
    if Instance::is_encrypted(data)? {
        let typed = ask()?;
        env.passphrase = Some(Box::new(move || Ok(typed.clone())));
    }
    Ok(env)
}

/// A new passphrase: the one given, or one fotela makes and has to tell.
fn new_passphrase(prompt: &str) -> Result<(Passphrase, Option<Zeroizing<String>>), Failure> {
    match line(prompt)? {
        Some(line) => {
            let taken = Typed::new(&line).new_passphrase();
            let taken = taken
                .map_err(|why| Failure::Usage(format!("{why}; leave the line empty and fotela makes one, which is safer")))?;
            Ok((taken, None))
        }
        None => {
            let made = code()?;
            Ok((made.passphrase(), Some(made.grouped())))
        }
    }
}

fn code() -> Result<RecoveryCode, Failure> {
    RecoveryCode::random().map_err(|e| Failure::Usage(e.to_string()))
}

const NEW: &str = "New passphrase, 16 characters or more (it will be shown as you type; empty: fotela makes one): ";

pub fn init(dir: &Path, env: &Env, json: bool) -> Result<(), Failure> {
    keep_memory_private();
    let (passphrase, made) = new_passphrase(NEW)?;
    let recovery = code()?;
    let shown = recovery.grouped();
    if at_a_terminal() {
        if let Some(made) = &made {
            eprintln!("The passphrase, needed at every start:  {}", **made);
        }
        eprintln!("The recovery code, for when it is lost: {}", *shown);
        eprintln!(
            "Write them down and keep them apart from this computer. They are not shown again, and without one of them every photo in {} is lost.",
            dir.display()
        );
        let back = line("Type the recovery code back: ")?;
        if back.is_none_or(|back| Typed::new(&back) != recovery.typed()) {
            return Err(Failure::Usage("that is not the recovery code; nothing was made".into()));
        }
    }
    let doc = Instance::init_encrypted(dir, env, &passphrase, &recovery)?;
    let mut answer = serde_json::to_value(&doc).expect("the document serialises");
    answer["recovery_code"] = shown.as_str().into();
    if let Some(made) = &made {
        answer["passphrase"] = made.as_str().into();
    }
    crate::print(json, &answer, || {
        println!("created data directory {} (encrypted mode)", dir.display());
        if !at_a_terminal() {
            if let Some(made) = &made {
                println!("passphrase: {}", **made);
            }
            println!("recovery code: {}", *shown);
        }
    });
    Ok(())
}

pub fn run(command: PassphraseCommand, data: &Path, env: &Env, json: bool) -> Result<(), Failure> {
    let old = match command {
        PassphraseCommand::Change => Opener::Passphrase(ask()?),
        PassphraseCommand::Reset { .. } => Opener::Recovery(ask_recovery_code()?),
    };
    let (new, made) = new_passphrase(NEW)?;
    Instance::set_passphrase(data, env, &old, &new)?;
    let mut answer = serde_json::json!({ "changed": true });
    if let Some(made) = &made {
        answer["passphrase"] = made.as_str().into();
    }
    crate::print(json, &answer, || {
        println!("the passphrase was changed; the recovery code stays the same");
        println!("backups made before still open with the old passphrase, and so does any copy of the disk from before");
        if let Some(made) = &made {
            println!("passphrase: {}", **made);
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::swaps_to_disk;

    #[test]
    fn swap_on_a_disk_is_told_from_none_and_from_compressed_memory() {
        let header = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n";
        let with = |lines: &str| swaps_to_disk(&format!("{header}{lines}"));
        assert!(!with(""));
        assert!(!with("/dev/zram0 partition 4194300 0 100\n"));
        assert!(with("/swap.img file 4194300 0 -2\n"));
        assert!(with("/dev/zram0 partition 1 0 100\n/dev/sda2 partition 1 0 -2\n"));
    }
}
