//! Shared test scaffolding: a deterministic environment and a sandbox with a
//! data directory and a source directory.
#![allow(dead_code, reason = "each test program uses a part of it")]

use fotela_core::{
    Clock, Env, ExternalFolder, IdSource, Instance, OriginalsChoice, RecoveryCode, Resolved, StorageOptions, Tuning, Typed,
};
use fotela_index::IndexFile;
use fotela_media::testkit::{JpegSpec, MovSpec, jpeg, mov, png};
use fotela_protocol::{ContentHash, LibraryId, Locator, SidecarKey, Timestamp};
use fotela_store::s3::pretend::Pretend;
use fotela_store::s3::{Client, Patience};
use fotela_store::{BlobStore, DocScope, Durability, Fence, Keys, MetaStore, NameHint, SealedStore, Storage, Stores};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};

/// 2026-11-25T08:00:00Z, then one second later on every reading.
pub struct TickClock(AtomicI64);

impl Clock for TickClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_unix_seconds(self.0.fetch_add(1, Ordering::SeqCst))
    }
}

pub struct CounterIds(u128);

impl IdSource for CounterIds {
    fn next(&mut self) -> u128 {
        self.0 += 1;
        self.0
    }
}

/// With `FOTELA_TEST_ENCRYPTED=1` every [`Sandbox`] is an encrypted data directory, for trying the
/// whole suite on one. What looks at files or needs what such a directory refuses then fails.
pub fn encrypted() -> bool {
    std::env::var_os("FOTELA_TEST_ENCRYPTED").is_some_and(|v| v == "1")
}

/// With `FOTELA_TEST_ORIGINALS=1` too, all originals of such a [`Sandbox`] are in a storage.
pub fn stored() -> bool {
    std::env::var_os("FOTELA_TEST_ORIGINALS").is_some_and(|v| v == "1")
}

/// Has the data directory at `data` keep its originals in a new storage.
fn store_originals(data: &Path, beside: &Path) -> Pretend {
    let storage = Pretend::start();
    let (access, key) = (storage.access("photos"), beside.join("storage-key"));
    std::fs::write(&key, format!("{}\n{}\n", access.key_id, *access.secret)).unwrap();
    let config = data.join("config.toml");
    let table = format!(
        "\n[originals]\nendpoint = {:?}\nbucket = {:?}\nfolder = {:?}\nkey_file = {key:?}\n",
        access.endpoint, access.bucket, access.folder
    );
    let text = std::fs::read_to_string(&config).unwrap() + &table;
    std::fs::write(config, text).unwrap();
    storage
}

pub const PASSPHRASE: &str = "seven brown owls danced";

/// A deterministic environment. `apart` is another number for every instance, so that their ids differ.
pub fn env(apart: u128) -> Env {
    Env {
        clock: Box::new(TickClock(AtomicI64::new(1_795_593_600))),
        ids: std::sync::Mutex::new(Box::new(CounterIds(apart << 64))),
        tuning: Tuning {
            batch_files: 4,
            workers: 3,
            segment_max_records: 5,
            op_window: 12,
            durable: false,
            password_memory_kib: 64,
            password_passes: 1,
            keyring_costs_nothing: true,
            ..Tuning::default()
        },
        storage: StorageOptions {
            originals: OriginalsChoice::AtOnce,
            ..Default::default()
        },
        passphrase: Some(Box::new(|| Ok(Typed::new(PASSPHRASE)))),
        ..Env::default()
    }
}

pub fn init_encrypted(data: &Path) {
    let passphrase = Typed::new(PASSPHRASE).new_passphrase().unwrap();
    Instance::init_encrypted(data, &env(0), &passphrase, &RecoveryCode::random().unwrap()).unwrap();
}

pub struct Sandbox {
    pub dir: tempfile::TempDir,
    opens: std::cell::Cell<u128>,
    encrypted: bool,
    keys: std::cell::OnceCell<Keys>,
    /// Where the originals are, if not in the data directory.
    pub storage: Option<Pretend>,
}

impl Sandbox {
    /// An initialised data directory with one library, `family`.
    pub fn new() -> Self {
        Self::with(encrypted())
    }

    pub fn with(encrypted: bool) -> Self {
        Self::made(encrypted, encrypted && stored())
    }

    /// An encrypted one with every original in a storage.
    pub fn stored() -> Self {
        Self::made(true, true)
    }

    fn made(encrypted: bool, stored: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut this = Self {
            dir,
            opens: std::cell::Cell::new(1),
            encrypted,
            keys: Default::default(),
            storage: None,
        };
        if encrypted {
            init_encrypted(&this.data());
            this.storage = stored.then(|| store_originals(&this.data(), this.dir.path()));
        } else {
            Instance::init(&this.data(), &env(0)).unwrap();
        }
        this.open().create_library("family", Some("Family")).unwrap();
        std::fs::create_dir_all(this.src()).unwrap();
        this
    }
    /// The same, plus an external library `shared` on the (empty) folder
    /// [`Sandbox::external`].
    pub fn with_external() -> Self {
        let this = Self::new();
        std::fs::create_dir_all(this.external()).unwrap();
        this.open()
            .create_external_library(
                "shared",
                Some("Shared"),
                &ExternalFolder::check(&this.external()).unwrap(),
                &Resolved::default(),
            )
            .unwrap();
        this
    }
    pub fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }
    /// A folder of the user's photos, outside the data directory.
    pub fn external(&self) -> PathBuf {
        self.dir.path().join("photos")
    }
    pub fn src(&self) -> PathBuf {
        self.dir.path().join("src")
    }
    /// Open for writing. Every call gets a fresh id range, as a new process
    /// would, while staying deterministic.
    pub fn open(&self) -> Instance {
        let n = self.opens.get();
        self.opens.set(n + 1);
        Instance::open(&self.data(), env(n)).unwrap()
    }
    pub fn open_read_only(&self) -> Instance {
        Instance::open_read_only(&self.data(), env(999)).unwrap()
    }
    pub fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = self.src().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }
    /// The files of the originals of `family`; their locators when it is encrypted.
    pub fn originals(&self) -> Vec<String> {
        let Some((stores, lib)) = self.sealed() else {
            return list(&self.data().join("originals/family"));
        };
        let mut all: Vec<String> = stores.list(&lib).unwrap().map(|l| l.unwrap().to_string()).collect();
        all.sort();
        all
    }
    /// The sidecars of `family`, as [`Sandbox::sidecar`] takes them.
    pub fn sidecars(&self) -> Vec<String> {
        let Some((stores, lib)) = self.sealed() else {
            return list(&self.data().join("meta/family/assets"));
        };
        let mut all: Vec<String> = stores.list_sidecars(&lib).unwrap().map(|k| k.unwrap().to_string()).collect();
        all.sort();
        all
    }
    pub fn sidecar(&self, name: impl AsRef<str>) -> String {
        let name = name.as_ref();
        let Some((stores, lib)) = self.sealed() else {
            return std::fs::read_to_string(self.data().join("meta/family/assets").join(name)).unwrap();
        };
        let key = SidecarKey::from_raw(name);
        String::from_utf8(stores.get_sidecar(&lib, &key).unwrap().unwrap()).unwrap()
    }
    /// Where the originals of `family` lie, in the order of [`Sandbox::originals`].
    pub fn original_files(&self) -> Vec<PathBuf> {
        let folder = self.data().join("originals").join(self.family_folder());
        let names = self.originals().into_iter().filter(|name| !name.starts_with('.'));
        names.map(|name| self.lies(&folder, name.trim_start_matches("e:"))).collect()
    }
    /// Where its sidecars lie, in the order of [`Sandbox::sidecars`].
    pub fn sidecar_files(&self) -> Vec<PathBuf> {
        let folder = self.data().join("meta").join(self.family_folder()).join("assets");
        self.sidecars().iter().map(|name| self.lies(&folder, name)).collect()
    }
    /// What every file below `originals/` and `meta/` of the data directory holds. An encrypted
    /// original or sidecar is opened: written again it has other bytes.
    pub fn truth(&self) -> Vec<(String, Vec<u8>)> {
        let data = self.data();
        let mut all: std::collections::BTreeMap<String, Vec<u8>> = ["originals", "meta"]
            .iter()
            .flat_map(|dir| list(&data.join(dir)).into_iter().map(move |rel| format!("{dir}/{rel}")))
            .map(|rel| (rel.clone(), std::fs::read(data.join(&rel)).unwrap()))
            .collect();
        let name = |path: &Path| path.strip_prefix(&data).unwrap().to_str().unwrap().to_owned();
        if let Some((stores, lib)) = self.sealed() {
            for (locator, file) in self.originals().iter().zip(self.original_files()) {
                let mut content = Vec::new();
                let read = stores.open(&lib, &Locator::from_raw(locator));
                if read.is_ok_and(|mut r| r.read_to_end(&mut content).is_ok()) {
                    all.insert(name(&file), content);
                }
            }
            for (key, file) in self.sidecars().iter().zip(self.sidecar_files()) {
                all.insert(name(&file), self.sidecar(key).into_bytes());
            }
        }
        all.into_iter().collect()
    }
    /// What a document at the top of the data directory says.
    pub fn document(&self, name: &str) -> Vec<u8> {
        match self.sealed() {
            Some((stores, _)) => stores.get_doc(&DocScope::Instance, name).unwrap().unwrap(),
            None => std::fs::read(self.data().join(name)).unwrap(),
        }
    }
    /// Writes one past fotela.
    pub fn put_document(&self, name: &str, text: &[u8]) {
        match self.sealed() {
            Some((stores, _)) => stores.put_doc(&DocScope::Instance, name, text).unwrap(),
            None => std::fs::write(self.data().join(name), text).unwrap(),
        }
    }
    /// Writes a sidecar of `family` past fotela, as [`Sandbox::sidecars`] names it.
    pub fn put_sidecar(&self, name: &str, text: &[u8]) {
        match self.sealed() {
            Some((stores, lib)) => stores.put_sidecar(&lib, &SidecarKey::from_raw(name), text).unwrap(),
            None => std::fs::write(self.data().join("meta/family/assets").join(name), text).unwrap(),
        }
    }
    /// What the original at `file` holds.
    pub fn original_bytes(&self, file: &Path) -> Vec<u8> {
        let name = file.strip_prefix(self.data()).unwrap().to_string_lossy().replace('\\', "/");
        self.truth().into_iter().find(|(n, _)| *n == name).unwrap().1
    }
    /// Puts an original of `family` that is in neither place into the data directory, sealed anew.
    pub fn seal_again(&self, content: &[u8]) {
        let (stores, lib) = self.sealed().unwrap();
        let staged = stores.stage(&lib, &mut &content[..]).unwrap();
        let hint = NameHint {
            captured: None,
            ext: "jpg",
            stem_of: None,
            purged: 0,
        };
        stores.commit(&lib, staged, &hint).unwrap();
    }
    /// Where the sidecars say the original with this content is.
    pub fn locator_of(&self, hash: &ContentHash) -> Locator {
        let sidecars = self.sidecars();
        let blobs = sidecars.iter().flat_map(|name| {
            let sidecar: serde_json::Value = serde_json::from_str(&self.sidecar(name)).unwrap();
            sidecar["blobs"].as_array().cloned().unwrap_or_default()
        });
        let mut found = blobs.filter(|blob| blob["content_hash"] == hash.as_str());
        Locator::from_raw(found.next().unwrap()["locator"].as_str().unwrap())
    }
    /// The original whose sidecar is `name`, where it lies.
    pub fn original_of(&self, name: &str) -> PathBuf {
        let folder = self.data().join("originals").join(self.family_folder());
        self.lies(&folder, name.strip_suffix(".json").unwrap_or(name))
    }
    /// What the folders of `family` are called.
    pub fn family_folder(&self) -> String {
        self.sealed().map_or("family".to_owned(), |(_, id)| id.to_string())
    }
    fn lies(&self, folder: &Path, name: &str) -> PathBuf {
        match self.encrypted {
            true => folder.join(&name[..2]).join(name),
            false => folder.join(name),
        }
    }
    pub fn index_file(&self) -> IndexFile {
        let path = self.data().join("db/index.db");
        match self.sealed() {
            Some((stores, _)) => IndexFile::encrypted(path, stores.database_key().unwrap()),
            None => IndexFile::plain(path),
        }
    }
    /// What the folders of library `slug` are called.
    pub fn folder_of(&self, slug: &str) -> String {
        self.sealed_with(slug).map_or(slug.to_owned(), |(_, id)| id.to_string())
    }
    /// The sidecars of library `slug`: what each is called, and what it says.
    pub fn sidecars_of(&self, slug: &str) -> Vec<(String, String)> {
        let Some((stores, lib)) = self.sealed_with(slug) else {
            let folder = self.data().join("meta").join(slug).join("assets");
            let read = |rel: String| (rel.clone(), std::fs::read_to_string(folder.join(rel)).unwrap());
            return list(&folder).into_iter().map(read).collect();
        };
        let read = |key: SidecarKey| String::from_utf8(stores.get_sidecar(&lib, &key).unwrap().unwrap()).unwrap();
        let keys = stores.list_sidecars(&lib).unwrap().map(|key| key.unwrap());
        let mut all: Vec<_> = keys.map(|key| (key.to_string(), read(key))).collect();
        all.sort();
        all
    }
    /// Where the sidecar that [`Sandbox::sidecars_of`] calls `name` lies.
    pub fn sidecar_file(&self, slug: &str, name: &str) -> PathBuf {
        let folder = self.data().join("meta").join(self.folder_of(slug)).join("assets");
        self.lies(&folder, name)
    }
    /// The records of library `slug`'s journal, one a line.
    pub fn journal_of(&self, slug: &str) -> String {
        let Some((stores, lib)) = self.sealed_with(slug) else {
            let folder = self.data().join("meta").join(slug).join("journal");
            return list(&folder)
                .iter()
                .map(|rel| std::fs::read_to_string(folder.join(rel)).unwrap())
                .collect();
        };
        let records = stores.journal_read(&lib, 1).unwrap().map(|entry| entry.unwrap().bytes);
        records.map(|record| String::from_utf8(record).unwrap() + "\n").collect()
    }
    /// For looking into an encrypted data directory beside whoever has it open.
    fn sealed(&self) -> Option<(Stores, LibraryId)> {
        self.sealed_with("family")
    }
    fn sealed_with(&self, slug: &str) -> Option<(Stores, LibraryId)> {
        if !self.encrypted {
            return None;
        }
        let keys = self
            .keys
            .get_or_init(|| Keys::unlock(&self.data(), &Typed::new(PASSPHRASE)).unwrap());
        let (data, skip) = (self.data(), Durability::Skip);
        let client = |s: &Pretend| Storage::new(Client::new(s.access("photos"), Patience::default()).unwrap());
        let stores = SealedStore::open(&data, &data, skip, Fence::new(), keys.clone())
            .and_then(|store| store.with_storage(self.storage.as_ref().map(client)))
            .and_then(Stores::sealed)
            .unwrap();
        let libraries = stores.libraries().unwrap();
        let library = libraries.iter().find(|l| l.slug.as_str() == slug).unwrap();
        Some((stores, library.library_id.clone()))
    }
    pub fn asset_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .sidecars()
            .iter()
            .map(|rel| {
                let text = self.sidecar(rel);
                let v: serde_json::Value = serde_json::from_str(&text).unwrap();
                v["asset_id"].as_str().unwrap().to_owned()
            })
            .collect();
        ids.sort();
        ids
    }
    /// The assets a merge would accept, going by the sidecars: pictures
    /// without a video half, and assets that are one video file.
    pub fn merge_candidates(&self) -> (Vec<String>, Vec<String>) {
        let (mut pictures, mut videos) = (Vec::new(), Vec::new());
        for rel in self.sidecars() {
            let text = self.sidecar(rel);
            let v: serde_json::Value = serde_json::from_str(&text).unwrap();
            let Some(blobs) = v["blobs"].as_array() else { continue };
            let id = v["asset_id"].as_str().unwrap().to_owned();
            let mime = |b: &serde_json::Value| b["mime"].as_str().unwrap_or_default().to_owned();
            let primary = blobs.iter().find(|b| b["role"] == "primary").map(mime).unwrap_or_default();
            if primary.starts_with("image/") && blobs.iter().all(|b| b["role"] != "live_video") {
                pictures.push(id);
            } else if primary.starts_with("video/") && blobs.len() == 1 {
                videos.push(id);
            }
        }
        (pictures, videos)
    }
}

/// Everything below `root`, dot-files and folders included: name, size,
/// modification time and content. Two of these are equal exactly when a
/// folder is as it was.
pub fn folder_snapshot(root: &Path) -> Vec<(String, u64, std::time::SystemTime, Vec<u8>)> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, u64, std::time::SystemTime, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if meta.is_dir() {
                out.push((format!("{rel}/"), 0, meta.modified().unwrap(), Vec::new()));
                walk(&path, root, out);
            } else {
                let bytes = if meta.is_file() {
                    std::fs::read(&path).unwrap()
                } else {
                    Vec::new()
                };
                out.push((rel, meta.len(), meta.modified().unwrap(), bytes));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// Relative paths of all regular, non-hidden files below `root`, sorted.
pub fn list(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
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

/// A dated JPEG, distinct for every `n`.
pub fn photo(n: u32) -> Vec<u8> {
    let date = format!("2019:06:{:02} 08:{:02}:{:02}", 1 + n % 28, n / 60 % 60, n % 60);
    jpeg(&JpegSpec {
        date_time_original: Some(&date),
        offset_time_original: Some("+08:00"),
        make: Some("Apple"),
        model: Some("iPhone 8"),
        payload: format!("photo {n}").as_bytes(),
        ..Default::default()
    })
}

pub fn screenshot(n: u32) -> Vec<u8> {
    png(format!("screenshot {n}").as_bytes())
}

pub fn live_video(n: u32) -> Vec<u8> {
    mov(&MovSpec {
        creationdate: Some("2019-06-12T08:31:00+0800"),
        duration_ms: 2_800,
        payload: format!("live {n}").as_bytes(),
        ..Default::default()
    })
}

pub fn long_video(n: u32) -> Vec<u8> {
    mov(&MovSpec {
        created_utc: Some(1_560_299_460),
        duration_ms: 60_000,
        payload: format!("clip {n}").as_bytes(),
        ..Default::default()
    })
}
