//! One `fotela serve`, run as a child process: its output goes to
//! `serve.log`, and what it says there tells when it serves and why it
//! stopped.

use nix::sys::signal::{Signal, kill, killpg};
use nix::unistd::Pid;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long `serve` has to stop after SIGTERM before it is killed.
const STOP_WITHIN: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(50);

/// What the child said that matters: fotela prints `serving at <url> ...`
/// once it listens, and `error: <sentence>` when it refuses.
#[derive(Default)]
struct Said {
    serving: Option<String>,
    error: Option<String>,
}

/// How a `fotela serve` ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    pub status: ExitStatus,
    /// fotela's own sentence, without its `error: `, when it gave one.
    pub sentence: Option<String>,
}

impl Ended {
    /// fotela's sentence, or failing one, what the exit status says.
    pub fn sentence(&self, log: &Path) -> String {
        if let Some(sentence) = &self.sentence {
            return sentence.clone();
        }
        let how = match (self.status.code(), self.status.signal()) {
            (Some(code), _) => format!("with exit code {code}"),
            (None, Some(signal)) => format!("on signal {signal}"),
            (None, None) => "for no reason given".into(),
        };
        format!("fotela stopped {how}; its log is {}", log.display())
    }
}

pub struct Server {
    child: Mutex<Child>,
    said: Arc<Mutex<Said>>,
    readers: Mutex<Vec<std::thread::JoinHandle<()>>>,
    /// Set once the child has been seen to end.
    ended: Mutex<Option<Ended>>,
    log: PathBuf,
}

impl Server {
    /// Start `fotela serve --data <data_dir>`, with `--port <port>` when one
    /// is given, its output appended to `<log_dir>/serve.log`. It runs in a
    /// process group of its own, so that what it starts (restic, the
    /// decoders) stops with it.
    pub fn spawn(fotela: &Path, data_dir: &Path, port: Option<u16>, log_dir: &Path) -> io::Result<Server> {
        let (log, file) = open_log(log_dir)?;
        let mut command = Command::new(fotela);
        command.arg("serve").arg("--data").arg(data_dir);
        if let Some(port) = port {
            command.arg("--port").arg(port.to_string());
        }
        writeln!(&*file.lock().unwrap(), "== {command:?}")?;
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|e| io::Error::new(e.kind(), format!("{} cannot be run: {e}", fotela.display())))?;
        let said = Arc::new(Mutex::new(Said::default()));
        let readers = vec![
            copy_lines(
                child.stdout.take().expect("piped"),
                file.clone(),
                said.clone(),
                |said, line| {
                    if said.serving.is_none()
                        && let Some(rest) = line.strip_prefix("serving at ")
                    {
                        said.serving = rest.split_whitespace().next().map(str::to_owned);
                    }
                },
            ),
            copy_lines(child.stderr.take().expect("piped"), file, said.clone(), |said, line| {
                if let Some(sentence) = line.strip_prefix("error: ") {
                    said.error = Some(sentence.to_owned());
                }
            }),
        ];
        Ok(Server {
            child: Mutex::new(child),
            said,
            readers: Mutex::new(readers),
            ended: Mutex::new(None),
            log,
        })
    }

    pub fn pid(&self) -> u32 {
        self.child.lock().unwrap().id()
    }

    /// The log its output goes to.
    pub fn log(&self) -> &Path {
        &self.log
    }

    /// Wait until this server said where it serves and that address answers:
    /// its address, or how it ended first. A port held by another program
    /// answers too, which is why the child's own word comes first. There is
    /// no time limit: `serve` repairs and rebuilds at start when it must.
    pub fn wait_until_serving(&self) -> Result<String, Ended> {
        loop {
            if let Some(ended) = self.ended() {
                return Err(ended);
            }
            let serving = self.said.lock().unwrap().serving.clone();
            if let Some(url) = serving
                && answers(&url)
            {
                return Ok(url);
            }
            std::thread::sleep(POLL);
        }
    }

    /// Wait until it ends, by itself or by `stop`.
    pub fn wait_until_ended(&self) -> Ended {
        loop {
            if let Some(ended) = self.ended() {
                return ended;
            }
            std::thread::sleep(POLL * 4);
        }
    }

    /// Stop it: SIGTERM, and SIGKILL after ten seconds.
    pub fn stop(&self) -> Ended {
        if self.ended().is_none() {
            // Our own child, which has not been reaped.
            let _ = kill(Pid::from_raw(self.pid() as i32), Signal::SIGTERM);
            let deadline = Instant::now() + STOP_WITHIN;
            while self.ended().is_none() && Instant::now() < deadline {
                std::thread::sleep(POLL);
            }
            if self.ended().is_none() {
                let _ = self.child.lock().unwrap().kill();
            }
        }
        self.wait_until_ended()
    }

    /// How it ended, once it has. The first time it is seen to have ended,
    /// anything it started that still runs gets SIGTERM, as launchd does
    /// when a service ends, and the rest of its output is read.
    fn ended(&self) -> Option<Ended> {
        let mut ended = self.ended.lock().unwrap();
        if ended.is_none() {
            let mut child = self.child.lock().unwrap();
            let status = child.try_wait().ok().flatten()?;
            // The group is named by the child's pid (`process_group(0)`); it
            // was reaped just now, so the number is not anyone else's yet.
            // ESRCH when the group is empty is fine.
            let _ = killpg(Pid::from_raw(child.id() as i32), Signal::SIGTERM);
            // Its pipes close when it exits, unless something it started
            // still holds them: then the readers are left to finish alone.
            let deadline = Instant::now() + Duration::from_secs(1);
            for reader in self.readers.lock().unwrap().drain(..) {
                while !reader.is_finished() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            let sentence = self.said.lock().unwrap().error.clone();
            *ended = Some(Ended { status, sentence });
        }
        ended.clone()
    }
}

impl Drop for Server {
    /// A server is never left running by an app that lost track of it.
    fn drop(&mut self) {
        if self.ended().is_none() {
            self.stop();
        }
    }
}

/// Run `fotela init <dir>`, its output appended to the log: fotela's
/// sentence when it refuses.
pub fn init(fotela: &Path, dir: &Path, log_dir: &Path) -> Result<(), String> {
    let output = Command::new(fotela)
        .arg("init")
        .arg(dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{} cannot be run: {e}", fotela.display()))?;
    if let Ok((_, file)) = open_log(log_dir) {
        let mut file = file.lock().unwrap();
        let _ = writeln!(file, "== fotela init {:?}", dir);
        let _ = file.write_all(&output.stdout);
        let _ = file.write_all(&output.stderr);
    }
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let sentence = stderr.lines().rev().find_map(|l| l.strip_prefix("error: "));
    Err(sentence.unwrap_or(stderr.trim()).to_owned())
}

fn open_log(log_dir: &Path) -> io::Result<(PathBuf, Arc<Mutex<File>>)> {
    std::fs::create_dir_all(log_dir)?;
    let path = log_dir.join("serve.log");
    let file = File::options().create(true).append(true).open(&path)?;
    Ok((path, Arc::new(Mutex::new(file))))
}

/// Copy each line of `from` into the log, and let `note` see it.
fn copy_lines(
    from: impl Read + Send + 'static,
    log: Arc<Mutex<File>>,
    said: Arc<Mutex<Said>>,
    note: fn(&mut Said, &str),
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for line in BufReader::new(from).lines() {
            let Ok(line) = line else { break };
            let _ = writeln!(log.lock().unwrap(), "{line}");
            note(&mut said.lock().unwrap(), &line);
        }
    })
}

/// Whether an HTTP server answers at `url` (`http://host:port`).
fn answers(url: &str) -> bool {
    let Some(authority) = url.strip_prefix("http://").map(|rest| rest.split('/').next().unwrap_or(rest)) else {
        return false;
    };
    let Some(address) = authority.to_socket_addrs().ok().and_then(|mut a| a.next()) else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_secs(1)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let request = format!("GET / HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut first = [0u8; 9];
    stream.read_exact(&mut first).is_ok() && first.starts_with(b"HTTP/1.")
}
