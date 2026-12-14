//! The front end's files, embedded in the executable. `build.rs` writes the
//! tables from the folders `web/dist/page` (or `FOTELA_WEB_DIST`) and
//! `web/dist/guest` (or `FOTELA_GUEST_DIST`); without a built front end each
//! holds one small page saying so.

include!(concat!(env!("OUT_DIR"), "/page.rs"));

/// The asset called `name`, its content type and bytes.
pub(crate) fn asset(name: &str) -> Option<(&'static str, &'static [u8])> {
    ASSETS
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, content_type, bytes)| (*content_type, *bytes))
}

/// The guests' page's asset called `name`, its content type and bytes.
pub(crate) fn guest_asset(name: &str) -> Option<(&'static str, &'static [u8])> {
    GUEST_ASSETS
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, content_type, bytes)| (*content_type, *bytes))
}

/// The page's icon in the ICO format, for `/favicon.ico`: the asset `favicon-<hash>.ico`.
pub(crate) fn favicon() -> Option<&'static [u8]> {
    ASSETS
        .iter()
        .find(|(n, _, _)| n.starts_with("favicon-") && n.ends_with(".ico"))
        .map(|(_, _, bytes)| *bytes)
}
