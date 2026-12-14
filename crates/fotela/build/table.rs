//! The table of the front end's files, as the source of a generated module.
//! Standard library only: `build.rs` and a test both include this file.

use std::fs;
use std::path::{Path, PathBuf};

/// One file of the front end.
pub struct File {
    pub name: String,
    pub content_type: &'static str,
    pub path: PathBuf,
}

pub struct Page {
    pub document: PathBuf,
    /// Sorted by name.
    pub assets: Vec<File>,
}

const STAND_IN: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>fotela</title>\n<meta name=\"fotela-page\" content=\"not built\">\n</head>\n<body>\n<p>This fotela was built without its front end.</p>\n<p>To build it: run npm ci --ignore-scripts and npm run build in the web folder of the source, then build fotela again.</p>\n</body>\n</html>\n";

const GUEST_STAND_IN: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>fotela</title>\n<meta name=\"fotela-page\" content=\"not built\">\n</head>\n<body>\n<p>This fotela was built without its guest page.</p>\n</body>\n</html>\n";

/// One of the documents the front end is built into: the page, or the guests' page.
pub struct Front {
    /// The document's file name in its folder.
    pub document: &'static str,
    /// What the generated names begin with: `BUILT`, `DOCUMENT` and `ASSETS` follow it.
    pub prefix: &'static str,
    stand_in: &'static str,
}

/// The page, from `web/dist/page`.
pub const PAGE: Front = Front {
    document: "index.html",
    prefix: "",
    stand_in: STAND_IN,
};
/// The guests' page, from `web/dist/guest`.
pub const GUEST: Front = Front {
    document: "guest.html",
    prefix: "GUEST_",
    stand_in: GUEST_STAND_IN,
};

fn content_type(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        _ => return None,
    })
}

/// The entries of `dir` that do not begin with a dot, with their names.
fn entries(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut found = Vec::new();
    let listing = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in listing {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with('.') {
            found.push((name, entry.path()));
        }
    }
    Ok(found)
}

/// What is in `dist`: Ok(None) when there is no front end there.
pub fn read(dist: &Path) -> Result<Option<Page>, String> {
    read_as(dist, &PAGE)
}

/// What is in `dist` for `front`: Ok(None) when its document is not there.
pub fn read_as(dist: &Path, front: &Front) -> Result<Option<Page>, String> {
    let document = dist.join(front.document);
    if !document.is_file() {
        return Ok(None);
    }
    for (name, path) in entries(dist)? {
        let allowed = (name == front.document && path.is_file()) || (name == "assets" && path.is_dir());
        if !allowed {
            return Err(format!(
                "{} cannot be embedded: nothing is embedded without an address",
                path.display()
            ));
        }
    }
    let mut assets = Vec::new();
    let folder = dist.join("assets");
    if folder.is_dir() {
        for (name, path) in entries(&folder)? {
            if !path.is_file() {
                return Err(format!(
                    "{} is not a file: nothing is embedded without an address",
                    path.display()
                ));
            }
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            {
                return Err(format!(
                    "{} has a name that cannot be an address (letters, digits, . - _ only)",
                    path.display()
                ));
            }
            let extension = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
            let Some(content_type) = content_type(extension) else {
                return Err(format!("{} has an extension with no known content type", path.display()));
            };
            assets.push(File {
                name,
                content_type,
                path,
            });
        }
    }
    assets.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Some(Page { document, assets }))
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The source of the generated module.
pub fn module(page: Option<&Page>) -> String {
    module_as(page, &PAGE)
}

/// The source of the generated module for `front`, its names beginning with its prefix.
pub fn module_as(page: Option<&Page>, front: &Front) -> String {
    let p = front.prefix;
    match page {
        Some(page) => {
            let mut source = format!("pub const {p}BUILT: bool = true;\n");
            source.push_str(&format!(
                "pub static {p}DOCUMENT: &[u8] = include_bytes!({:?});\n",
                absolute(&page.document)
            ));
            source.push_str(&format!("pub static {p}ASSETS: &[(&str, &str, &[u8])] = &[\n"));
            for file in &page.assets {
                source.push_str(&format!(
                    "    ({:?}, {:?}, include_bytes!({:?})),\n",
                    file.name,
                    file.content_type,
                    absolute(&file.path)
                ));
            }
            source.push_str("];\n");
            source
        }
        None => format!(
            "pub const {p}BUILT: bool = false;\npub static {p}DOCUMENT: &[u8] = {:?}.as_bytes();\npub static {p}ASSETS: &[(&str, &str, &[u8])] = &[];\n",
            front.stand_in
        ),
    }
}

/// What the build does: the module's source, or why the build must fail.
pub fn decide(dist: &Path, required: bool) -> Result<String, String> {
    let page = read(dist)?;
    refuse_missing(page.is_none() && required, &PAGE, dist)?;
    Ok(module(page.as_ref()))
}

fn refuse_missing(missing: bool, front: &Front, dist: &Path) -> Result<(), String> {
    if missing {
        return Err(format!(
            "FOTELA_REQUIRE_WEB is set and there is no {} in {}: run npm ci --ignore-scripts and npm run build in web/",
            front.document,
            dist.display()
        ));
    }
    Ok(())
}

/// What the build does for `front`: its part of the module's source, or why the build must fail.
pub fn decide_as(dist: &Path, required: bool, front: &Front) -> Result<String, String> {
    let page = read_as(dist, front)?;
    refuse_missing(page.is_none() && required, front, dist)?;
    Ok(module_as(page.as_ref(), front))
}
