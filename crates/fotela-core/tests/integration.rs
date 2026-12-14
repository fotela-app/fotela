//! The integration tests of `fotela-core`, one test program: each file beside this one is a
//! module of it, so that the crate's dependencies are linked once rather than once a file.
//! `autotests = false` in Cargo.toml; the files that stay programs of their own are named there.

mod accounts;
mod backup;
mod backup_external;
mod backup_restore;
mod batch;
mod cache;
mod changes;
mod common;
mod config;
mod detail;
mod external;
mod external_purge;
mod external_verify;
mod external_view;
mod face_detection;
mod faces;
mod family;
mod feed;
mod follow;
mod import;
mod import_units;
mod index_epoch;
mod journal;
mod lease;
mod links;
mod lock_modes;
mod merge;
mod pair;
mod reextract;
mod rescan;
mod scan;
mod sharing;
mod takeout;
mod time_zone;
mod trash;
mod upload;
mod upload_sweep;
mod verify;
mod view;
mod watch_apply;
mod watch_config;
mod watch_remove;
mod watch_run;
mod writer;
