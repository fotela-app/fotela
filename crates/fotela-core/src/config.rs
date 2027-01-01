//! `config.toml`: the settings a person may change, at the root of the data
//! directory. `[serve]`: where `fotela serve` listens when
//! it is started with none of `--port`, `--listen`, `--origin` or
//! `--trust-proxy` (OpenSpec `admin-console`, U3 and D8).
//!
//! `[search_helper]`: a search helper shared by the households of a server
//! (OpenSpec `derived-workers`, decision 12), written by whoever runs the
//! server and never by fotela. `[[workers]]`: the photo workers `serve` may
//! send photos to (the same change, decision 8), written likewise. `[fixed]`:
//! the settings an administrator cannot change on this server (OpenSpec
//! `fixed-settings`), written likewise. `[operator]`: the socket on which
//! `serve` answers whoever runs it (OpenSpec `operator-channel`), written
//! likewise. `[sign_in]`: the sign-in service whose signed answers sign in
//! the accounts tied to it (`docs/architecture/outside-sign-in.md`), written
//! likewise.
//!
//! The file is written whole and atomically ([`MetaStore::put_doc`]). The
//! comment at its head and every key this version does not know are kept;
//! other comments are not, as `toml` reads none. What a setting means (that
//! an origin is one, that an address other than this computer's needs one)
//! is the caller's to check; here a setting is only read and written.
//!
//! [`MetaStore::put_doc`]: fotela_store::MetaStore::put_doc

use crate::{Error, Instance, Result};
use fotela_store::s3::{Access, Key};
use fotela_store::{DocScope, ORIGINALS_KEY};
use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};

pub(crate) const CONFIG: &str = "config.toml";

/// What `fotela init` writes, and the head a file gets that has none.
pub(crate) const DEFAULT_CONFIG: &str = "\
# fotela configuration.
#
# [serve] is where `fotela serve` listens when it is started with none of
# --port, --listen, --origin or --trust-proxy. It is set with `fotela listen
# set` or on the page, and is absent until then. fotela writes this file
# whole: this comment and the keys it does not know are kept, other comments
# are not. The mode of this data directory (plain or encrypted) is recorded
# in instance.json and cannot be changed in place.
";

/// What `init` wrote before anything could be configured: replaced by
/// [`DEFAULT_CONFIG`] at the first write, as it says nothing can be.
const FIRST_CONFIG: &str = "\
# fotela configuration.
#
# Nothing is configurable yet. The mode of this data directory (plain or
# encrypted) is recorded in instance.json and cannot be changed in place.
";

const SERVE: &str = "serve";
const SEARCH_HELPER: &str = "search_helper";
const WORKERS: &str = "workers";
const FIXED: &str = "fixed";
const OPERATOR: &str = "operator";
const SIGN_IN: &str = "sign_in";
const ORIGINALS: &str = "originals";
/// In `[fixed] settings`: every name, also those a later version adds.
const ALL: &str = "all";
/// The most connections to one worker.
const MAX_CONNECTIONS: i64 = 64;

/// Why a port of 0 is not saved.
pub const PORT_ZERO: &str = "port 0 picks a different port at every start and cannot be saved";

/// The `[serve]` table: a listening setting as it is saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeSettings {
    /// The address and port `serve` listens on.
    pub listen: SocketAddr,
    /// The names it is reached by, as written.
    pub origins: Vec<String>,
    /// The reverse proxies whose forwarded client address it believes.
    pub trust_proxy: Vec<IpAddr>,
    /// The share address, where people with a collect link and no account
    /// come in; none when the guest routes are served at `listen`.
    pub share_listen: Option<SocketAddr>,
    /// The names the share address is reached by, as written; empty when
    /// there is no share address.
    pub share_origins: Vec<String>,
}

/// The `[search_helper]` table: the helper search uses instead of the one
/// beside fotela or one paired on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHelperSettings {
    /// `host:port`.
    pub address: String,
    /// The SHA-256 of its certificate, in lower-case hexadecimal.
    pub fingerprint: String,
    /// The file its token is in: not in `config.toml`, which goes into backups.
    pub token_file: PathBuf,
}

/// An entry of `[[workers]]`: a photo worker on another computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerSettings {
    /// `host:port`.
    pub address: String,
    /// The SHA-256 of its certificate, in lower-case hexadecimal.
    pub fingerprint: String,
    /// The file its token is in: not in `config.toml`, which goes into backups.
    pub token_file: PathBuf,
    /// The photos it may be sent at once, each on a connection of its own.
    pub connections: usize,
}

/// The `[operator]` table: how whoever runs the server reaches it while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorSettings {
    /// Where `serve` makes its socket.
    pub socket: PathBuf,
    /// Nothing in a library can be changed, only looked at and downloaded.
    pub look_only: bool,
}

/// The `[sign_in]` table: the service that says who somebody is, and what its answers are checked
/// with. As written: what an address or a key has to be is the caller's to check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInSettings {
    /// What the button of the login page calls it.
    pub name: String,
    pub issuer: String,
    /// Where a browser is sent to sign in.
    pub authorize: String,
    /// What the service knows this server as; the address it is reached at when absent.
    pub client_id: Option<String>,
    /// The service's public keys, a JWK set.
    pub jwks: String,
}

/// A setting whoever runs the server can fix: an administrator then cannot
/// change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fixable {
    /// Where `serve` listens.
    Listen,
    /// The backup folder.
    Backup,
    /// The search model, its packs and a paired helper.
    Search,
    /// The face model: which one, and its download and deletion.
    Faces,
    /// Place names: whether the border file is there.
    Places,
    /// Everything that names a folder of the server: watched folders,
    /// external libraries, moving in, a copy of a backup, the folder list.
    Folders,
    /// New libraries.
    Libraries,
    /// Nothing to change: the computer's path, processor, memory and disk
    /// are not told.
    Computer,
}

impl Fixable {
    pub const ALL: [Fixable; 8] = [
        Fixable::Listen,
        Fixable::Backup,
        Fixable::Search,
        Fixable::Faces,
        Fixable::Places,
        Fixable::Folders,
        Fixable::Libraries,
        Fixable::Computer,
    ];

    /// As `config.toml` and the page's interface write it.
    pub fn name(self) -> &'static str {
        match self {
            Fixable::Listen => "listen",
            Fixable::Backup => "backup",
            Fixable::Search => "search",
            Fixable::Faces => "faces",
            Fixable::Places => "places",
            Fixable::Folders => "folders",
            Fixable::Libraries => "libraries",
            Fixable::Computer => "computer",
        }
    }
}

/// The `[fixed]` table: what is fixed on this server. Nothing without one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FixedSettings(BTreeSet<Fixable>);

impl FixedSettings {
    pub fn holds(&self, setting: Fixable) -> bool {
        self.0.contains(&setting)
    }

    /// The names of what is fixed, in the order of [`Fixable::ALL`].
    pub fn names(&self) -> Vec<&'static str> {
        self.0.iter().map(|setting| setting.name()).collect()
    }
}

fn damaged(why: impl std::fmt::Display) -> Error {
    Error::Damaged(format!("{CONFIG} cannot be read: {why}"))
}

/// The comment at the head of `text` (every line up to the first that is
/// neither blank nor a comment, its blank lines at the end left out) and
/// the rest.
fn split_head(text: &str) -> (&str, &str) {
    let mut end = 0;
    let mut kept = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            break;
        }
        end += line.len();
        if !trimmed.is_empty() {
            kept = end;
        }
    }
    (&text[..kept], &text[end..])
}

/// `bytes` read as TOML, with its head comment.
fn parse(bytes: &[u8]) -> Result<(String, toml::Table)> {
    let text = std::str::from_utf8(bytes).map_err(|_| damaged("it is not UTF-8"))?;
    let table: toml::Table = text.parse().map_err(|e: toml::de::Error| damaged(e.message()))?;
    Ok((split_head(text).0.to_owned(), table))
}

/// The `[serve]` table of `table`, when there is one.
fn serve_of(table: &toml::Table) -> Result<Option<ServeSettings>> {
    let Some(value) = table.get(SERVE) else {
        return Ok(None);
    };
    let serve = value.as_table().ok_or_else(|| damaged("[serve] is not a table"))?;
    let texts = |key: &str| -> Result<Vec<String>> {
        match serve.get(key) {
            None => Ok(Vec::new()),
            Some(toml::Value::Array(items)) => items
                .iter()
                .map(|item| {
                    item.as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| damaged(format!("[serve] {key} holds something that is not a string")))
                })
                .collect(),
            Some(_) => Err(damaged(format!("[serve] {key} is not a list"))),
        }
    };
    let listen = match serve.get("listen") {
        Some(toml::Value::String(text)) => text
            .parse()
            .map_err(|_| damaged(format!("[serve] listen = {text:?} is not an address and port")))?,
        Some(_) => return Err(damaged("[serve] listen is not a string")),
        None => return Err(damaged("[serve] has no listen")),
    };
    let trust_proxy = (texts("trust_proxy")?.iter())
        .map(|text| {
            text.parse()
                .map_err(|_| damaged(format!("[serve] trust_proxy holds {text:?}, which is not an address")))
        })
        .collect::<Result<_>>()?;
    let share_listen = match serve.get("share_listen") {
        Some(toml::Value::String(text)) => Some(
            text.parse()
                .map_err(|_| damaged(format!("[serve] share_listen = {text:?} is not an address and port")))?,
        ),
        Some(_) => return Err(damaged("[serve] share_listen is not a string")),
        None => None,
    };
    let share_origins = texts("share_origins")?;
    if share_listen.is_none() && !share_origins.is_empty() {
        return Err(damaged("[serve] has share_origins but no share_listen"));
    }
    Ok(Some(ServeSettings {
        listen,
        origins: texts("origins")?,
        trust_proxy,
        share_listen,
        share_origins,
    }))
}

/// Where a program on another computer is, how its certificate is known, and where this server's token
/// for it is: what `[search_helper]` and an entry of `[[workers]]` have in common.
fn elsewhere_of(table: &toml::Table, name: &str) -> Result<(String, String, PathBuf)> {
    let text = |key: &str| match table.get(key) {
        Some(toml::Value::String(text)) => Ok(text.trim().to_owned()),
        Some(_) => Err(damaged(format!("{name} {key} is not a string"))),
        None => Err(damaged(format!("{name} has no {key}"))),
    };
    let address = text("address")?;
    let port = address.rsplit_once(':').filter(|(host, _)| !host.is_empty());
    if port.is_none_or(|(_, port)| port.parse::<u16>().is_err()) || address.contains(char::is_whitespace) {
        return Err(damaged(format!("{name} address = {address:?} is not host:port")));
    }
    let fingerprint = text("fingerprint")?.to_ascii_lowercase();
    if fingerprint.len() != 64 || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(damaged(format!(
            "{name} fingerprint is not the SHA-256 of a certificate: the last part of the pairing code"
        )));
    }
    let token_file = PathBuf::from(text("token_file")?);
    if !token_file.is_absolute() {
        return Err(damaged(format!("{name} token_file is not an absolute path")));
    }
    Ok((address, fingerprint, token_file))
}

/// The `[search_helper]` table of `table`, when there is one.
fn search_helper_of(table: &toml::Table) -> Result<Option<SearchHelperSettings>> {
    let Some(value) = table.get(SEARCH_HELPER) else {
        return Ok(None);
    };
    let helper = value.as_table().ok_or_else(|| damaged("[search_helper] is not a table"))?;
    let (address, fingerprint, token_file) = elsewhere_of(helper, "[search_helper]")?;
    Ok(Some(SearchHelperSettings {
        address,
        fingerprint,
        token_file,
    }))
}

/// The `[[workers]]` entries of `table`, in their order.
fn workers_of(table: &toml::Table) -> Result<Vec<WorkerSettings>> {
    let Some(value) = table.get(WORKERS) else {
        return Ok(Vec::new());
    };
    let not_a_list = || damaged("workers is not a list of tables: each worker begins with [[workers]]");
    let mut workers: Vec<WorkerSettings> = Vec::new();
    for entry in value.as_array().ok_or_else(not_a_list)? {
        let entry = entry.as_table().ok_or_else(not_a_list)?;
        let (address, fingerprint, token_file) = elsewhere_of(entry, "[[workers]]")?;
        let connections = match entry.get("connections") {
            None => 1,
            Some(toml::Value::Integer(n)) if (1..=MAX_CONNECTIONS).contains(n) => *n as usize,
            Some(_) => {
                return Err(damaged(format!(
                    "[[workers]] connections is not a number from 1 to {MAX_CONNECTIONS}"
                )));
            }
        };
        if workers.iter().any(|w| w.address == address) {
            return Err(damaged(format!(
                "two [[workers]] have the address {address:?}: set connections instead"
            )));
        }
        workers.push(WorkerSettings {
            address,
            fingerprint,
            token_file,
            connections,
        });
    }
    Ok(workers)
}

/// The `[operator]` table of `table`, when there is one. A key it does not know is an error: each
/// closes something, and one that is misspelt, or of a later version, would leave it open unnoticed.
fn operator_of(table: &toml::Table) -> Result<Option<OperatorSettings>> {
    let Some(value) = table.get(OPERATOR) else {
        return Ok(None);
    };
    if cfg!(not(unix)) {
        return Err(damaged("[operator] is for Linux and macOS only"));
    }
    let operator = value.as_table().ok_or_else(|| damaged("[operator] is not a table"))?;
    if let Some(key) = operator.keys().find(|key| !["socket", "look_only"].contains(&key.as_str())) {
        return Err(damaged(format!("[operator] has {key:?}, which this version does not know")));
    }
    let socket = match operator.get("socket") {
        Some(toml::Value::String(text)) => PathBuf::from(text),
        Some(_) => return Err(damaged("[operator] socket is not a string")),
        None => return Err(damaged("[operator] has no socket")),
    };
    if !socket.is_absolute() || socket.file_name().is_none() {
        return Err(damaged("[operator] socket is not the absolute path of a file"));
    }
    let look_only = match operator.get("look_only") {
        None => false,
        Some(toml::Value::Boolean(on)) => *on,
        Some(_) => return Err(damaged("[operator] look_only is not true or false")),
    };
    Ok(Some(OperatorSettings { socket, look_only }))
}

/// The `[sign_in]` table of `table`, when there is one. A key it does not know is an error, as for
/// `[operator]`: a check somebody meant to set would otherwise be left out unnoticed.
fn sign_in_of(table: &toml::Table) -> Result<Option<SignInSettings>> {
    let Some(value) = table.get(SIGN_IN) else {
        return Ok(None);
    };
    let known = ["name", "issuer", "authorize", "client_id", "jwks"];
    let sign_in = value.as_table().ok_or_else(|| damaged("[sign_in] is not a table"))?;
    if let Some(key) = sign_in.keys().find(|key| !known.contains(&key.as_str())) {
        return Err(damaged(format!("[sign_in] has {key:?}, which this version does not know")));
    }
    let optional = |key: &str| match sign_in.get(key) {
        None => Ok(None),
        Some(toml::Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(damaged(format!("[sign_in] {key} is not a string"))),
    };
    let text = |key: &str| optional(key)?.ok_or_else(|| damaged(format!("[sign_in] has no {key}")));
    Ok(Some(SignInSettings {
        name: text("name")?,
        issuer: text("issuer")?,
        authorize: text("authorize")?,
        client_id: optional("client_id")?,
        jwks: text("jwks")?,
    }))
}

/// The `[originals]` table: the folder in S3-compatible storage where the originals of an encrypted
/// data directory go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginalsSettings {
    /// `https://` and a name.
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    /// The folder in the bucket.
    pub folder: String,
    /// The file its key is in, not in `config.toml`, which goes into backups: the key's id on the
    /// first line and its secret on the second. Or [`ORIGINALS_KEY`], the sealed document.
    pub key_file: PathBuf,
    /// How many gigabytes of originals may wait to be moved, where whoever runs the server has said.
    pub waiting_gb: Option<u64>,
}

impl OriginalsSettings {
    /// The key is a document of the data directory itself.
    pub fn has_key_inside(&self) -> bool {
        self.key_file.as_os_str() == ORIGINALS_KEY
    }

    pub(crate) fn access(&self, (key_id, secret): Key) -> Access {
        Access {
            endpoint: self.endpoint.clone(),
            region: self.region.clone(),
            bucket: self.bucket.clone(),
            folder: self.folder.clone(),
            key_id,
            secret,
        }
    }
}

/// The `[originals]` table of `table`, when there is one. A key it does not know is an error, as for
/// `[operator]`: originals would go somewhere else than somebody meant.
fn originals_of(table: &toml::Table) -> Result<Option<OriginalsSettings>> {
    let Some(value) = table.get(ORIGINALS) else {
        return Ok(None);
    };
    let known = ["endpoint", "region", "bucket", "folder", "key_file", "waiting_gb"];
    let originals = value.as_table().ok_or_else(|| damaged("[originals] is not a table"))?;
    if let Some(key) = originals.keys().find(|key| !known.contains(&key.as_str())) {
        return Err(damaged(format!("[originals] has {key:?}, which this version does not know")));
    }
    let text = |key: &str, unset: Option<&str>| match (originals.get(key), unset) {
        (Some(toml::Value::String(text)), _) => Ok(text.clone()),
        (Some(_), _) => Err(damaged(format!("[originals] {key} is not a string"))),
        (None, Some(unset)) => Ok(unset.to_owned()),
        (None, None) => Err(damaged(format!("[originals] has no {key}"))),
    };
    let key_file = PathBuf::from(text("key_file", None)?);
    if !key_file.is_absolute() && key_file.as_os_str() != ORIGINALS_KEY {
        return Err(damaged("[originals] key_file is not an absolute path"));
    }
    let waiting_gb = match originals.get("waiting_gb") {
        None => None,
        Some(toml::Value::Integer(gb @ 1..)) => Some(*gb as u64),
        Some(_) => return Err(damaged("[originals] waiting_gb is not a whole number above 0")),
    };
    Ok(Some(OriginalsSettings {
        endpoint: text("endpoint", None)?,
        region: text("region", Some("auto"))?,
        bucket: text("bucket", None)?,
        folder: text("folder", Some("fotela"))?,
        key_file,
        waiting_gb,
    }))
}

/// The `[originals]` table that says `settings`.
fn originals_table(settings: &OriginalsSettings) -> Result<toml::Value> {
    let key_file = (settings.key_file.to_str())
        .ok_or_else(|| Error::Rejected(format!("{}: the name is not UTF-8", settings.key_file.display())))?;
    let texts = [
        ("endpoint", settings.endpoint.as_str()),
        ("region", &settings.region),
        ("bucket", &settings.bucket),
        ("folder", &settings.folder),
        ("key_file", key_file),
    ];
    let mut table: toml::Table = texts.into_iter().map(|(key, text)| (key.to_owned(), text.into())).collect();
    if let Some(gb) = settings.waiting_gb {
        table.insert("waiting_gb".into(), toml::Value::Integer(gb as i64));
    }
    Ok(table.into())
}

/// `settings` as they are read once they were written.
pub(crate) fn checked_originals(settings: &OriginalsSettings) -> Result<OriginalsSettings> {
    let table = toml::Table::from_iter([(ORIGINALS.to_owned(), originals_table(settings)?)]);
    originals_of(&table)?.ok_or_else(|| damaged("[originals] was not written"))
}

/// The `[originals]` table of a `config.toml` that is in no data directory yet.
pub(crate) fn originals_settings_in(bytes: &[u8]) -> Result<Option<OriginalsSettings>> {
    found_in(bytes, ORIGINALS, originals_of)
}

/// The file `bytes` with the `[originals]` table `settings`, or without one.
pub(crate) fn with_originals(bytes: &[u8], settings: Option<&OriginalsSettings>) -> Result<Vec<u8>> {
    let (head, mut table) = parse(bytes)?;
    table.remove(ORIGINALS);
    if let Some(settings) = settings {
        table.insert(ORIGINALS.to_owned(), originals_table(settings)?);
    }
    render(&head, &table)
}

/// What `table` fixes: its `[fixed]` table, and with `[operator]` also where `serve` listens. That is
/// the only thing `serve` saves in this file, which is then its operator's alone to write.
fn fixed_of(table: &toml::Table) -> Result<FixedSettings> {
    let mut found = BTreeSet::new();
    if table.contains_key(OPERATOR) {
        found.insert(Fixable::Listen);
    }
    let Some(value) = table.get(FIXED) else {
        return Ok(FixedSettings(found));
    };
    let not_a_list = || damaged("[fixed] settings is not a list of names");
    let fixed = value.as_table().ok_or_else(|| damaged("[fixed] is not a table"))?;
    let settings = fixed.get("settings").ok_or_else(|| damaged("[fixed] has no settings"))?;
    for item in settings.as_array().ok_or_else(not_a_list)? {
        let name = item.as_str().ok_or_else(not_a_list)?;
        if name == ALL {
            found.extend(Fixable::ALL);
        } else if let Some(setting) = Fixable::ALL.into_iter().find(|s| s.name() == name) {
            found.insert(setting);
        } else {
            let known = Fixable::ALL.map(Fixable::name).join(", ");
            return Err(damaged(format!(
                "[fixed] settings holds {name:?}, which is not one of {known} or {ALL}"
            )));
        }
    }
    Ok(FixedSettings(found))
}

/// What `read` finds under `key` in the file's bytes. One that is no TOML at all is an error when it
/// names the key anywhere; else it has nothing under it.
fn found_in<T: Default>(bytes: &[u8], key: &str, read: impl FnOnce(&toml::Table) -> Result<T>) -> Result<T> {
    match parse(bytes) {
        Ok((_, table)) => read(&table),
        Err(why) if bytes.windows(key.len()).any(|w| w == key.as_bytes()) => Err(why),
        Err(_) => Ok(T::default()),
    }
}

/// `head` and `table` as the file is written: the head comment, a blank
/// line, the TOML. The comment `init` wrote first is replaced by today's.
fn render(head: &str, table: &toml::Table) -> Result<Vec<u8>> {
    let body = toml::to_string(table).map_err(|e| Error::Damaged(format!("{CONFIG} cannot be written: {e}")))?;
    let head = match head.trim_end() {
        "" => DEFAULT_CONFIG.trim_end(),
        first if first == FIRST_CONFIG.trim_end() => DEFAULT_CONFIG.trim_end(),
        head => head,
    };
    Ok(match body.as_str() {
        "" => format!("{head}\n"),
        body => format!("{head}\n\n{body}"),
    }
    .into_bytes())
}

/// What [`set_aside`] made of a restored `config.toml`.
#[derive(Debug, PartialEq, Eq)]
pub struct SetAside {
    /// What the copy keeps.
    pub kept: Vec<u8>,
    /// What is set aside: the tables alone, under the head comment.
    pub aside: Vec<u8>,
    /// Whether `[serve]` is among it, `[search_helper]`, `[[workers]]`, `[fixed]`, `[operator]`,
    /// `[sign_in]` and `[originals]`.
    pub serve: bool,
    pub search_helper: bool,
    pub workers: bool,
    pub fixed: bool,
    pub operator: bool,
    pub sign_in: bool,
    pub originals: bool,
}

/// A `config.toml` restored from a backup, with the tables that belong to
/// the original's place set aside: `[serve]`, so that a copy restored
/// elsewhere does not listen where the original did (OpenSpec
/// `admin-console`, U4), and `[search_helper]` and `[[workers]]`, so that a
/// copy looked at on the same computer does not find the token files, search
/// as the original's household and send its photos to a worker; and `[fixed]`
/// and `[operator]`, so that a library taken home is its administrator's to
/// set up and does not answer where the original did; and `[sign_in]`, so
/// that no service opens a copy it was not set up for; and `[originals]`, as the
/// copy has every original itself and the storage is the original's. A file that
/// cannot be read is set aside whole and the copy starts from the default.
/// `None` when it has none of them.
pub fn set_aside(bytes: &[u8]) -> Option<SetAside> {
    let Ok((head, mut table)) = parse(bytes) else {
        return Some(SetAside {
            kept: DEFAULT_CONFIG.as_bytes().to_vec(),
            aside: bytes.to_vec(),
            serve: true,
            search_helper: false,
            workers: false,
            fixed: false,
            operator: false,
            sign_in: false,
            originals: false,
        });
    };
    let mut aside = toml::Table::new();
    for key in [SERVE, SEARCH_HELPER, WORKERS, FIXED, OPERATOR, SIGN_IN, ORIGINALS] {
        if let Some(value) = table.remove(key) {
            aside.insert(key.to_owned(), value);
        }
    }
    if aside.is_empty() {
        return None;
    }
    // Both made from what was just read: neither can fail to be written.
    Some(SetAside {
        kept: render(&head, &table).ok()?,
        serve: aside.contains_key(SERVE),
        search_helper: aside.contains_key(SEARCH_HELPER),
        workers: aside.contains_key(WORKERS),
        fixed: aside.contains_key(FIXED),
        operator: aside.contains_key(OPERATOR),
        sign_in: aside.contains_key(SIGN_IN),
        originals: aside.contains_key(ORIGINALS),
        aside: render(&head, &aside).ok()?,
    })
}

/// The `[operator]` table of the data directory at `data_dir`, read without opening it: whoever asks
/// a server something does so while it holds the directory.
pub fn operator_settings_at(data_dir: &Path) -> Result<Option<OperatorSettings>> {
    found_at(data_dir, OPERATOR, operator_of)
}

/// The `[originals]` table of the data directory at `data_dir`, read before its store is opened.
pub(crate) fn originals_settings_at(data_dir: &Path) -> Result<Option<OriginalsSettings>> {
    found_at(data_dir, ORIGINALS, originals_of)
}

fn found_at<T: Default>(data_dir: &Path, key: &str, read: impl FnOnce(&toml::Table) -> Result<T>) -> Result<T> {
    let path = data_dir.join(CONFIG);
    match std::fs::read(&path) {
        Ok(bytes) => found_in(&bytes, key, read),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(Error::Environment(format!("{}: {e}", path.display()))),
    }
}

impl Instance {
    /// The `[serve]` table of `config.toml`, when there is one. Works on a
    /// read-only instance.
    pub fn serve_settings(&self) -> Result<Option<ServeSettings>> {
        match self.meta().get_doc(&DocScope::Instance, CONFIG)? {
            None => Ok(None),
            Some(bytes) => serve_of(&parse(&bytes)?.1),
        }
    }

    /// The `[originals]` table of `config.toml`, when there is one.
    pub(crate) fn originals_settings(&self) -> Result<Option<OriginalsSettings>> {
        match self.meta().get_doc(&DocScope::Instance, CONFIG)? {
            Some(bytes) => originals_settings_in(&bytes),
            None => Ok(None),
        }
    }

    /// The `[search_helper]` table of `config.toml`, when there is one; an
    /// entry that cannot be read is an error, so that search never falls back
    /// to a model of its own unnoticed. A file that is no TOML at all is an
    /// error when it names the table anywhere; else it has none, so that a
    /// flag of `serve` stays the way past it.
    pub fn search_helper_settings(&self) -> Result<Option<SearchHelperSettings>> {
        match self.meta().get_doc(&DocScope::Instance, CONFIG)? {
            Some(bytes) => found_in(&bytes, SEARCH_HELPER, search_helper_of),
            None => Ok(None),
        }
    }

    /// The `[[workers]]` of `config.toml`, in their order. An entry that
    /// cannot be read is an error, so that photos do not wait unnoticed for a
    /// worker nobody set up; a file that is no TOML at all is one as for
    /// [`Instance::search_helper_settings`].
    pub fn worker_settings(&self) -> Result<Vec<WorkerSettings>> {
        match self.meta().get_doc(&DocScope::Instance, CONFIG)? {
            Some(bytes) => found_in(&bytes, WORKERS, workers_of),
            None => Ok(Vec::new()),
        }
    }

    /// What the `[fixed]` table of `config.toml` fixes. A table that cannot be
    /// read, or that names a setting this version does not know, is an error,
    /// so that a misspelt name leaves nothing open unnoticed; a file that is
    /// no TOML at all is one as for [`Instance::search_helper_settings`].
    pub fn fixed_settings(&self) -> Result<FixedSettings> {
        match self.meta().get_doc(&DocScope::Instance, CONFIG)? {
            Some(bytes) => found_in(&bytes, FIXED, fixed_of),
            None => Ok(FixedSettings::default()),
        }
    }

    /// The `[operator]` table of `config.toml`, when there is one; one that
    /// cannot be read is an error, as for [`Instance::fixed_settings`].
    pub fn operator_settings(&self) -> Result<Option<OperatorSettings>> {
        match self.meta().get_doc(&DocScope::Instance, CONFIG)? {
            Some(bytes) => found_in(&bytes, OPERATOR, operator_of),
            None => Ok(None),
        }
    }

    /// The `[sign_in]` table of `config.toml`, when there is one; one that
    /// cannot be read is an error, as for [`Instance::fixed_settings`].
    pub fn sign_in_settings(&self) -> Result<Option<SignInSettings>> {
        match self.meta().get_doc(&DocScope::Instance, CONFIG)? {
            Some(bytes) => found_in(&bytes, SIGN_IN, sign_in_of),
            None => Ok(None),
        }
    }

    /// Save `settings` as the `[serve]` table of `config.toml`, the file
    /// written whole: its head comment, the other keys and the keys of
    /// `[serve]` this version does not know are kept. A port of 0 is refused
    /// ([`PORT_ZERO`]): it would pick another port at every start; so is a
    /// share address of port 0. Without a share address neither share key is
    /// written, and those a file has are removed.
    pub fn save_serve_settings(&self, settings: &ServeSettings) -> Result<()> {
        self.writable()?;
        if settings.listen.port() == 0 || settings.share_listen.is_some_and(|at| at.port() == 0) {
            return Err(Error::Rejected(PORT_ZERO.into()));
        }
        let bytes = self.meta().get_doc(&DocScope::Instance, CONFIG)?;
        let (head, mut table) = parse(bytes.as_deref().unwrap_or(DEFAULT_CONFIG.as_bytes()))?;
        let serve = table.entry(SERVE).or_insert_with(|| toml::Value::Table(toml::Table::new()));
        let serve = serve.as_table_mut().ok_or_else(|| damaged("[serve] is not a table"))?;
        let strings = |items: Vec<String>| toml::Value::Array(items.into_iter().map(toml::Value::String).collect());
        serve.insert("listen".into(), toml::Value::String(settings.listen.to_string()));
        serve.insert("origins".into(), strings(settings.origins.clone()));
        serve.insert(
            "trust_proxy".into(),
            strings(settings.trust_proxy.iter().map(IpAddr::to_string).collect()),
        );
        match settings.share_listen {
            Some(at) => {
                serve.insert("share_listen".into(), toml::Value::String(at.to_string()));
                serve.insert("share_origins".into(), strings(settings.share_origins.clone()));
            }
            None => {
                serve.remove("share_listen");
                serve.remove("share_origins");
            }
        }
        self.meta().put_doc(&DocScope::Instance, CONFIG, &render(&head, &table)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(listen: &str, origins: &[&str], trust_proxy: &[&str]) -> ServeSettings {
        ServeSettings {
            listen: listen.parse().unwrap(),
            origins: origins.iter().map(|o| o.to_string()).collect(),
            trust_proxy: trust_proxy.iter().map(|p| p.parse().unwrap()).collect(),
            share_listen: None,
            share_origins: Vec::new(),
        }
    }

    fn read(text: &str) -> Result<Option<ServeSettings>> {
        serve_of(&parse(text.as_bytes())?.1)
    }

    #[test]
    fn the_head_comment_is_every_comment_and_blank_line_before_the_first_key() {
        assert_eq!(split_head("# a\n#\n# b\n\nx = 1\n# c\n"), ("# a\n#\n# b\n", "x = 1\n# c\n"));
        assert_eq!(split_head("x = 1\n"), ("", "x = 1\n"));
        assert_eq!(split_head("# only\n\n"), ("# only\n", ""));
        assert_eq!(split_head(""), ("", ""));
    }

    #[test]
    fn a_file_with_no_serve_table_has_no_setting_and_a_saved_one_reads_back() {
        assert_eq!(read(FIRST_CONFIG).unwrap(), None);
        assert_eq!(read(DEFAULT_CONFIG).unwrap(), None);
        let text =
            "[serve]\nlisten = \"0.0.0.0:8470\"\norigins = [\"http://nas.local:8470\"]\ntrust_proxy = [\"127.0.0.1\", \"::1\"]\n";
        assert_eq!(
            read(text).unwrap(),
            Some(settings("0.0.0.0:8470", &["http://nas.local:8470"], &["127.0.0.1", "::1"]))
        );
        assert_eq!(
            read("[serve]\nlisten = \"[::1]:9000\"\n").unwrap(),
            Some(settings("[::1]:9000", &[], &[])),
            "the lists may be left out"
        );
    }

    #[test]
    fn a_serve_table_that_cannot_be_read_is_damaged_and_says_what_is_wrong() {
        for (text, said) in [
            ("[serve\n", "config.toml cannot be read: "),
            ("serve = 1\n", "config.toml cannot be read: [serve] is not a table"),
            ("[serve]\norigins = []\n", "config.toml cannot be read: [serve] has no listen"),
            (
                "[serve]\nlisten = 8470\n",
                "config.toml cannot be read: [serve] listen is not a string",
            ),
            (
                "[serve]\nlisten = \"nas.local:8470\"\n",
                "config.toml cannot be read: [serve] listen = \"nas.local:8470\" is not an address and port",
            ),
            (
                "[serve]\nlisten = \"127.0.0.1:1\"\norigins = \"http://a\"\n",
                "config.toml cannot be read: [serve] origins is not a list",
            ),
            (
                "[serve]\nlisten = \"127.0.0.1:1\"\norigins = [1]\n",
                "config.toml cannot be read: [serve] origins holds something that is not a string",
            ),
            (
                "[serve]\nlisten = \"127.0.0.1:1\"\nshare_listen = 9000\n",
                "config.toml cannot be read: [serve] share_listen is not a string",
            ),
            (
                "[serve]\nlisten = \"127.0.0.1:1\"\nshare_listen = \"share.local:9\"\n",
                "config.toml cannot be read: [serve] share_listen = \"share.local:9\" is not an address and port",
            ),
            (
                "[serve]\nlisten = \"127.0.0.1:1\"\nshare_origins = [\"https://s.example\"]\n",
                "config.toml cannot be read: [serve] has share_origins but no share_listen",
            ),
            (
                "[serve]\nlisten = \"127.0.0.1:1\"\ntrust_proxy = [\"proxy\"]\n",
                "config.toml cannot be read: [serve] trust_proxy holds \"proxy\", which is not an address",
            ),
        ] {
            match read(text) {
                Err(Error::Damaged(message)) => assert!(message.starts_with(said), "{text:?}: {message}"),
                other => panic!("{text:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_share_address_reads_back_and_an_older_file_without_one_reads_as_before() {
        let text =
            "[serve]\nlisten = \"0.0.0.0:8470\"\nshare_listen = \"0.0.0.0:8471\"\nshare_origins = [\"https://share.example\"]\n";
        let shared = read(text).unwrap().unwrap();
        assert_eq!(shared.share_listen, Some("0.0.0.0:8471".parse().unwrap()));
        assert_eq!(shared.share_origins, vec!["https://share.example".to_owned()]);
        let older = read("[serve]\nlisten = \"0.0.0.0:8470\"\n").unwrap().unwrap();
        assert_eq!((older.share_listen, older.share_origins), (None, Vec::new()));
    }

    #[test]
    fn a_restored_file_keeps_everything_but_its_serve_table_which_is_set_aside_under_its_head() {
        let text = "# mine\n\ntop = 1\n\n[serve]\nlisten = \"0.0.0.0:8470\"\nextra = true\n\n[other]\na = 2\n";
        let set = set_aside(text.as_bytes()).unwrap();
        assert_eq!((set.serve, set.search_helper), (true, false));
        let (kept, aside) = (String::from_utf8(set.kept).unwrap(), String::from_utf8(set.aside).unwrap());
        assert_eq!(kept, "# mine\n\ntop = 1\n\n[other]\na = 2\n");
        assert_eq!(aside, "# mine\n\n[serve]\nextra = true\nlisten = \"0.0.0.0:8470\"\n");
        assert_eq!(read(&kept).unwrap(), None);
        assert_eq!(read(&aside).unwrap(), Some(settings("0.0.0.0:8470", &[], &[])));

        let set = set_aside(b"# only\n\n[serve]\nlisten = \"0.0.0.0:1\"\n").unwrap();
        assert_eq!(set.kept, b"# only\n", "a file left with no key is its head comment");
        assert_eq!(set_aside(FIRST_CONFIG.as_bytes()), None, "nothing to set aside");
        let broken = b"[serve\nlisten = 1\n";
        let set = set_aside(broken).unwrap();
        assert_eq!(
            (set.kept.as_slice(), set.aside.as_slice()),
            (DEFAULT_CONFIG.as_bytes(), broken.as_slice()),
            "a file that cannot be read is set aside whole"
        );
    }

    fn helper_table(fingerprint: &str) -> String {
        format!(
            "[search_helper]\naddress = \"search:8471\"\nfingerprint = \"{fingerprint}\"\ntoken_file = \"/run/secrets/search\"\n"
        )
    }

    #[test]
    #[cfg(unix)]
    fn a_search_helper_reads_back_and_one_that_cannot_be_read_says_what_is_wrong() {
        let read = |text: &str| found_in(text.as_bytes(), SEARCH_HELPER, search_helper_of);
        assert_eq!(read(DEFAULT_CONFIG).unwrap(), None);
        let good = helper_table(&"AB".repeat(32));
        assert_eq!(
            read(&good).unwrap(),
            Some(SearchHelperSettings {
                address: "search:8471".into(),
                fingerprint: "ab".repeat(32),
                token_file: "/run/secrets/search".into(),
            })
        );
        // A flag of `serve` is the way past a file that cannot be read, when it names no helper.
        assert_eq!(read("[serve\n").unwrap(), None);
        for (text, said) in [
            ("search_helper = 1\n".to_owned(), "[search_helper] is not a table"),
            ("[search_helper]\n".to_owned(), "[search_helper] has no address"),
            (good.replace("address = \"", "address = "), "cannot be read"),
            (good.replace("search:8471", "search"), "is not host:port"),
            (good.replace("search:8471", ":8471"), "is not host:port"),
            (good.replace("search:8471", "search:x"), "is not host:port"),
            (helper_table("ab"), "[search_helper] fingerprint is not the SHA-256"),
            (good.replace("/run/", "run/"), "token_file is not an absolute path"),
            (
                good.replace("\"/run/secrets/search\"", "2"),
                "[search_helper] token_file is not a string",
            ),
        ] {
            match read(&text) {
                Err(Error::Damaged(message)) => assert!(message.contains(said), "{text:?}: {message}"),
                other => panic!("{text:?}: {other:?}"),
            }
        }
    }

    fn worker_entry(address: &str) -> String {
        format!(
            "[[workers]]\naddress = \"{address}\"\nfingerprint = \"{}\"\ntoken_file = \"/run/secrets/worker\"\n",
            "ab".repeat(32)
        )
    }

    #[test]
    #[cfg(unix)]
    fn workers_read_back_in_their_order_and_one_that_cannot_be_read_says_what_is_wrong() {
        let read = |text: &str| found_in(text.as_bytes(), WORKERS, workers_of);
        assert_eq!(read(DEFAULT_CONFIG).unwrap(), []);
        let worker = |address: &str, connections| WorkerSettings {
            address: address.into(),
            fingerprint: "ab".repeat(32),
            token_file: "/run/secrets/worker".into(),
            connections,
        };
        let one = worker_entry("one:8472");
        let two = format!("{one}connections = 3\n\n{}", worker_entry("two:8472"));
        assert_eq!(read(&two).unwrap(), [worker("one:8472", 3), worker("two:8472", 1)]);
        // A flag of `serve` is the way past a file that cannot be read, when it names no worker.
        assert_eq!(read("[serve\n").unwrap(), []);
        for (text, said) in [
            ("workers = 1\n".to_owned(), "workers is not a list of tables"),
            ("workers = [1]\n".to_owned(), "workers is not a list of tables"),
            (one.replace("[[workers]]", "[workers]"), "workers is not a list of tables"),
            ("[[workers]]\n".to_owned(), "[[workers]] has no address"),
            (one.replace("address = \"", "address = "), "cannot be read"),
            (one.replace("one:8472", "one"), "is not host:port"),
            (
                one.replace(&"ab".repeat(32), "ab"),
                "[[workers]] fingerprint is not the SHA-256",
            ),
            (one.replace("/run/", "run/"), "token_file is not an absolute path"),
            (format!("{one}connections = 0\n"), "connections is not a number from 1 to 64"),
            (format!("{one}connections = 65\n"), "connections is not a number from 1 to 64"),
            (
                format!("{one}connections = \"2\"\n"),
                "connections is not a number from 1 to 64",
            ),
            (format!("{one}\n{one}"), "two [[workers]] have the address \"one:8472\""),
        ] {
            match read(&text) {
                Err(Error::Damaged(message)) => assert!(message.contains(said), "{text:?}: {message}"),
                other => panic!("{text:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn what_is_fixed_reads_back_and_a_name_nobody_knows_is_damaged() {
        let read = |text: &str| found_in(text.as_bytes(), FIXED, fixed_of);
        assert_eq!(read(DEFAULT_CONFIG).unwrap(), FixedSettings::default());
        assert_eq!(read("[fixed]\nsettings = []\n").unwrap(), FixedSettings::default());
        let two = read("[fixed]\nsettings = [\"folders\", \"listen\", \"folders\"]\n").unwrap();
        assert_eq!(two.names(), ["listen", "folders"]);
        assert!(two.holds(Fixable::Folders) && !two.holds(Fixable::Backup));
        let all = read("[fixed]\nsettings = [\"all\"]\n").unwrap();
        assert_eq!(
            all.names(),
            [
                "listen",
                "backup",
                "search",
                "faces",
                "places",
                "folders",
                "libraries",
                "computer"
            ]
        );
        // A flag of `serve` is the way past a file that cannot be read, when it fixes nothing.
        assert_eq!(read("[serve\n").unwrap(), FixedSettings::default());
        for (text, said) in [
            ("fixed = 1\n", "[fixed] is not a table"),
            ("[fixed]\n", "[fixed] has no settings"),
            ("[fixed]\nsettings = \"all\"\n", "settings is not a list of names"),
            ("[fixed]\nsettings = [1]\n", "settings is not a list of names"),
            (
                "[fixed]\nsettings = [\"listen\", \"listn\"]\n",
                "holds \"listn\", which is not one of listen,",
            ),
            ("[fixed\nsettings = [\"all\"]\n", "cannot be read"),
        ] {
            match read(text) {
                Err(Error::Damaged(message)) => assert!(message.contains(said), "{text:?}: {message}"),
                other => panic!("{text:?}: {other:?}"),
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn an_operators_socket_reads_back_and_a_key_nobody_knows_is_damaged() {
        let read = |text: &str| found_in(text.as_bytes(), OPERATOR, operator_of);
        assert_eq!(read(DEFAULT_CONFIG).unwrap(), None);
        assert_eq!(read("[serve\n").unwrap(), None, "a flag of `serve` is the way past it");
        let good = "[operator]\nsocket = \"/run/fotela/operator.sock\"\n";
        let socket = PathBuf::from("/run/fotela/operator.sock");
        let found = |look_only| {
            Some(OperatorSettings {
                socket: socket.clone(),
                look_only,
            })
        };
        assert_eq!(read(good).unwrap(), found(false));
        assert_eq!(read(&format!("{good}look_only = false\n")).unwrap(), found(false));
        assert_eq!(read(&format!("{good}look_only = true\n")).unwrap(), found(true));
        for (text, said) in [
            ("operator = 1\n".to_owned(), "[operator] is not a table"),
            ("[operator]\n".to_owned(), "[operator] has no socket"),
            ("[operator]\nsocket = 1\n".to_owned(), "socket is not a string"),
            (good.replace("/run/", "run/"), "is not the absolute path of a file"),
            (
                "[operator]\nsocket = \"/\"\n".to_owned(),
                "is not the absolute path of a file",
            ),
            (format!("{good}look_only = \"yes\"\n"), "look_only is not true or false"),
            (
                format!("{good}lookonly = true\n"),
                "has \"lookonly\", which this version does not know",
            ),
            (good.replace("[operator]", "[operator"), "cannot be read"),
        ] {
            match read(&text) {
                Err(Error::Damaged(message)) => assert!(message.contains(said), "{text:?}: {message}"),
                other => panic!("{text:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn with_an_operator_where_the_server_listens_is_fixed_whatever_else_is() {
        let names = |text: &str| fixed_of(&parse(text.as_bytes()).unwrap().1).unwrap().names();
        let operator = "[operator]\nsocket = \"/run/fotela/operator.sock\"\n";
        assert_eq!(names(operator), ["listen"]);
        assert_eq!(
            names(&format!("[fixed]\nsettings = [\"backup\"]\n{operator}")),
            ["listen", "backup"]
        );
    }

    #[test]
    fn originals_are_read_whole_and_what_is_not_known_or_missing_is_an_error() {
        let read = |text: &str| found_in(text.as_bytes(), ORIGINALS, originals_of);
        let key = if cfg!(windows) { "C:/etc/key" } else { "/etc/key" };
        let whole = &format!("[originals]\nendpoint = \"https://s3.example\"\nbucket = \"photos\"\nkey_file = \"{key}\"\n");
        assert_eq!(read("").unwrap(), None);
        let found = read(whole).unwrap().unwrap();
        assert_eq!((found.region.as_str(), found.folder.as_str()), ("auto", "fotela"));
        assert!(!found.has_key_inside());
        let inside = whole.replace(key, "originals-key");
        assert!(read(&inside).unwrap().unwrap().has_key_inside());
        for (text, why) in [
            (format!("{whole}buckets = \"x\"\n"), "buckets"),
            (whole.replace("bucket = \"photos\"\n", ""), "has no bucket"),
            (whole.replace(key, "key"), "not an absolute path"),
            (whole.replace(key, "./originals-key"), "not an absolute path"),
            (whole.replace("\"photos\"", "7"), "bucket is not a string"),
            (whole.replace("[originals]", "[originals"), "cannot be read"),
        ] {
            let said = read(&text).unwrap_err().to_string();
            assert!(said.contains(why), "{text}: {said}");
        }
    }

    const SIGN_IN_TABLE: &str = "[sign_in]\nname = \"Example sign-in\"\nissuer = \"https://id.example\"\nauthorize = \"https://id.example/authorize\"\nclient_id = \"https://photos.example\"\njwks = \"{}\"\n";

    #[test]
    fn a_sign_in_service_reads_back_and_a_key_nobody_knows_is_damaged() {
        let read = |text: &str| found_in(text.as_bytes(), SIGN_IN, sign_in_of);
        assert_eq!(read(DEFAULT_CONFIG).unwrap(), None);
        assert_eq!(read("[serve\n").unwrap(), None, "a flag of `serve` is the way past it");
        let found = read(SIGN_IN_TABLE).unwrap().unwrap();
        assert_eq!(
            (found.name.as_str(), found.issuer.as_str(), found.client_id.as_deref()),
            ("Example sign-in", "https://id.example", Some("https://photos.example"))
        );
        let without = SIGN_IN_TABLE.replace("client_id = \"https://photos.example\"\n", "");
        assert_eq!(read(&without).unwrap().unwrap().client_id, None);
        for (text, said) in [
            ("sign_in = 1\n".to_owned(), "[sign_in] is not a table"),
            ("[sign_in]\n".to_owned(), "[sign_in] has no name"),
            (without.replace("jwks = \"{}\"\n", ""), "[sign_in] has no jwks"),
            (
                without.replace("jwks = \"{}\"", "jwks = {}"),
                "[sign_in] jwks is not a string",
            ),
            (
                format!("{SIGN_IN_TABLE}clientid = \"x\"\n"),
                "has \"clientid\", which this version does not know",
            ),
            (SIGN_IN_TABLE.replace("[sign_in]", "[sign_in"), "cannot be read"),
        ] {
            match read(&text) {
                Err(Error::Damaged(message)) => assert!(message.contains(said), "{text:?}: {message}"),
                other => panic!("{text:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_restored_file_has_no_sign_in_service() {
        let set = set_aside(format!("# mine\n\ntop = 1\n\n{SIGN_IN_TABLE}").as_bytes()).unwrap();
        assert_eq!((set.operator, set.sign_in), (false, true));
        assert_eq!(set.kept, b"# mine\n\ntop = 1\n");
        let aside = String::from_utf8(set.aside).unwrap();
        assert!(
            aside.contains("[sign_in]") && aside.contains("https://id.example/authorize"),
            "{aside}"
        );
    }

    #[test]
    fn a_restored_file_has_no_operator() {
        let operator = "[operator]\nsocket = \"/run/fotela/operator.sock\"\n";
        let set = set_aside(format!("# mine\n\ntop = 1\n\n{operator}").as_bytes()).unwrap();
        assert_eq!((set.fixed, set.operator), (false, true));
        assert_eq!(set.kept, b"# mine\n\ntop = 1\n");
        assert_eq!(String::from_utf8(set.aside).unwrap(), format!("# mine\n\n{operator}"));
    }

    #[test]
    fn a_restored_file_has_nothing_fixed() {
        let set = set_aside(b"# mine\n\ntop = 1\n\n[fixed]\nsettings = [\"all\"]\n").unwrap();
        assert_eq!((set.serve, set.fixed), (false, true));
        assert_eq!(set.kept, b"# mine\n\ntop = 1\n");
        assert_eq!(set.aside, b"# mine\n\n[fixed]\nsettings = [\"all\"]\n");
    }

    #[test]
    fn a_restored_file_has_its_workers_set_aside_too() {
        let workers = format!("{}\n{}", worker_entry("one:8472"), worker_entry("two:8472"));
        let set = set_aside(format!("# mine\n\ntop = 1\n\n{workers}").as_bytes()).unwrap();
        assert_eq!((set.serve, set.search_helper, set.workers), (false, false, true));
        assert_eq!(set.kept, b"# mine\n\ntop = 1\n");
        assert_eq!(String::from_utf8(set.aside).unwrap(), format!("# mine\n\n{workers}"));
    }

    #[test]
    fn a_restored_file_has_its_search_helper_set_aside_too() {
        let helper = helper_table(&"ab".repeat(32));
        let text = format!("# mine\n\ntop = 1\n\n{helper}\n[serve]\nlisten = \"0.0.0.0:8470\"\n");
        let set = set_aside(text.as_bytes()).unwrap();
        assert_eq!((set.serve, set.search_helper), (true, true));
        assert_eq!(set.kept, b"# mine\n\ntop = 1\n");
        let aside = String::from_utf8(set.aside).unwrap();
        assert!(aside.contains("[serve]") && aside.contains(&helper), "{aside}");
        let set = set_aside(helper.as_bytes()).unwrap();
        assert_eq!((set.serve, set.search_helper), (false, true));
    }
}
