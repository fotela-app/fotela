//! The integration tests of `fotela-media`, one test program: each file beside this one is a
//! module of it, so that the crate's dependencies are linked once rather than once a file.
//! `autotests = false` in Cargo.toml; the files that stay programs of their own are named there.

mod extract;
mod known_dng;
