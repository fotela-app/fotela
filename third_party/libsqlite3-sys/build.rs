//! Compiles SQLite3 Multiple Ciphers with the switches `libsqlite3-sys` gives
//! SQLite, and the few that are this crate's own.

use std::env;

fn main() {
    let dir = sqlite3mc_src::source_dir();
    let source = dir.join(sqlite3mc_src::SOURCE_FILE);
    println!("cargo:include={}", dir.display());
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", source.display());

    let mut cc = cc::Build::new();
    cc.file(&source).warnings(false);

    // As libsqlite3-sys 0.40.0 builds its own SQLite.
    for on in [
        "SQLITE_CORE",
        "SQLITE_ENABLE_API_ARMOR",
        "SQLITE_ENABLE_COLUMN_METADATA",
        "SQLITE_ENABLE_DBSTAT_VTAB",
        "SQLITE_ENABLE_FTS3",
        "SQLITE_ENABLE_FTS3_PARENTHESIS",
        "SQLITE_ENABLE_FTS5",
        "SQLITE_ENABLE_JSON1",
        "SQLITE_ENABLE_RTREE",
        "SQLITE_ENABLE_STAT4",
        "SQLITE_SOUNDEX",
        "SQLITE_USE_URI",
        "HAVE_ISNAN",
        "_POSIX_THREAD_SAFE_FUNCTIONS",
    ] {
        cc.define(on, None);
    }
    cc.define("SQLITE_DEFAULT_FOREIGN_KEYS", "1")
        .define("SQLITE_ENABLE_LOAD_EXTENSION", "1")
        .define("SQLITE_THREADSAFE", "1")
        .define("HAVE_USLEEP", "1");
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        cc.define("HAVE_LOCALTIME_R", None);
    }
    let static_crt = env::var("CARGO_CFG_TARGET_FEATURE").is_ok_and(|v| v.split(',').any(|f| f == "crt-static"));
    if static_crt && env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|v| v == "msvc") {
        cc.static_crt(true);
    }

    // SQLite's temporary files are the one thing the cipher does not cover, so
    // there are none: temporary tables and sorts stay in memory, whatever a
    // connection asks for.
    cc.define("SQLITE_TEMP_STORE", "3");
    // fotela uses ChaCha20-Poly1305 (the default) and nothing else. The 2.8.0
    // source does not compile without at least one AES cipher, so the smallest stays.
    for off in ["AES_256_CBC", "SQLCIPHER", "RC4", "ASCON128", "AEGIS", "AES256GCM"] {
        cc.define(&format!("HAVE_CIPHER_{off}"), "0");
    }

    // An AES for old processors, and the one part under a licence (BSD-2-Clause)
    // that the rest does not need.
    cc.define("SQLITE3MC_AES_NO_VPAES", None);

    cc.compile("sqlite3");
}
