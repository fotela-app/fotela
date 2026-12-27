//! The socket on which `serve` answers whoever runs it (OpenSpec
//! `operator-channel`), made only where `[operator]` in `config.toml` names it.
//!
//! It is a way in beside the route table, for somebody who runs a server for
//! others and is not in their library. The system decides who may use it: the
//! socket has mode 0600, so the user `serve` runs as and root can connect, and
//! nobody else. One line of JSON is answered for each line that comes:
//! `{"v":1,"ask":"state"}` with `{"v":1,"ok":true,"state":{…}}`, or
//! `{"v":1,"ok":false,"error":"bad_request"}`.
//!
//! **Nothing here tells what is in a library.** What is answered is made of
//! [`Answer`] and [`Refused`], whose fields are numbers, times, switches and
//! words of the program itself. There is no `String` among them, so a name, a
//! path or a failure's sentence has no field to go into. A new field keeps to
//! that; the one text is a [`ResetPath`], made here from a token. What comes
//! in is never written to the log, and neither is a token.

use crate::console::Kind;
use crate::console::{StorageState, storage_state};
use crate::resources::originals_bytes;
use crate::serve::{App, blocking};
use fotela_core::links::NoFirstLink;
use fotela_protocol::Timestamp;
use serde::{Deserialize, Serialize, Serializer};
use std::io;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixSocket, UnixStream};
use tokio::sync::Semaphore;
use tokio::time::timeout;

/// The longest line that is read, its end included.
const MAX_LINE: u64 = 4096;
/// A connection that says nothing, or does not take its answer, is closed after this long.
const SILENT: Duration = Duration::from_secs(10);
/// The connections answered at once; another one waits.
const CONNECTIONS: usize = 4;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    v: u32,
    ask: Ask,
}

/// What can be asked; `fotela operator` has a command for each.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Ask {
    State,
    FirstLink,
    Reload,
}

/// What a question is answered with, under the question's name.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    State(State),
    FirstLink(FirstLink),
    Reload(InForce),
}

/// What `[operator]` sets that is read again without a restart, as it is in force now.
#[derive(Clone, Copy, Serialize)]
struct InForce {
    look_only: bool,
}

/// The link with which the first administrator sets their first password.
#[derive(Serialize)]
struct FirstLink {
    path: ResetPath,
    ends: Timestamp,
}

/// `/reset#<token>`, to be put after the address the server is reached at.
#[derive(Serialize)]
#[serde(transparent)]
struct ResetPath(String);

#[derive(Serialize)]
struct State {
    version: &'static str,
    uptime_seconds: u64,
    health: Health,
    #[serde(flatten)]
    in_force: InForce,
    /// What an administrator cannot change, by the names of `[fixed]`.
    fixed: Vec<&'static str>,
    /// The originals in the data directory, those in the trash too; an external library's are not.
    photo_bytes: u64,
    /// What waits for the storage, where the originals go to one.
    #[serde(skip_serializing_if = "Option::is_none")]
    originals: Option<StorageState>,
    backup: BackupState,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_failure: Option<Failed>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Health {
    Ok,
    /// The writer has stopped after an error: nothing is recorded until `serve` is started again.
    CannotRecord,
}

#[derive(Serialize)]
pub(crate) struct BackupState {
    pub(crate) set_up: bool,
    pub(crate) running: bool,
    /// The room all backups take; absent until the backup folder has been read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bytes: Option<u64>,
    /// When the newest complete backup was begun, as the folder says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) last_good: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) last_try: Option<Try>,
}

#[derive(Serialize)]
pub(crate) struct Try {
    pub(crate) time: Timestamp,
    pub(crate) result: Ended,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Ended {
    Complete,
    Incomplete,
    Failed,
}

#[derive(Serialize)]
struct Failed {
    #[serde(serialize_with = "kind_name")]
    job: Kind,
    time: Timestamp,
}

fn kind_name<S: Serializer>(kind: &Kind, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(kind.name())
}

/// Why a question was not answered.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Refused {
    /// No question, or one this version does not know.
    BadRequest,
    /// No first link: an account has, or had, a password, or there is more than one account.
    InUse,
    /// No first link: the one account signs in with the sign-in service.
    OutsideAccount,
    /// No first link: there is no administrator to make it for.
    NoAccount,
    /// `[operator]` cannot be read again, or is gone; the server goes on as it was.
    BadConfig,
    /// The server could not find it out; its log says why.
    Failed,
}

/// The line that answers.
fn written(answer: Result<Answer, Refused>) -> Vec<u8> {
    #[derive(Serialize)]
    struct Line {
        v: u32,
        ok: bool,
        #[serde(flatten, skip_serializing_if = "Option::is_none")]
        answer: Option<Answer>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<Refused>,
    }
    let (answer, error) = match answer {
        Ok(answer) => (Some(answer), None),
        Err(refused) => (None, Some(refused)),
    };
    let line = Line {
        v: 1,
        ok: error.is_none(),
        answer,
        error,
    };
    let mut line = serde_json::to_vec(&line).expect("an answer serialises");
    line.push(b'\n');
    line
}

/// Make the socket at `path`, to be called within the server's runtime. One that nobody answers on was
/// left by a server that was killed, and is replaced. Anything else there is left alone and is an error.
pub(crate) fn open(path: &Path) -> io::Result<UnixListener> {
    match path.symlink_metadata() {
        Ok(there) if !there.file_type().is_socket() => {
            return Err(io::Error::other("something that is not a socket is there"));
        }
        Ok(_) => match std::os::unix::net::UnixStream::connect(path) {
            Ok(_) => return Err(io::Error::other("another program answers there")),
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {}
            Err(e) => return Err(e),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    // Under another name until it has its mode, and not listening before: nobody connects to it
    // while the system would still let them.
    let new = path.with_file_name(format!(".fotela-{}", std::process::id()));
    let made = (|| {
        let _ = std::fs::remove_file(&new);
        let socket = UnixSocket::new_stream()?;
        socket.bind(&new)?;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o600))?;
        let listener = socket.listen(16)?;
        std::fs::rename(&new, path)?;
        Ok(listener)
    })();
    if made.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    made
}

/// Answer on `listener` for as long as the server runs.
pub(crate) fn serve(app: Arc<App>, listener: UnixListener) {
    tokio::spawn(async move {
        let places = Arc::new(Semaphore::new(CONNECTIONS));
        loop {
            let place = places.clone().acquire_owned().await.expect("it is never closed");
            let Ok((stream, _)) = listener.accept().await else {
                // Such as no file left to open: it passes, and is not asked for again at once.
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            };
            let app = app.clone();
            tokio::spawn(async move {
                converse(&app, stream).await;
                drop(place);
            });
        }
    });
}

/// Answer the lines of one connection, until it ends, falls silent or sends a line that is too long.
async fn converse(app: &Arc<App>, stream: UnixStream) {
    let mut stream = BufReader::new(stream);
    loop {
        let mut line = Vec::new();
        let mut read = (&mut stream).take(MAX_LINE + 1);
        match timeout(SILENT, read.read_until(b'\n', &mut line)).await {
            Ok(Ok(n)) if n > 0 => {}
            _ => return,
        }
        let too_long = line.len() as u64 > MAX_LINE;
        let answer = match too_long {
            true => Err(Refused::BadRequest),
            false => answer(app, &line).await,
        };
        match timeout(SILENT, stream.write_all(&written(answer))).await {
            Ok(Ok(())) if !too_long => {}
            _ => return,
        }
    }
}

async fn answer(app: &Arc<App>, line: &[u8]) -> Result<Answer, Refused> {
    let Ok(Line { v: 1, ask }) = serde_json::from_slice(line) else {
        return Err(Refused::BadRequest);
    };
    match ask {
        Ask::State => state(app).await.map(Answer::State),
        Ask::FirstLink => first_link(app).await.map(Answer::FirstLink),
        Ask::Reload => reload(app).await.map(Answer::Reload),
    }
}

/// Read `[operator]` again. The switch is thrown on the writer thread: once this has answered that the
/// server is look only, nothing asked for before is still to be recorded.
async fn reload(app: &Arc<App>) -> Result<InForce, Refused> {
    let writer = app.writer.clone();
    let read = tokio::task::spawn_blocking(move || {
        writer.run(|inst| {
            // Whatever is wrong with the file is no reason to stop the writer.
            Ok(inst.operator_settings().ok().flatten().map(|now| {
                let was = inst.look_only().is_on();
                inst.set_look_only(now.look_only);
                (was, now.look_only)
            }))
        })
    });
    match read.await {
        Ok(Ok(Some((was, look_only)))) => {
            match (was, look_only) {
                (false, true) => eprintln!("operator: the server is look only now"),
                (true, false) => eprintln!("operator: the server is no longer look only"),
                _ => {}
            }
            Ok(InForce { look_only })
        }
        Ok(Ok(None)) => Err(Refused::BadConfig),
        _ => Err(Refused::Failed),
    }
}

async fn first_link(app: &Arc<App>) -> Result<FirstLink, Refused> {
    match crate::invitations::first_link(app).await {
        Ok(Ok((token, ends))) => {
            eprintln!("operator: a link for the first administrator's password was made");
            let path = ResetPath(format!("/reset#{token}"));
            Ok(FirstLink { path, ends })
        }
        Ok(Err(NoFirstLink::InUse)) => Err(Refused::InUse),
        Ok(Err(NoFirstLink::Outside)) => Err(Refused::OutsideAccount),
        Ok(Err(NoFirstLink::NoAccount)) => Err(Refused::NoAccount),
        Err(_) => Err(Refused::Failed),
    }
}

async fn state(app: &Arc<App>) -> Result<State, Refused> {
    let libraries = blocking(app, |v| v.library_counts()).await.map_err(|_| Refused::Failed)?;
    Ok(State {
        version: env!("CARGO_PKG_VERSION"),
        uptime_seconds: app.resources.uptime_seconds(),
        health: match app.writer.stopped() {
            true => Health::CannotRecord,
            false => Health::Ok,
        },
        in_force: InForce {
            look_only: app.look_only.is_on(),
        },
        fixed: app.fixed.names(),
        photo_bytes: originals_bytes(app, &libraries),
        originals: storage_state(app).await.map_err(|_| Refused::Failed)?,
        backup: app.backup.for_operator(),
        last_failure: app.jobs.last_failure().map(|(job, time)| Failed { job, time }),
    })
}
