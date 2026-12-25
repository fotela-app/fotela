//! What `third_party/libsqlite3-sys` compiles in place of SQLite. A `rusqlite`
//! that asks for another version of that crate makes Cargo pass it over, and
//! plain SQLite takes a key without a word and writes in the clear.
//!
//! And what an encrypted index shows of what is in it.

use std::path::PathBuf;

use rusqlite::{Connection, OpenFlags, ffi};
use zeroize::Zeroizing;

use crate::{Index, IndexError, IndexFile};

const MARK: &str = "grandmother-at-the-lake";
const PLAIN: &[u8] = b"SQLite format 3\0";

struct Folder(tempfile::TempDir);

impl Folder {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }
    fn path(&self) -> PathBuf {
        self.0.path().join("index.db")
    }
    fn encrypted(&self, key: u8) -> IndexFile {
        IndexFile::encrypted(self.path(), Zeroizing::new([key; 32]))
    }
    fn plain(&self) -> IndexFile {
        IndexFile::plain(self.path())
    }
    /// The files here that hold `bytes`.
    fn holding(&self, bytes: &[u8]) -> Vec<String> {
        let mut found: Vec<String> = std::fs::read_dir(self.0.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| std::fs::read(p).unwrap().windows(bytes.len()).any(|w| w == bytes))
            .map(|p| p.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        found.sort();
        found
    }
}

/// `rows` albums named with the marked word, and the word in a full-text table.
fn fill(index: &Index, rows: u32) {
    index
        .tx(|conn| -> Result<(), IndexError> {
            conn.execute_batch("CREATE VIRTUAL TABLE IF NOT EXISTS words USING fts5(word)")?;
            conn.execute(
                "INSERT OR IGNORE INTO library(library_id, slug, name) VALUES ('L', 'l', ?1)",
                [MARK],
            )?;
            for n in 0..rows {
                conn.execute("INSERT INTO words VALUES (?1)", [format!("{MARK} {n}")])?;
            }
            Ok(())
        })
        .unwrap();
}

fn name(index: &Index) -> String {
    index.conn().query_row("SELECT name FROM library", [], |r| r.get(0)).unwrap()
}

#[test]
fn sqlite_is_the_one_with_the_cipher_and_the_one_the_bindings_describe() {
    let conn = Connection::open_in_memory().unwrap();
    let version: String = conn.query_row("SELECT sqlite3mc_version()", [], |r| r.get(0)).unwrap();
    assert!(version.starts_with("SQLite3 Multiple Ciphers "), "{version}");
    let cipher: String = conn.query_row("PRAGMA cipher", [], |r| r.get(0)).unwrap();
    assert_eq!(cipher, "chacha20");
    assert_eq!(rusqlite::version_number(), ffi::SQLITE_VERSION_NUMBER);
}

#[test]
fn an_encrypted_index_shows_nothing_of_a_row_in_any_of_its_files() {
    let dir = Folder::new();
    let file = dir.encrypted(0x2a);
    Index::create(&file, false).unwrap().close().unwrap();
    let index = Index::open(&file, true).unwrap().unwrap();
    fill(&index, 100);
    let log = std::fs::metadata(dir.0.path().join("index.db-wal")).unwrap().len();
    assert!(log > 10_000, "the rows are in the write-ahead log: {log}");
    assert_eq!(dir.holding(MARK.as_bytes()), [""; 0]);
    index.close().unwrap();
    assert_eq!(dir.holding(MARK.as_bytes()), [""; 0]);
    assert_eq!(dir.holding(PLAIN), [""; 0]);
    assert_eq!(name(&Index::open_read_only(&file).unwrap().unwrap()), MARK);
}

/// The control of the test above: the same rows are found where nothing is encrypted.
#[test]
fn a_plain_index_is_an_ordinary_sqlite_file_that_shows_its_rows() {
    let dir = Folder::new();
    let index = Index::create(&dir.plain(), false).unwrap();
    fill(&index, 100);
    assert!(dir.holding(MARK.as_bytes()).contains(&"index.db-wal".to_owned()));
    index.close().unwrap();
    assert_eq!(dir.holding(MARK.as_bytes()), ["index.db"]);
    assert!(std::fs::read(dir.path()).unwrap().starts_with(PLAIN));
}

/// The caller then builds it again.
#[test]
fn an_index_that_is_not_under_the_key_it_should_be_is_no_usable_one() {
    let dir = Folder::new();
    for (made, asked) in [
        (dir.encrypted(1), dir.encrypted(2)),
        (dir.encrypted(1), dir.plain()),
        (dir.plain(), dir.encrypted(1)),
    ] {
        Index::create(&made, false).unwrap().close().unwrap();
        assert!(Index::open(&asked, true).unwrap().is_none());
        assert!(Index::open_read_only(&asked).unwrap().is_none());
        assert!(Index::open(&made, true).unwrap().is_some(), "and asking changed nothing");
        std::fs::remove_file(dir.path()).unwrap();
    }
}

#[test]
fn an_index_built_again_beside_an_encrypted_one_is_under_its_key_and_is_taken_in_with_it_only() {
    let dir = Folder::new();
    let live = Index::create(&dir.encrypted(1), false).unwrap();
    let beside = dir.encrypted(1).with_extension("db.refresh");
    let fresh = Index::create(&beside, true).unwrap();
    fill(&fresh, 100);
    fresh.conn().execute_batch("DROP TABLE words").unwrap();
    fresh.close().unwrap();
    assert_eq!(dir.holding(MARK.as_bytes()), [""; 0]);
    live.replace_from(beside.path(), &[]).unwrap();
    assert_eq!(name(&live), MARK);
    assert_eq!(dir.holding(MARK.as_bytes()), [""; 0]);

    for other in [IndexFile::plain(beside.path()), dir.encrypted(2).with_extension("db.refresh")] {
        std::fs::remove_file(beside.path()).unwrap();
        Index::create(&other, true).unwrap().close().unwrap();
        live.replace_from(beside.path(), &[]).unwrap_err();
        assert_eq!(name(&live), MARK);
    }
}

#[test]
fn a_file_that_should_be_encrypted_and_is_not_is_an_error_before_it_has_a_row() {
    let dir = Folder::new();
    Index::create(&dir.plain(), false).unwrap().close().unwrap();
    let e = dir.encrypted(1).check_sealed().unwrap_err();
    assert!(e.to_string().contains("was not encrypted"), "{e}");
}

#[test]
fn an_error_of_an_encrypted_index_does_not_hold_its_key() {
    let dir = Folder::new();
    let file = dir.encrypted(0xab);
    Index::create(&file, false).unwrap().close().unwrap();
    let nowhere = dir.0.path().join("no-such-folder").join("index.db");
    let conn = file.connect(OpenFlags::default()).unwrap();
    let errors = [
        file.attach(&conn, &nowhere).unwrap_err(),
        IndexFile::encrypted(&nowhere, Zeroizing::new([0xab; 32]))
            .connect(OpenFlags::default())
            .unwrap_err(),
    ];
    for e in errors {
        assert!(!format!("{e} {e:?}").contains("abab"), "{e:?}");
    }
}

/// SQLite's temporary files are not encrypted, so none may be written.
#[test]
fn temporary_tables_and_sorts_never_go_to_a_file() {
    let conn = Connection::open_in_memory().unwrap();
    let in_memory: bool = conn
        .query_row("SELECT sqlite_compileoption_used('TEMP_STORE=3')", [], |r| r.get(0))
        .unwrap();
    assert!(in_memory);
}

/// The same, looked for: SQLite's temporary files have no name, or lose it as soon as they are
/// open, so only the list of what the process has open shows one. (Seen to fail with
/// `SQLITE_TEMP_STORE=1`.)
#[cfg(target_os = "linux")]
#[test]
fn sqlite_opens_no_temporary_file_while_an_index_is_built_and_a_large_result_is_sorted() {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    /// The files without a name that this process has open, as Linux shows them
    /// (`/var/tmp/#11156071 (deleted)`), and those that had one of SQLite's.
    fn temporary() -> Vec<PathBuf> {
        std::fs::read_dir("/proc/self/fd")
            .unwrap()
            .filter_map(|e| std::fs::read_link(e.ok()?.path()).ok())
            .filter(|p| {
                let name = p.file_name().unwrap_or_default().to_string_lossy();
                (name.starts_with('#') && name.ends_with(" (deleted)")) || name.starts_with("etilqs_")
            })
            .collect()
    }

    let unnamed = tempfile::tempfile_in("/var/tmp").unwrap();
    assert_eq!(temporary().len(), 1, "one that is there is seen");
    drop(unnamed);
    let dir = Folder::new();

    let (done, looks) = (AtomicBool::new(false), AtomicU32::new(0));
    let found = std::thread::scope(|s| {
        let watcher = s.spawn(|| {
            let mut found = Vec::new();
            while !done.load(Ordering::Relaxed) {
                found.extend(temporary());
                looks.fetch_add(1, Ordering::Relaxed);
            }
            found
        });
        let index = Index::create(&dir.encrypted(1), true).unwrap();
        fill(&index, 60_000);
        let sorted: u32 = index
            .conn()
            .query_row(
                "SELECT count(*) FROM (SELECT DISTINCT word || hex(randomblob(100)) AS w FROM words
                 WHERE words MATCH '\"grandmother-at-the-lake\"' ORDER BY w DESC LIMIT 1000000)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        index.close().unwrap();
        done.store(true, Ordering::Relaxed);
        assert_eq!(sorted, 60_000);
        watcher.join().unwrap()
    });
    assert!(looks.into_inner() > 100);
    assert_eq!(found, [PathBuf::new(); 0]);
}
