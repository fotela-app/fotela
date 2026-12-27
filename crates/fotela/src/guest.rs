//! A guest of a collect link: naming themselves, listing their own files, seeing the album's when
//! the link says so, and thumbnails (OpenSpec change `family-and-friends`). The uploads are
//! `upload.rs`'s handlers, mounted again under `/c/uploads`.
//!
//! A guest is not an account and nothing is kept about them on the server: the `fotela_guest`
//! cookie holds the link's id and a secret the server made, and the guard (`auth.rs`) checks the
//! link in the index on every request and puts the [`Guest`] in the request. These handlers
//! decide nothing about who may call them. The link's token is read from the header
//! `X-Fotela-Link` once, by [`enter`], and is never in an address, a log or an answer; a link
//! that does not work is counted against the address as a wrong password is. Nothing here serves
//! an original, a detail, a face or a tag, and every answer is `no-store`.

use crate::auth::{GUEST_COOKIE, Guest, GuestCheck, guest_check, guest_cookie_value, new_guest_secret, now};
use crate::interim::Peer;
use crate::login::{bad_request, client_addr, from_https, parse_strings, too_many};
use crate::serve::{App, Door, Failure, Message, Path, blocking, code};
use crate::throttle::Verdict;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::header::{self, HeaderValue};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::links::link_token_hash;
use fotela_core::{ThumbSize, Viewer};
use fotela_protocol::journal::valid_guest_name;
use fotela_protocol::links::COLLECT;
use std::net::IpAddr;
use std::sync::Arc;

/// What a collect link's token starts with.
const COLLECT_PREFIX: &str = "fc1_";
/// The throttle's login part for every collect link: no login name can be it.
const COLLECT_KEY: &str = "\u{0}collect";
/// How long a guest's cookie lives: thirty days, the longest a link works by default.
const COOKIE_LIFE_S: u64 = 30 * 86_400;
/// The most items one page of the album's list asks for.
const PAGE: u32 = 500;

fn answer(body: serde_json::Value) -> Response {
    (StatusCode::OK, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

fn not_found() -> Failure {
    Failure(StatusCode::NOT_FOUND, "not found".into())
}

/// Whether `token` is a collect link's token in form: anything else is dead without being looked up.
fn shaped(token: &str) -> bool {
    token.len() == COLLECT_PREFIX.len() + 64
        && token.starts_with(COLLECT_PREFIX)
        && token[COLLECT_PREFIX.len()..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The journal's rule for a guest's name, and no mark that turns text around: a writer reads the
/// name in the waiting list, and it must read as it was written.
pub(crate) fn plain_guest_name(name: &str) -> bool {
    const TURNING: [char; 12] = [
        '\u{061C}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2066}', '\u{2067}',
        '\u{2068}', '\u{2069}',
    ];
    valid_guest_name(name) && !name.chars().any(|c| TURNING.contains(&c))
}

/// The name a guest gives, from the body `{"name"}`: the journal's own rule, since it stays there.
fn parse_name(body: &[u8]) -> Result<String, String> {
    let [name] = parse_strings(body, ["name"])?;
    if !plain_guest_name(&name) {
        return Err("\"name\" must be 1 to 64 characters with no control character".to_owned());
    }
    Ok(name)
}

/// The one `X-Fotela-Link` header's text.
fn link_header(headers: &HeaderMap) -> Result<&str, String> {
    let mut all = headers.get_all("x-fotela-link").iter();
    match (all.next(), all.next()) {
        (Some(value), None) => value.to_str().map_err(|_| "X-Fotela-Link is not plain text".to_owned()),
        (None, _) => Err("X-Fotela-Link is missing".to_owned()),
        _ => Err("X-Fotela-Link is there more than once".to_owned()),
    }
}

/// The cookie that makes a guest of this link.
fn cookie_of(link_id: &str, secret: &str, secure: bool) -> String {
    format!(
        "{GUEST_COOKIE}={}; HttpOnly; SameSite=Strict; Path=/c; Max-Age={COOKIE_LIFE_S}{}",
        guest_cookie_value(link_id, secret),
        if secure { "; Secure" } else { "" }
    )
}

/// A link that does not work: counted against the address, then answered as the guard answers it.
fn refused(app: &App, door: Door, addr: IpAddr, failure: Failure) -> Response {
    app.guest_throttle(door).failed(addr, COLLECT_KEY, app.auth.now_ms());
    failure.into_response()
}

/// `POST /c/guest` `{"name"}` with the link's token in `X-Fotela-Link`: make a guest of the link,
/// by the cookie it sets. 404 for a link that is not one, 403 `link_off` and `link_ended`.
pub(crate) async fn enter(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer { addr: peer, .. }): ConnectInfo<Peer>,
    Extension(door): Extension<Door>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let name = match parse_name(&body) {
        Ok(name) => name,
        Err(message) => return bad_request(message),
    };
    let token = match link_header(&headers) {
        Ok(token) => token.to_owned(),
        Err(message) => return bad_request(message),
    };
    let addr = crate::upload::guest_address(client_addr(&app, peer, &headers));
    if let Verdict::Wait { ms } = app.guest_throttle(door).check(addr, COLLECT_KEY, app.auth.now_ms()) {
        return too_many(ms);
    }
    // Its form first, then the document: the hashes are compared, not the tokens.
    let wanted = link_token_hash(&token);
    let link = shaped(&token)
        .then(|| {
            app.links()
                .links
                .iter()
                .find(|l| {
                    l.kind == COLLECT && l.withdrawn.is_none() && l.token.as_deref().is_some_and(|t| link_token_hash(t) == wanted)
                })
                .map(|l| l.link_id.to_string())
        })
        .flatten();
    let Some(link_id) = link else {
        return refused(&app, door, addr, not_found());
    };
    let looked = link_id.clone();
    let row = match blocking(&app, move |v| v.collect_link(&looked)).await {
        Ok(row) => row,
        Err(failure) => return failure.into_response(),
    };
    let Ok(secret) = new_guest_secret() else {
        return Failure(StatusCode::INTERNAL_SERVER_ERROR, "the server could not make a guest".into()).into_response();
    };
    let guest = match guest_check(Some((link_id.clone(), secret.clone())), row.as_ref(), now()) {
        GuestCheck::Guest(guest) => guest,
        GuestCheck::Off => {
            let off = Failure(
                StatusCode::FORBIDDEN,
                Message::coded(code::LINK_OFF, "this link is switched off"),
            );
            return refused(&app, door, addr, off);
        }
        GuestCheck::Ended => {
            let ended = Failure(StatusCode::FORBIDDEN, Message::coded(code::LINK_ENDED, "this link has ended"));
            return refused(&app, door, addr, ended);
        }
        GuestCheck::Dead | GuestCheck::NoGuest => return refused(&app, door, addr, not_found()),
    };
    let album = guest.album_id.clone();
    let title = match blocking(&app, move |v| v.album_by_id(&album)).await {
        Ok(Some(album)) => album.title,
        Ok(None) => return refused(&app, door, addr, not_found()),
        Err(failure) => return failure.into_response(),
    };
    let cookie = cookie_of(&link_id, &secret, from_https(&headers));
    let mut response = answer(serde_json::json!({
        "album": title,
        "guests_see": guest.guests_see,
        "name": name,
    }));
    response
        .headers_mut()
        .insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).expect("a cookie is ASCII"));
    response
}

/// `GET /c/mine`: what this guest added through this link, not in the trash, oldest first:
/// `[{id, version, waiting}]`.
pub(crate) async fn mine(State(app): State<Arc<App>>, Extension(guest): Extension<Guest>) -> Result<Response, Failure> {
    let listed = blocking(&app, move |v| {
        let mut items = Vec::new();
        for asset in v.guest_assets(&guest.link_id, &guest.guest_id)? {
            let mut item = serde_json::json!({ "id": asset.asset_id, "waiting": asset.waiting });
            if let Some(version) = Viewer::guest_version(&asset) {
                item["version"] = version.into();
            }
            items.push(item);
        }
        Ok(items)
    })
    .await?;
    Ok(answer(serde_json::Value::Array(listed)))
}

/// `GET /c/album`: with `guests_see`, the album's assets that are not waiting and not in the
/// trash, `[{id, version}]`; otherwise 404.
pub(crate) async fn album(State(app): State<Arc<App>>, Extension(guest): Extension<Guest>) -> Result<Response, Failure> {
    if !guest.guests_see {
        return Err(not_found());
    }
    let listed = blocking(&app, move |v| {
        let (mut items, mut after) = (Vec::new(), None::<String>);
        loop {
            let Some(page) = v.album_page(&guest.album_id, after.as_deref(), PAGE)? else {
                return Ok(None);
            };
            items.extend(
                page.items
                    .into_iter()
                    .map(|i| serde_json::json!({ "id": i.id, "version": i.version })),
            );
            match page.next {
                Some(next) => after = Some(next),
                None => return Ok(Some(items)),
            }
        }
    })
    .await?
    .ok_or_else(not_found)?;
    Ok(answer(serde_json::Value::Array(listed)))
}

/// Whether this guest may see the thumbnail of `asset_id`: a file of their own through this link,
/// or with `guests_see` one the album holds that is neither waiting nor in the trash.
fn may_see(v: &Viewer, guest: &Guest, asset_id: &str) -> fotela_core::Result<bool> {
    if v.guest_assets(&guest.link_id, &guest.guest_id)?
        .iter()
        .any(|a| a.asset_id == asset_id)
    {
        return Ok(true);
    }
    if !guest.guests_see {
        return Ok(false);
    }
    // `asset` leaves out a file that waits.
    Ok(v.asset(asset_id)?
        .is_some_and(|d| d.trashed_at.is_none() && d.albums.contains(&guest.album_id)))
}

/// `GET /c/t/{asset_id}/{edge}`: a thumbnail of an asset the guest may see, else 404; never kept.
pub(crate) async fn thumbnail(
    State(app): State<Arc<App>>,
    Extension(guest): Extension<Guest>,
    Path((asset_id, edge)): Path<(String, u32)>,
) -> Result<Response, Failure> {
    let missing = || Failure(StatusCode::NOT_FOUND, "no thumbnail".into());
    let size = ThumbSize::from_edge(edge).ok_or_else(missing)?;
    let id = asset_id.clone();
    let kept = blocking(&app, move |v| match may_see(v, &guest, &id)? {
        true => Ok(Some(v.kept_thumbnail(&id, size, false)?)),
        false => Ok(None),
    });
    let thumb = match kept.await?.ok_or_else(missing)? {
        Some(kept) => kept,
        None => {
            let _permit = app.decoders.acquire().await.map_err(|_| missing())?;
            let made = blocking(&app, move |v| v.thumbnail(&asset_id, size));
            made.await?.ok_or_else(missing)?
        }
    };
    Ok((
        [
            (header::CACHE_CONTROL, HeaderValue::from_static("private, no-store")),
            (header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg")),
        ],
        thumb.bytes,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn a_name_is_one_to_sixty_four_characters_with_no_control_character_and_nothing_that_turns_it_around() {
        assert_eq!(parse_name(br#"{"name": "Aunt May"}"#).as_deref(), Ok("Aunt May"));
        assert_eq!(parse_name(r#"{"name": "Zoë 李"}"#.as_bytes()).as_deref(), Ok("Zoë 李"));
        let longest = "x".repeat(64);
        assert_eq!(parse_name(format!(r#"{{"name": "{longest}"}}"#).as_bytes()), Ok(longest));
        for bad in [
            r#"{"name": ""}"#.to_owned(),
            r#"{"name": "   "}"#.to_owned(),
            format!(r#"{{"name": "{}"}}"#, "x".repeat(65)),
            r#"{"name": "a\nb"}"#.to_owned(),
            r#"{"name": "a\u0000b"}"#.to_owned(),
            // A mark that turns the text around would make the name read otherwise.
            r#"{"name": "May\u202Egpj.exe"}"#.to_owned(),
            r#"{"name": "\u2067May"}"#.to_owned(),
            r#"{"name": 7}"#.to_owned(),
            r#"{"name": "May", "extra": 1}"#.to_owned(),
            r#"{}"#.to_owned(),
            "not json".to_owned(),
        ] {
            assert!(parse_name(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_link_token_is_its_prefix_and_sixty_four_lower_case_hex_or_dead_unlooked() {
        let good = format!("fc1_{}", "ab01".repeat(16));
        assert!(shaped(&good));
        for bad in [
            String::new(),
            format!("fi1_{}", "ab01".repeat(16)),
            format!("fc1_{}", "AB01".repeat(16)),
            format!("fc1_{}", "ab01".repeat(15)),
            format!("{good}0"),
        ] {
            assert!(!shaped(&bad), "{bad}");
        }
    }

    #[test]
    fn the_link_header_is_there_exactly_once() {
        let mut headers = HeaderMap::new();
        assert!(link_header(&headers).is_err());
        headers.append("x-fotela-link", HeaderValue::from_static("fc1_a"));
        assert_eq!(link_header(&headers), Ok("fc1_a"));
        headers.append("x-fotela-link", HeaderValue::from_static("fc1_b"));
        assert!(link_header(&headers).is_err());
    }

    #[test]
    fn the_cookie_is_http_only_strict_and_for_the_guest_paths_alone() {
        let secret = "ab".repeat(32);
        let plain = cookie_of("01JDXA00000000000000000001", &secret, false);
        assert!(
            plain.starts_with(&format!("fotela_guest=01JDXA00000000000000000001.{secret};")),
            "{plain}"
        );
        for part in ["HttpOnly", "SameSite=Strict", "Path=/c;"] {
            assert!(plain.contains(part), "{plain}");
        }
        assert!(!plain.contains("Secure"));
        assert!(cookie_of("01JDXA00000000000000000001", &secret, true).ends_with("; Secure"));
        // What the guard reads back is the same link and secret.
        let mut headers = HeaderMap::new();
        let pair = plain.split(';').next().unwrap();
        headers.insert(header::COOKIE, HeaderValue::from_str(pair).unwrap());
        assert_eq!(
            crate::auth::guest_cookie(&headers),
            Some(("01JDXA00000000000000000001".to_owned(), secret))
        );
    }
}
