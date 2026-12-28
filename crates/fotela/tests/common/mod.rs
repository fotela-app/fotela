//! Drive the real binary.
#![allow(dead_code, reason = "each test program uses a part of it")]

use fotela_media::testkit::{JpegSpec, MovSpec, jpeg, mov, png};
use fotela_protocol::LibraryId;
use fotela_store::s3::pretend::Pretend;
use fotela_store::s3::{Client, Patience};
use fotela_store::{BlobStore, DocScope, Durability, Fence, Keys, MetaStore, SealedStore, Storage, Stores, Typed};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output};

pub struct Cli {
    pub dir: tempfile::TempDir,
    encrypted: bool,
    /// Where its originals are, with `FOTELA_TEST_ORIGINALS=1`.
    pub storage: Option<Pretend>,
}

pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|e| panic!("not JSON ({e}):\n{}\n{}", self.stdout, self.stderr))
    }
    #[track_caller]
    pub fn ok(self) -> Self {
        assert_eq!(self.code, 0, "stdout:\n{}\nstderr:\n{}", self.stdout, self.stderr);
        self
    }
}

fn encrypted() -> bool {
    std::env::var_os("FOTELA_TEST_ENCRYPTED").is_some_and(|v| v == "1")
}

/// With `FOTELA_TEST_ORIGINALS=1` too, all originals of an encrypted [`Cli`] are in a storage.
fn stored() -> bool {
    std::env::var_os("FOTELA_TEST_ORIGINALS").is_some_and(|v| v == "1")
}

pub const PASSPHRASE: &str = "seven brown owls danced";

impl Cli {
    /// A data directory with one library, and a source directory holding
    /// twelve assets' worth of files: ten photos, a Live Photo, a screenshot.
    pub fn new() -> Self {
        Self::with(encrypted())
    }

    /// No data directory yet: for a test that puts one there. Never encrypted.
    pub fn empty() -> Self {
        Self::empty_in(tempfile::tempdir().unwrap())
    }

    pub fn empty_in(dir: tempfile::TempDir) -> Self {
        Self {
            dir,
            encrypted: false,
            storage: None,
        }
    }

    pub fn with(encrypted: bool) -> Self {
        Self::made(encrypted, encrypted && stored())
    }

    /// Encrypted and with its originals in a storage, however the tests are run.
    pub fn with_storage() -> Self {
        Self::made(true, true)
    }

    /// Encrypted and with its originals in the data directory, however the tests are run.
    pub fn on_the_disk() -> Self {
        Self::made(true, false)
    }

    fn made(encrypted: bool, stored: bool) -> Self {
        let mut this = Self {
            encrypted,
            ..Self::empty()
        };
        this.init(&this.data());
        if stored {
            this.store_originals();
        }
        this.run(&["library", "create", "family"]).ok();
        for n in 0..10u32 {
            let date = format!("2019:06:{:02} 08:00:{n:02}", 1 + n);
            let bytes = jpeg(&JpegSpec {
                date_time_original: Some(&date),
                payload: format!("photo {n}").as_bytes(),
                ..Default::default()
            });
            this.write(&format!("d{}/p{n}.jpg", n % 2), &bytes);
        }
        this.write(
            "IMG_1.HEIC",
            &jpeg(&JpegSpec {
                date_time_original: Some("2020:01:01 10:00:00"),
                payload: b"live still",
                ..Default::default()
            }),
        );
        this.write(
            "IMG_1.MOV",
            &mov(&MovSpec {
                duration_ms: 2500,
                payload: b"live video",
                ..Default::default()
            }),
        );
        this.write("shot.png", &png(b"shot"));
        this
    }
    /// A new data directory: encrypted with `FOTELA_TEST_ENCRYPTED=1`, for trying the whole suite
    /// on one. What looks at files or needs what such a directory refuses then fails.
    fn init(&self, dir: &Path) {
        let mut args = vec!["init", dir.to_str().unwrap()];
        if self.encrypted {
            std::fs::write(self.typed(), format!("{PASSPHRASE}\n")).unwrap();
            args.push("--encrypted");
        }
        self.run(&args).ok();
    }
    /// Has the data directory keep its originals in a new storage.
    pub fn store_originals(&mut self) {
        let storage = Pretend::start();
        let (access, key) = (storage.access("photos"), self.dir.path().join("storage-key"));
        std::fs::write(&key, format!("{}\n{}\n", access.key_id, *access.secret)).unwrap();
        let table = format!(
            "\n[originals]\nendpoint = {:?}\nbucket = {:?}\nfolder = {:?}\nkey_file = {key:?}\n",
            access.endpoint, access.bucket, access.folder
        );
        let config = self.data().join("config.toml");
        let text = std::fs::read_to_string(&config).unwrap() + &table;
        std::fs::write(config, text).unwrap();
        self.storage = Some(storage);
    }
    /// What is typed first at every command, when the data directory is encrypted.
    fn typed(&self) -> PathBuf {
        self.dir.path().join("typed")
    }
    pub fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }
    pub fn src(&self) -> PathBuf {
        self.dir.path().join("src")
    }
    pub fn write(&self, rel: &str, bytes: &[u8]) {
        let path = self.src().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_fotela"));
        cmd.args(args);
        // With every original in a storage a backup has a list, and nobody is there to be asked.
        if stored() && args.starts_with(&["backup", "restore"]) && !args.contains(&"--originals") {
            cmd.args(["--originals", "disk"]);
        }
        cmd.env("FOTELA_DATA", self.data())
            // Small batches so that a crash can fall between them; no
            // flushing, since a killed process says nothing about fsync.
            // A password hash at its real cost takes long enough to outlast
            // the waits the login tests measure.
            .env(
                "FOTELA_DEBUG_TUNING",
                "batch_files=4,durable=0,segment_max_records=3,password_memory_kib=64,password_passes=1,keyring_costs_nothing=1",
            )
            .env("FOTELA_DEBUG_ORIGINALS", "at_once")
            .env_remove("FOTELA_FAILPOINT");
        if self.encrypted {
            cmd.stdin(std::fs::File::open(self.typed()).unwrap());
        }
        cmd
    }
    fn finish(out: Output) -> Run {
        Run {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }
    pub fn run(&self, args: &[&str]) -> Run {
        Self::finish(self.command(args).output().unwrap())
    }
    /// Like `run`, with extra environment variables set for the command.
    pub fn run_with(&self, args: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> Run {
        let mut command = self.command(args);
        for (k, v) in env {
            command.env(k, v);
        }
        Self::finish(command.output().unwrap())
    }
    /// Run with `input` on standard input.
    pub fn run_with_input(&self, args: &[&str], input: &str) -> Run {
        let mut child = self
            .command(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // A child that refuses before reading closes the pipe; its reply is what counts.
        let passphrase = format!("{PASSPHRASE}\n");
        let typed = match args {
            _ if !self.encrypted => input.to_owned(),
            // These open no library, and a restore asks for the backup's password first.
            ["backup", "list" | "verify" | "prune", ..] => input.to_owned(),
            ["backup", "restore", ..] => input.to_owned() + &passphrase,
            _ => passphrase + input,
        };
        let _ = child.stdin.take().unwrap().write_all(typed.as_bytes());
        Self::finish(child.wait_with_output().unwrap())
    }
    /// Run with a failpoint armed; the process is expected to die there.
    pub fn crash(&self, failpoint: &str, args: &[&str]) -> Run {
        Self::finish(self.command(args).env("FOTELA_FAILPOINT", failpoint).output().unwrap())
    }
    /// Start a command that keeps running, with its output piped.
    pub fn spawn(&self, args: &[&str]) -> std::process::Child {
        self.command(args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }
    /// Like `spawn`, with extra environment variables set for the child.
    pub fn spawn_with(&self, args: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> std::process::Child {
        let mut command = self.command(args);
        for (k, v) in env {
            command.env(k, v);
        }
        command
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }
    pub fn import(&self) -> Run {
        self.run(&["import", self.src().to_str().unwrap(), "--library", "family"])
    }
    pub fn files(&self, sub: &str) -> Vec<String> {
        list(&self.data().join(sub))
    }
    /// The originals of `family` with their content; not what waits in staging.
    pub fn originals(&self) -> Vec<(String, Vec<u8>)> {
        let Some((stores, lib)) = self.sealed() else {
            let root = self.data().join("originals/family");
            let names = list(&root).into_iter().filter(|f| !f.starts_with(".staging"));
            return names.map(|f| (f.clone(), std::fs::read(root.join(f)).unwrap())).collect();
        };
        let read = |at: &fotela_protocol::Locator| {
            let mut bytes = Vec::new();
            stores.open(&lib, at).unwrap().read_to_end(&mut bytes).unwrap();
            bytes
        };
        let all = stores.list(&lib).unwrap().map(|l| l.unwrap());
        all.map(|l| (l.to_string(), read(&l))).collect()
    }
    /// The sidecars of `family`: where each lies below its folder, and what it says.
    pub fn sidecars(&self) -> Vec<(String, serde_json::Value)> {
        let read = |(at, bytes): (String, Vec<u8>)| (at, serde_json::from_slice(&bytes).unwrap());
        self.sidecar_files().into_iter().map(read).collect()
    }
    fn sidecar_files(&self) -> Vec<(String, Vec<u8>)> {
        let Some((stores, lib)) = self.sealed() else {
            let root = self.data().join("meta/family/assets");
            // Not one that a running server is just writing, which is renamed when it is whole.
            let whole = list(&root).into_iter().filter(|f| f.ends_with(".json"));
            return whole.map(|f| (f.clone(), std::fs::read(root.join(f)).unwrap())).collect();
        };
        let keys = stores.list_sidecars(&lib).unwrap().map(|k| k.unwrap());
        keys.map(|k| (k.to_string(), stores.get_sidecar(&lib, &k).unwrap().unwrap()))
            .collect()
    }
    /// What the folders of `family` are called.
    pub fn family_folder(&self) -> String {
        self.sealed().map_or("family".to_owned(), |(_, id)| id.to_string())
    }
    /// Where the originals of `family` lie; not what waits in staging.
    pub fn original_paths(&self) -> Vec<PathBuf> {
        let root = self.data().join("originals").join(self.family_folder());
        let names = list(&root).into_iter().filter(|f| !f.starts_with('.'));
        names.map(|f| root.join(f)).collect()
    }
    /// Where the sidecars of `family` lie.
    pub fn sidecar_paths(&self) -> Vec<PathBuf> {
        let root = self.data().join("meta").join(self.family_folder()).join("assets");
        list(&root).into_iter().map(|f| root.join(f)).collect()
    }
    /// What the original or sidecar of `family` at `path` holds: put back into an encrypted
    /// library, its file has other bytes.
    pub fn opened(&self, path: &Path) -> Vec<u8> {
        if !self.encrypted {
            return std::fs::read(path).unwrap();
        }
        let name = path.file_name().unwrap().to_str().unwrap();
        // An original and its sidecar have the same name, each in its own folder.
        let held = match path.starts_with(self.data().join("meta")) {
            true => self.sidecar_files(),
            false => self.originals(),
        };
        held.into_iter()
            .find(|(at, _)| at.trim_start_matches("e:") == name)
            .unwrap()
            .1
    }
    /// What each sidecar of library `slug` says.
    pub fn sidecars_of(&self, slug: &str) -> Vec<serde_json::Value> {
        let read = |bytes: Vec<u8>| serde_json::from_slice(&bytes).unwrap();
        let Some((stores, lib)) = self.sealed_with(slug) else {
            let root = self.data().join("meta").join(slug).join("assets");
            return list(&root)
                .iter()
                .map(|f| read(std::fs::read(root.join(f)).unwrap()))
                .collect();
        };
        let keys = stores.list_sidecars(&lib).unwrap().map(|k| k.unwrap());
        keys.map(|k| read(stores.get_sidecar(&lib, &k).unwrap().unwrap())).collect()
    }
    /// The records of library `slug`'s journal, one a line.
    pub fn journal_of(&self, slug: &str) -> String {
        let Some((stores, lib)) = self.sealed_with(slug) else {
            let root = self.data().join("meta").join(slug).join("journal");
            return list(&root)
                .iter()
                .map(|f| std::fs::read_to_string(root.join(f)).unwrap())
                .collect();
        };
        let records = stores.journal_read(&lib, 1).unwrap().map(|entry| entry.unwrap().bytes);
        records.map(|record| String::from_utf8(record).unwrap() + "\n").collect()
    }
    /// The record of one emptying of the trash of `family`.
    pub fn trash_run(&self, file: &str) -> String {
        let bytes = match self.sealed() {
            Some((stores, lib)) => stores
                .get_doc(&DocScope::Library(lib), &format!("trash/{file}"))
                .unwrap()
                .unwrap(),
            None => std::fs::read(self.data().join("meta/family/trash").join(file)).unwrap(),
        };
        String::from_utf8(bytes).unwrap()
    }
    /// Sets the backup folder to take the files of external libraries, or not to. That of an
    /// encrypted library takes them only with a password.
    pub fn set_backup(&self, dir: &Path, external: bool) -> Run {
        let mut args = vec!["backup", "set", dir.to_str().unwrap()];
        args.extend(external.then_some("--external"));
        match self.backup_password() {
            None => self.run(&args),
            Some(password) => {
                args.push("--password-stdin");
                self.run_with_input(&args, &format!("{password}\n"))
            }
        }
    }
    /// The password of a folder set so.
    pub fn backup_password(&self) -> Option<&'static str> {
        self.encrypted.then_some("of the backup")
    }
    /// For looking into an encrypted data directory beside whoever has it open.
    fn sealed(&self) -> Option<(Stores, LibraryId)> {
        self.sealed_with("family")
    }
    fn sealed_with(&self, slug: &str) -> Option<(Stores, LibraryId)> {
        if !self.encrypted {
            return None;
        }
        let stores = Stores::sealed(self.sealed_store(&self.data())).unwrap();
        let libraries = stores.libraries().unwrap();
        let library = libraries.iter().find(|l| l.slug.as_str() == slug).unwrap();
        Some((stores, library.library_id.clone()))
    }
    fn sealed_store(&self, data: &Path) -> SealedStore {
        let keys = Keys::unlock(data, &Typed::new(PASSPHRASE)).unwrap();
        let client = |s: &Pretend| Storage::new(Client::new(s.access("photos"), Patience::default()).unwrap());
        SealedStore::open(data, data, Durability::Skip, Fence::new(), keys)
            .and_then(|store| store.with_storage(self.storage.as_ref().map(client)))
            .unwrap()
    }
    /// What a document of the data directory at `data` says.
    pub fn document(&self, data: &Path, scope: DocScope, name: &str) -> String {
        let bytes = match (self.encrypted, &scope) {
            (true, _) => self.sealed_store(data).get_doc(&scope, name).unwrap().unwrap(),
            (false, DocScope::System) => std::fs::read(data.join("meta/system").join(name)).unwrap(),
            (false, _) => std::fs::read(data.join(name)).unwrap(),
        };
        String::from_utf8(bytes).unwrap()
    }
    /// `(asset_id, number of blobs)` of every sidecar.
    pub fn assets(&self) -> Vec<(String, usize)> {
        self.sidecars()
            .iter()
            .map(|(_, v)| {
                (
                    v["asset_id"].as_str().unwrap().to_owned(),
                    v["blobs"].as_array().unwrap().len(),
                )
            })
            .collect()
    }
}

/// Relative paths of all regular files below `root` (hidden ones too), sorted.
pub fn list(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                out.push(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

pub struct Server {
    pub child: Child,
    /// `127.0.0.1:<port>`
    pub addr: String,
    /// The file of the data directory it holds a lock on.
    pub lock: PathBuf,
}

/// The file `serve` locks in the data directory of `cli`.
pub fn lock_of(cli: &Cli) -> PathBuf {
    cli.data().join("LOCK")
}

impl Drop for Server {
    /// Killed, and its data directory free for the next command. A helper it was just starting holds
    /// a copy of the lock until its program has been read from the disk: on a busy computer longer
    /// than the quarter of a second a command waits before it says that the directory is in use.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let Ok(file) = std::fs::File::options().read(true).append(true).open(&self.lock) else {
            return;
        };
        let began = std::time::Instant::now();
        while matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
            && began.elapsed() < std::time::Duration::from_secs(5)
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

/// What a server started with [`Server::start_captured`] wrote.
pub struct Captured {
    out: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    err: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    readers: Vec<std::thread::JoinHandle<()>>,
}

impl Captured {
    /// Whether standard error has said `text` yet; the server may still be running.
    pub fn has_said(&self, text: &str) -> bool {
        self.has_said_times(text, 1)
    }

    /// What standard error has said until now.
    pub fn errors(&self) -> String {
        String::from_utf8_lossy(&self.err.lock().unwrap()).into_owned()
    }

    /// Whether standard error has said `text` at least `times` times yet.
    pub fn has_said_times(&self, text: &str, times: usize) -> bool {
        String::from_utf8_lossy(&self.err.lock().unwrap()).matches(text).count() >= times
    }

    /// Standard output, then standard error, in full. The server must have been killed: this waits for both pipes to close.
    pub fn finish(self) -> Vec<u8> {
        for reader in self.readers {
            reader.join().unwrap();
        }
        let mut all = self.out.lock().unwrap().clone();
        all.extend_from_slice(&self.err.lock().unwrap());
        all
    }
}

pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| panic!("not JSON ({e}): {}", String::from_utf8_lossy(&self.body)))
    }
}

impl Server {
    /// Serve the data directory of `cli` on a free port.
    pub fn start(cli: &Cli) -> Self {
        Self::start_args(cli, &[])
    }

    /// Like [`Server::start`], with `args` after `serve --port 0 --json`.
    pub fn start_args(cli: &Cli, args: &[&str]) -> Self {
        let mut command = vec!["serve", "--port", "0", "--json"];
        command.extend_from_slice(args);
        let mut child = cli.spawn(&command);
        let mut out = BufReader::new(child.stdout.take().unwrap());
        // The announcement is pretty-printed JSON; read up to its last line.
        let mut announced = String::new();
        while !announced.trim_end().ends_with('}') {
            if out.read_line(&mut announced).unwrap() == 0 {
                let mut err = String::new();
                child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
                panic!("the server exited before announcing itself: {announced}{err}");
            }
        }
        let url = serde_json::from_str::<serde_json::Value>(&announced).unwrap()["url"]
            .as_str()
            .unwrap()
            .to_owned();
        Self {
            child,
            addr: url.strip_prefix("http://").unwrap().to_owned(),
            lock: lock_of(cli),
        }
    }

    /// Serve with `args` after `serve --json` (no `--port`: pass `--listen` yourself), and the given environment.
    /// `addr` becomes `127.0.0.1:<the port bound>`, read from the announcement's `listen`.
    pub fn start_listening(cli: &Cli, args: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> Self {
        let mut command = vec!["serve", "--json"];
        command.extend_from_slice(args);
        let mut server = Self {
            child: cli.spawn_with(&command, env),
            addr: String::new(),
            lock: lock_of(cli),
        };
        let mut out = BufReader::new(server.child.stdout.take().unwrap());
        // The announcement is pretty-printed JSON; read up to its last line.
        let mut announced = String::new();
        while !announced.trim_end().ends_with('}') {
            if out.read_line(&mut announced).unwrap() == 0 {
                let mut err = String::new();
                server.child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
                panic!("the server exited before announcing itself: {announced}{err}");
            }
        }
        let said: serde_json::Value = serde_json::from_str(&announced).unwrap();
        let bound: std::net::SocketAddr = said["listen"].as_str().unwrap().parse().unwrap();
        server.addr = format!("127.0.0.1:{}", bound.port());
        server
    }

    /// Serve without `--json`, with extra environment, and return the lines printed before
    /// "serving at ..." as well.
    pub fn start_plain(cli: &Cli, env: &[(&str, &std::ffi::OsStr)]) -> (Self, Vec<String>) {
        Self::start_plain_args(cli, &[], env)
    }

    /// Like [`Server::start_plain`], with `args` after `serve --port 0`.
    pub fn start_plain_args(cli: &Cli, args: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> (Self, Vec<String>) {
        let mut command = vec!["serve", "--port", "0"];
        command.extend_from_slice(args);
        // Owning the child from the start means `Drop` reaps it on every path.
        let mut server = Self {
            child: cli.spawn_with(&command, env),
            addr: String::new(),
            lock: lock_of(cli),
        };
        let mut out = BufReader::new(server.child.stdout.take().unwrap());
        let mut lines = Vec::new();
        loop {
            let mut line = String::new();
            if out.read_line(&mut line).unwrap() == 0 {
                let mut err = String::new();
                server.child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
                panic!("the server exited before announcing itself: {lines:?}{err}");
            }
            let line = line.trim_end().to_owned();
            if let Some(rest) = line.strip_prefix("serving at ") {
                let url = rest.split(' ').next().unwrap();
                server.addr = url.strip_prefix("http://").unwrap().to_owned();
                return (server, lines);
            }
            lines.push(line);
        }
    }

    /// Like [`Server::start_plain_args`], and everything the server writes to its standard
    /// output and error from now on is kept: [`Captured::finish`] hands it over once the server is dead.
    pub fn start_captured(cli: &Cli, args: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> (Self, Captured) {
        let mut all = vec!["--port", "0"];
        all.extend_from_slice(args);
        Self::start_captured_listening(cli, &all, env)
    }

    /// Like [`Server::start_captured`], with no `--port`: pass `--listen` on a loopback address yourself.
    pub fn start_captured_listening(cli: &Cli, args: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> (Self, Captured) {
        let mut command = vec!["serve"];
        command.extend_from_slice(args);
        let mut server = Self {
            child: cli.spawn_with(&command, env),
            addr: String::new(),
            lock: lock_of(cli),
        };
        let out_buffer = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let err_buffer = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut out = BufReader::new(server.child.stdout.take().unwrap());
        loop {
            let mut line = String::new();
            if out.read_line(&mut line).unwrap() == 0 {
                let mut err = String::new();
                server.child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
                panic!("the server exited before announcing itself: {err}");
            }
            out_buffer.lock().unwrap().extend_from_slice(line.as_bytes());
            if let Some(rest) = line.trim_end().strip_prefix("serving at ") {
                let url = rest.split(' ').next().unwrap();
                server.addr = url.strip_prefix("http://").unwrap().to_owned();
                break;
            }
        }
        let drain = |mut pipe: Box<dyn Read + Send>, buffer: std::sync::Arc<std::sync::Mutex<Vec<u8>>>| {
            std::thread::spawn(move || {
                let mut chunk = [0u8; 4096];
                while let Ok(n) = pipe.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    buffer.lock().unwrap().extend_from_slice(&chunk[..n]);
                }
            })
        };
        let readers = vec![
            drain(Box::new(out), out_buffer.clone()),
            drain(Box::new(server.child.stderr.take().unwrap()), err_buffer.clone()),
        ];
        (
            server,
            Captured {
                out: out_buffer,
                err: err_buffer,
                readers,
            },
        )
    }

    pub fn request(&self, path: &str, extra: &[(&str, &str)]) -> Reply {
        self.send("GET", path, extra, None)
    }

    pub fn head(&self, path: &str, extra: &[(&str, &str)]) -> Reply {
        self.send("HEAD", path, extra, None)
    }

    /// POST `body` as JSON the way the page does: with this server's own Origin
    /// and the X-Fotela-Request header. `extra` replaces a default header of the same name.
    /// A value of `""` in `extra` means "send no such header".
    pub fn post(&self, path: &str, body: &str, extra: &[(&str, &str)]) -> Reply {
        self.change("POST", path, body, extra)
    }

    /// POST bytes the way the page sends a file: its own Origin, the
    /// X-Fotela-Request header, no content type; `extra` besides.
    pub fn post_bytes(&self, path: &str, body: &[u8], extra: &[(&str, &str)]) -> Reply {
        let origin = format!("http://{}", self.addr);
        let mut headers = vec![("Origin", origin.as_str()), ("X-Fotela-Request", "1")];
        headers.extend_from_slice(extra);
        self.send("POST", path, &headers, Some(body))
    }

    /// Like [`Server::post`], with any method: for asking what the guard does
    /// with PUT, DELETE, OPTIONS and the like.
    pub fn change(&self, method: &str, path: &str, body: &str, extra: &[(&str, &str)]) -> Reply {
        let origin = format!("http://{}", self.addr);
        let defaults = [
            ("Origin", origin.as_str()),
            ("X-Fotela-Request", "1"),
            ("Content-Type", "application/json"),
        ];
        let mut headers: Vec<(&str, &str)> = defaults
            .into_iter()
            .filter(|(name, _)| !extra.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)))
            .collect();
        headers.extend(extra.iter().copied().filter(|(_, value)| !value.is_empty()));
        self.send(method, path, &headers, Some(body.as_bytes()))
    }

    fn send(&self, method: &str, path: &str, extra: &[(&str, &str)], body: Option<&[u8]>) -> Reply {
        let mut headers = vec![("Host", self.addr.as_str())];
        headers.extend_from_slice(extra);
        // A caller's `Host` replaces the default one.
        if extra.iter().any(|(n, _)| *n == "Host") {
            headers.remove(0);
        }
        let mut stream = TcpStream::connect(&self.addr).unwrap();
        let mut text = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\n");
        for (name, value) in headers {
            text.push_str(&format!("{name}: {value}\r\n"));
        }
        if let Some(body) = body {
            text.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        text.push_str("\r\n");
        // One write: a refusal is answered without reading the body, and the
        // connection must not be closed while part of the request is unsent.
        let mut request = text.into_bytes();
        request.extend_from_slice(body.unwrap_or_default());
        stream.write_all(&request).unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();

        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").expect("a header block");
        let head = String::from_utf8_lossy(&raw[..split]).into_owned();
        let mut lines = head.split("\r\n");
        let status = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
        let headers: Vec<(String, String)> = lines
            .filter_map(|l| l.split_once(": "))
            .map(|(n, v)| (n.to_ascii_lowercase(), v.to_owned()))
            .collect();
        let body = raw[split + 4..].to_vec();
        let reply = Reply { status, headers, body };
        if method == "HEAD" {
            assert!(reply.body.is_empty(), "{path}");
        } else if let Some(len) = reply.header("content-length") {
            assert_eq!(len.parse::<usize>().unwrap(), reply.body.len(), "{path}");
        }
        reply
    }

    pub fn get(&self, path: &str) -> Reply {
        self.request(path, &[])
    }

    /// Log in; returns the `Cookie` header value ("name=token") to send with later requests. Panics unless the answer is 200.
    pub fn login(&self, login: &str, password: &str) -> String {
        let body = serde_json::json!({ "login": login, "password": password }).to_string();
        Self::cookie_of(&self.post("/api/v1/session", &body, &[]), "logging in")
    }

    /// Create the first administrator through the page's route; returns the cookie as `login` does.
    pub fn setup(&self, login: &str, name: &str, password: &str) -> String {
        let body = serde_json::json!({ "login": login, "name": name, "password": password }).to_string();
        Self::cookie_of(&self.post("/api/setup", &body, &[]), "setting up")
    }

    /// Send a request with exactly `headers` besides `Host`: no Origin, no X-Fotela-Request unless given.
    /// `Content-Type: application/json` is added when there is a body and `headers` has no content type.
    pub fn bare(&self, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&str>) -> Reply {
        let mut all = headers.to_vec();
        if body.is_some() && !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("content-type")) {
            all.push(("Content-Type", "application/json"));
        }
        self.send(method, path, &all, body.map(str::as_bytes))
    }

    /// Log a device in as an app does (no Origin, no cookie); returns (token, device_id). Panics unless the answer is 201.
    pub fn device_login(&self, login: &str, password: &str, name: &str) -> (String, String) {
        let body = serde_json::json!({ "login": login, "password": password, "name": name }).to_string();
        let reply = self.bare("POST", "/api/v1/devices", &[], Some(&body));
        assert_eq!(
            reply.status,
            201,
            "logging in a device: {}",
            String::from_utf8_lossy(&reply.body)
        );
        let said = reply.json();
        (
            said["token"].as_str().expect("a token").to_owned(),
            said["device_id"].as_str().expect("a device id").to_owned(),
        )
    }

    /// What is before the first `;` of the `set-cookie` header of a 200.
    #[track_caller]
    fn cookie_of(reply: &Reply, what: &str) -> String {
        assert_eq!(reply.status, 200, "{what}: {}", String::from_utf8_lossy(&reply.body));
        let set = reply.header("set-cookie").unwrap_or_else(|| panic!("{what}: no set-cookie"));
        set.split(';').next().unwrap().to_owned()
    }
}

pub fn jpeg_size(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..2], [0xFF, 0xD8], "a JPEG");
    let at = bytes
        .windows(2)
        .position(|w| w == [0xFF, 0xC0])
        .expect("a baseline frame header");
    let be = |i: usize| u32::from(u16::from_be_bytes([bytes[at + i], bytes[at + i + 1]]));
    (be(7), be(5))
}

/// The timeline item called `name`.
pub fn item_named(server: &Server, name: &str) -> serde_json::Value {
    let timeline = server.get("/api/v1/libraries/family/timeline?limit=100").json();
    let items = timeline["items"].as_array().unwrap();
    let found: Vec<&serde_json::Value> = items.iter().filter(|i| i["name"] == name).collect();
    assert_eq!(found.len(), 1, "{name} in {items:?}");
    found[0].clone()
}

/// Make every sidecar look as extractor 1 wrote it, and rebuild the index
/// from them.
pub fn as_if_extractor_1(cli: &Cli) {
    let sealed = cli.sealed();
    for (at, bytes) in cli.sidecar_files() {
        let parsed = fotela_protocol::SidecarFile::parse(&bytes).unwrap();
        if let fotela_protocol::SidecarFile::Asset(mut s) = parsed {
            s.extractor = 1;
            let path = cli.data().join("meta/family/assets").join(&at);
            match &sealed {
                None => std::fs::write(path, s.to_bytes()).unwrap(),
                Some((stores, lib)) => {
                    let key = fotela_protocol::SidecarKey::from_raw(at);
                    stores.put_sidecar(lib, &key, &s.to_bytes()).unwrap();
                }
            }
        }
    }
    cli.run(&["rebuild"]).ok();
}
