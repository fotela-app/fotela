//! The integration tests of `fotela`, one test program: each file beside this one is a
//! module of it, so that the crate's dependencies are linked once rather than once a file.
//! `autotests = false` in Cargo.toml; the files that stay programs of their own are named there.

mod account_cli;
mod accounts;
mod add_a_phone;
mod admin;
mod app_interface;
mod archive;
mod backup_cli;
mod backup_external_cli;
mod backup_keep;
mod backup_restore;
mod backup_restore_routes;
mod backup_routes;
mod backup_serve;
mod backup_storage;
mod backup_storage_killed;
mod batch;
mod case;
mod cli;
mod collect;
mod collect_links;
mod common;
mod console;
mod copy;
mod copy_to_storage;
mod crash;
mod device_cli;
mod devices;
mod encrypted;
mod external;
mod faces;
mod family;
mod fixed;
mod fixture;
mod folder_dialog;
mod folders;
mod guard;
mod guest_door;
mod invitations;
mod lease;
mod link_tokens;
mod listen;
mod listen_setting;
mod live;
mod locking;
mod login;
#[cfg(unix)]
mod look_only;
mod maintenance;
mod merge;
mod migrate;
mod moving_routes;
mod nfs;
#[cfg(unix)]
mod operator;
mod originals;
mod originals_bounds;
mod originals_cli;
mod originals_role;
mod outside;
mod pair;
mod places_serve;
mod proxy;
mod reextract;
mod remote;
mod sample_photos;
// Its stand-in is a script.
#[cfg(unix)]
mod search_cli;
mod search_serve;
mod serve;
mod share;
mod sign_in;
mod similar_decide;
mod similar_kept;
mod similar_work;
mod storage_behind;
mod storage_killed;
mod storage_owner;
mod takeout;
mod test_programs;
mod trash_cli;
mod trash_routes;
mod trash_serve;
mod upload;
mod watch_bulk;
mod watch_cli;
mod watch_serve;
mod windows;
#[cfg(unix)]
mod workers;
mod write;
mod zone;
