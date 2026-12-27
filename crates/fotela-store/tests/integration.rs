//! The integration tests of `fotela-store`, one test program: each file beside this one is a
//! module of it, so that the crate's dependencies are linked once rather than once a file.
//! `autotests = false` in Cargo.toml; the files that stay programs of their own are named there.

mod backup_set;
mod external;
mod plain;
mod probe;
mod restic;
mod sealed;
mod sealed_storage;
mod stores;
mod vectors;
