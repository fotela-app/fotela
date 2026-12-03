//! Taking an album whole: `GET /api/v1/albums/{album_id}/archive` (plan D23 S3).
//!
//! The answer is a ZIP of every file of the album's assets not in the trash, in the album's
//! order. It is streamed: a blocking thread writes the ZIP (stored entries, sizes after the data,
//! ZIP64 for a file of 4 GiB or more) into a bounded channel that is the response body. Nothing is
//! written on disk, and an album of any size takes a few chunks of memory. Who may ask is the
//! route's `Shown(Album)` need, decided in `auth::decide` like every other.

use crate::serve::{App, Failure, attachment, blocking};
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use fotela_core::{AlbumFile, Viewer};
use std::collections::HashSet;
use std::io::{self, Write};
use std::sync::Arc;
use tokio::sync::mpsc;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

/// How much the writer gathers before handing a chunk to the body.
const CHUNK: usize = 256 * 1024;
/// Chunks written ahead of what the client has taken: the memory an answer holds.
const AHEAD: usize = 4;
/// A file this size or larger needs ZIP64 sizes.
const LARGE: u64 = 0xFFFF_FFFF;

/// `GET /api/v1/albums/{album_id}/archive`.
pub(crate) async fn album(State(app): State<Arc<App>>, Path(album_id): Path<String>) -> Result<Response, Failure> {
    let id = album_id.clone();
    let found = blocking(&app, move |v| v.album_files(&id)).await?;
    let (title, files) = found.ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such album".into()))?;
    // A title of nothing but dots or separators names the file by the album's id instead.
    let stem = Some(plain(&title)).filter(|t| !t.is_empty()).unwrap_or(album_id);
    let (tx, mut rx) = mpsc::channel::<io::Result<Bytes>>(AHEAD);
    tokio::task::spawn_blocking(move || {
        let failed = tx.clone();
        if let Err(e) = write(&app.viewer, &files, Channel::new(tx)) {
            // A client that went away closed the channel: nothing to say about that.
            if !failed.is_closed() {
                eprintln!("error: taking an album whole: {e}");
                // The body ends with an error, which aborts the answer: the client sees a broken
                // download, never a ZIP that looks whole and is not.
                let _ = failed.blocking_send(Err(io::Error::other(e.to_string())));
            }
        }
    });
    let stream = futures_util::stream::poll_fn(move |cx| rx.poll_recv(cx));
    let mut response = (StatusCode::OK, Body::from_stream(stream)).into_response();
    let h = response.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::CONTENT_DISPOSITION, attachment(&format!("{stem}.zip")));
    Ok(response)
}

/// Write the ZIP of `files` into `sink`. A file whose original cannot be found any more (gone
/// from an external library's folder, or marked missing) is left out; `verify` reports those.
fn write(viewer: &Viewer, files: &[AlbumFile], sink: Channel) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut zip = ZipWriter::new_stream(sink);
    let mut names = Names::default();
    for file in files {
        let Some(mut original) = viewer.original_of(&file.asset_id, &file.role)? else {
            continue;
        };
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(time_of(&file.when))
            .large_file(original.length >= LARGE);
        zip.start_file(names.unique(file), options)?;
        io::copy(&mut original.reader, &mut zip)?;
    }
    let mut sink = zip.finish()?.into_inner();
    sink.flush()?;
    Ok(())
}

/// The ZIP's bytes, in chunks, to the response body. Writing fails once the body is dropped (the
/// client went away), which stops the writer.
struct Channel {
    tx: mpsc::Sender<io::Result<Bytes>>,
    buf: Vec<u8>,
}

impl Channel {
    fn new(tx: mpsc::Sender<io::Result<Bytes>>) -> Self {
        Self {
            tx,
            buf: Vec::with_capacity(CHUNK),
        }
    }

    fn send(&mut self) -> io::Result<()> {
        let chunk = std::mem::replace(&mut self.buf, Vec::with_capacity(CHUNK));
        self.tx
            .blocking_send(Ok(Bytes::from(chunk)))
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))
    }
}

impl Write for Channel {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        if self.buf.len() >= CHUNK {
            self.send()?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.buf.is_empty() { Ok(()) } else { self.send() }
    }
}

/// Entry names, each used once: a second file of the same name (compared without case, as many
/// file systems do) becomes `name (2).ext`, then `(3)`, and so on.
#[derive(Default)]
struct Names(HashSet<String>);

impl Names {
    fn unique(&mut self, file: &AlbumFile) -> String {
        let name = match &file.name {
            Some(name) if !plain(name).is_empty() => plain(name),
            _ => format!("{}.{}", file.asset_id, extension(&file.mime)),
        };
        let (stem, ext) = match name.rfind('.') {
            Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
            _ => (name.as_str(), ""),
        };
        let mut candidate = name.clone();
        let mut n = 2;
        while !self.0.insert(candidate.to_lowercase()) {
            candidate = format!("{stem} ({n}){ext}");
            n += 1;
        }
        candidate
    }
}

/// A name as one plain file name: no folder separator, no control character, no leading dot
/// (an entry named `../x` or `/x` must not leave the folder it is unpacked into).
fn plain(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c == '/' || c == '\\' || c.is_control() { '_' } else { c })
        .collect();
    cleaned.trim_start_matches('.').trim().to_owned()
}

/// An extension for a file imported without a recorded name, from the type found at import.
fn extension(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/heic" => "heic",
        "image/heif" => "heif",
        "image/avif" => "avif",
        "image/x-adobe-dng" => "dng",
        "video/quicktime" => "mov",
        "video/mp4" => "mp4",
        _ => "bin",
    }
}

/// `YYYY-MM-DDTHH:MM:SS…` as a ZIP time; the ZIP format's earliest (1980) when it cannot hold it.
fn time_of(when: &str) -> DateTime {
    let number = |range: std::ops::Range<usize>| when.get(range).and_then(|s| s.parse::<u16>().ok());
    let parts = (
        number(0..4),
        number(5..7),
        number(8..10),
        number(11..13),
        number(14..16),
        number(17..19),
    );
    if let (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(s)) = parts
        && let Ok(time) = DateTime::from_date_and_time(y, mo as u8, d as u8, h as u8, mi as u8, s as u8)
    {
        return time;
    }
    DateTime::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: Option<&str>, mime: &str) -> AlbumFile {
        AlbumFile {
            asset_id: "01JDXK3M8Q4T7W2N5R9B6C0FHZ".into(),
            role: "primary".into(),
            name: name.map(str::to_owned),
            mime: mime.into(),
            size: 1,
            when: "2019-06-01T08:00:00".into(),
        }
    }

    #[test]
    fn a_name_used_twice_gets_a_number_and_case_does_not_make_it_another_name() {
        let mut names = Names::default();
        assert_eq!(names.unique(&file(Some("IMG_1.jpg"), "image/jpeg")), "IMG_1.jpg");
        assert_eq!(names.unique(&file(Some("img_1.JPG"), "image/jpeg")), "img_1 (2).JPG");
        assert_eq!(names.unique(&file(Some("IMG_1.jpg"), "image/jpeg")), "IMG_1 (3).jpg");
        assert_eq!(names.unique(&file(Some("README"), "image/png")), "README");
        assert_eq!(names.unique(&file(Some("README"), "image/png")), "README (2)");
    }

    #[test]
    fn an_entry_name_never_leaves_the_folder_it_is_unpacked_into() {
        let mut names = Names::default();
        assert_eq!(names.unique(&file(Some("../../etc/passwd"), "image/jpeg")), "_.._etc_passwd");
        assert_eq!(names.unique(&file(Some("/abs.jpg"), "image/jpeg")), "_abs.jpg");
        assert_eq!(names.unique(&file(Some("a\\b.jpg"), "image/jpeg")), "a_b.jpg");
        assert_eq!(
            names.unique(&file(Some(".."), "image/heic")),
            "01JDXK3M8Q4T7W2N5R9B6C0FHZ.heic"
        );
        assert_eq!(names.unique(&file(None, "video/quicktime")), "01JDXK3M8Q4T7W2N5R9B6C0FHZ.mov");
    }

    #[test]
    fn the_entry_time_is_the_local_capture_time_and_a_time_the_format_cannot_hold_is_its_earliest() {
        let time = time_of("2019-06-01T08:00:02");
        assert_eq!((time.year(), time.month(), time.day()), (2019, 6, 1));
        assert_eq!((time.hour(), time.minute(), time.second()), (8, 0, 2));
        assert_eq!(time_of("1970-01-01T00:00:00Z"), DateTime::default());
        assert_eq!(time_of("not a time"), DateTime::default());
    }
}
