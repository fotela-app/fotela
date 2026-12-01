//! The front end's files, embedded in the executable. `build.rs` writes the
//! table from the folder `web/dist/page` (or `FOTELA_WEB_DIST`); without a
//! built front end it holds one small page saying so.

include!(concat!(env!("OUT_DIR"), "/page.rs"));

/// The asset called `name`, its content type and bytes.
pub(crate) fn asset(name: &str) -> Option<(&'static str, &'static [u8])> {
    ASSETS
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, content_type, bytes)| (*content_type, *bytes))
}
