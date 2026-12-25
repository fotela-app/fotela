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

/// For [`Env::passphrase`].
pub fn ask() -> fotela_core::Result<Typed> {
    let missing = "this data directory is encrypted: give its passphrase as the first line of standard input";
    match line("Passphrase of the data directory (it will be shown as you type): ") {
        Ok(Some(line)) => Ok(Typed::new(&line)),
        Ok(None) => Err(Error::Environment(missing.into())),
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
        PassphraseCommand::Reset { .. } => {
            let code = line("Recovery code: ")?;
            let code = code.ok_or_else(|| Failure::Usage("no recovery code on standard input".into()))?;
            Opener::Recovery(Typed::new(&code))
        }
    };
    let (new, made) = new_passphrase(NEW)?;
    Instance::set_passphrase(data, env, &old, &new)?;
    let mut answer = serde_json::json!({ "changed": true });
    if let Some(made) = &made {
        answer["passphrase"] = made.as_str().into();
    }
    crate::print(json, &answer, || {
        println!("the passphrase was changed; the recovery code stays the same");
        if let Some(made) = &made {
            println!("passphrase: {}", **made);
        }
    });
    Ok(())
}
