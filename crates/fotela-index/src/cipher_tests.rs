//! What `third_party/libsqlite3-sys` compiles in place of SQLite. A `rusqlite`
//! that asks for another version of that crate makes Cargo pass it over, and
//! plain SQLite takes a key without a word and writes in the clear.

use std::path::Path;

use rusqlite::{Connection, Result, ffi};

const MARK: &[u8] = b"grandmother-at-the-lake";

fn open(path: &Path, key: Option<&str>) -> Result<Connection> {
    let conn = Connection::open(path)?;
    if let Some(key) = key {
        conn.pragma_update(None, "key", format!("raw:{key}"))?;
    }
    conn.pragma_update(None, "journal_mode", "WAL")?;
    Ok(conn)
}

fn fill(conn: &Connection) {
    conn.execute_batch("CREATE TABLE t(a TEXT); CREATE VIRTUAL TABLE f USING fts5(a);")
        .unwrap();
    for table in ["t", "f"] {
        conn.execute(
            &format!("INSERT INTO {table} VALUES (?1)"),
            [std::str::from_utf8(MARK).unwrap()],
        )
        .unwrap();
    }
}

/// Whether a file of `dir` holds `bytes`.
fn on_disk(dir: &Path, bytes: &[u8]) -> bool {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| std::fs::read(e.unwrap().path()).unwrap())
        .any(|file| file.windows(bytes.len()).any(|w| w == bytes))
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
fn a_database_with_a_key_shows_nothing_of_a_row_and_opens_with_that_key_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.db");
    let conn = open(&path, Some(&"2a".repeat(32))).unwrap();
    fill(&conn);
    // Once while the rows are in the write-ahead log, once in the file itself.
    assert!(!on_disk(dir.path(), MARK));
    conn.pragma_update(None, "wal_checkpoint", "TRUNCATE").unwrap();
    assert!(!on_disk(dir.path(), MARK));
    assert!(!on_disk(dir.path(), b"SQLite format 3"));
    drop(conn);

    let count =
        |key: Option<&str>| open(&path, key).and_then(|c| c.query_row("SELECT count(*) FROM t", [], |r| r.get::<_, i64>(0)));
    assert_eq!(count(Some(&"2a".repeat(32))).unwrap(), 1);
    for wrong in [None, Some("2b".repeat(32))] {
        let e = count(wrong.as_deref()).unwrap_err();
        assert_eq!(e.sqlite_error_code(), Some(ffi::ErrorCode::NotADatabase), "{e}");
    }
}

#[test]
fn a_database_without_a_key_is_an_ordinary_sqlite_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.db");
    let conn = open(&path, None).unwrap();
    fill(&conn);
    drop(conn);
    assert!(std::fs::read(&path).unwrap().starts_with(b"SQLite format 3\0"));
    assert!(on_disk(dir.path(), MARK));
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
