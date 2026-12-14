//! `config.toml`: the settings a person may change, at the root of the data
//! directory. One table so far, `[serve]`: where `fotela serve` listens when
//! it is started with none of `--port`, `--listen`, `--origin` or
//! `--trust-proxy` (OpenSpec `admin-console`, U3 and D8).
//!
//! The file is written whole and atomically ([`MetaStore::put_doc`]). The
//! comment at its head and every key this version does not know are kept;
//! other comments are not, as `toml` reads none. What a setting means (that
//! an origin is one, that an address other than this computer's needs one)
//! is the caller's to check; here a setting is only read and written.
//!
//! [`MetaStore::put_doc`]: fotela_store::MetaStore::put_doc

use crate::{Error, Instance, Result};
use fotela_store::DocScope;
use std::net::{IpAddr, SocketAddr};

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

/// A `config.toml` restored from a backup, with its `[serve]` table set
/// aside, so that a copy restored elsewhere does not listen where the
/// original did (OpenSpec `admin-console`, U4): what the copy keeps, and
/// what is set aside (the table alone, under the head comment). A file that
/// cannot be read is set aside whole and the copy starts from the default.
/// `None` when there is no `[serve]` table.
pub fn set_serve_aside(bytes: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let Ok((head, mut table)) = parse(bytes) else {
        return Some((DEFAULT_CONFIG.as_bytes().to_vec(), bytes.to_vec()));
    };
    let serve = table.remove(SERVE)?;
    let aside = toml::Table::from_iter([(SERVE.to_owned(), serve)]);
    // Both made from what was just read: neither can fail to be written.
    let (kept, aside) = (render(&head, &table).ok()?, render(&head, &aside).ok()?);
    Some((kept, aside))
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
        let (kept, aside) = set_serve_aside(text.as_bytes()).unwrap();
        let (kept, aside) = (String::from_utf8(kept).unwrap(), String::from_utf8(aside).unwrap());
        assert_eq!(kept, "# mine\n\ntop = 1\n\n[other]\na = 2\n");
        assert_eq!(aside, "# mine\n\n[serve]\nextra = true\nlisten = \"0.0.0.0:8470\"\n");
        assert_eq!(read(&kept).unwrap(), None);
        assert_eq!(read(&aside).unwrap(), Some(settings("0.0.0.0:8470", &[], &[])));

        let (kept, _) = set_serve_aside(b"# only\n\n[serve]\nlisten = \"0.0.0.0:1\"\n").unwrap();
        assert_eq!(kept, b"# only\n", "a file left with no key is its head comment");
        assert_eq!(set_serve_aside(FIRST_CONFIG.as_bytes()), None, "nothing to set aside");
        let broken = b"[serve\nlisten = 1\n";
        assert_eq!(
            set_serve_aside(broken),
            Some((DEFAULT_CONFIG.as_bytes().to_vec(), broken.to_vec())),
            "a file that cannot be read is set aside whole"
        );
    }
}
