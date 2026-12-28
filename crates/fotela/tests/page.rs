//! The page as the server hands it out: its addresses, its assets, and what they tell a stranger.
//! What the page does is walked in a browser (`web/walk`); here nothing runs its script.
//!
//! A binary built without the front end holds a stand-in page instead. The tests that need the
//! real one print NOT TESTED then; with `FOTELA_TEST_WEB=works` they fail.

mod common;
use common::*;
use serde_json::json;
use std::collections::BTreeSet;

/// The application's own addresses, as its router has them (its own test holds it to this file).
const PATHS: &str = include_str!("../../../web/src/paths.json");
const GHOST: &str = "01JDXN00000000000000000000";

fn patterns() -> BTreeSet<String> {
    serde_json::from_str(PATHS).unwrap()
}

fn text(reply: &Reply) -> String {
    String::from_utf8(reply.body.clone()).expect("UTF-8")
}

/// The document of the front end, or `None`, saying so, when this binary was built without it.
fn document(server: &Server) -> Option<String> {
    let reply = server.get("/");
    assert_eq!(reply.status, 200);
    let html = text(&reply);
    if html.contains("<meta name=\"fotela-page\" content=\"not built\">") {
        let promised = std::env::var("FOTELA_TEST_WEB").is_ok_and(|v| v == "works");
        assert!(
            !promised,
            "FOTELA_TEST_WEB=works, and this binary was built without the front end"
        );
        for sentence in [
            "This fotela was built without its front end.",
            "npm run build in the web folder",
        ] {
            assert!(html.contains(sentence), "{html}");
        }
        eprintln!("NOT TESTED: this binary was built without the front end (web/dist/page)");
        return None;
    }
    assert!(html.contains("<meta name=\"fotela-page\" content=\"built\""), "{html}");
    Some(html)
}

/// Every value of the attribute `name` in `html`.
fn attributes(html: &str, name: &str) -> Vec<String> {
    let needle = format!(" {name}=\"");
    html.match_indices(&needle)
        .map(|(at, _)| html[at + needle.len()..].split('"').next().unwrap().to_owned())
        .collect()
}

/// The addresses of the assets the document names.
fn assets(html: &str) -> Vec<String> {
    let mut all = attributes(html, "src");
    all.extend(attributes(html, "href"));
    all
}

/// The addresses of the page, each with a library and an asset that exist, and with ones that do not.
fn addresses(asset: &str) -> Vec<String> {
    let mut all = Vec::new();
    // The page answers an album's or a person's address whatever it names: none is made here.
    for (slug, id, section, album) in [
        ("family", asset, "account", "01ARZ3NDEKTSV4RRFFQ69G5FAV"),
        ("nosuch", GHOST, "nosuch", GHOST),
    ] {
        for pattern in patterns() {
            let path = pattern
                .replace("{slug}", slug)
                .replace("{library}", slug)
                .replace("{asset_id}", id)
                .replace("{section}", section)
                .replace("{album_id}", album)
                .replace("{person_id}", album)
                .replace("{account_id}", album);
            assert!(!path.contains('{'), "{pattern}: a placeholder is left");
            all.push(path);
        }
    }
    all
}

fn headers(reply: &Reply) -> Vec<(String, String)> {
    reply.headers.iter().filter(|(n, _)| n != "date").cloned().collect()
}

#[test]
fn the_addresses_of_the_page_and_the_route_table_are_the_same() {
    let cli = Cli::new();
    let routes = cli.run(&["debug", "routes"]).ok().json();
    let table: BTreeSet<String> = routes
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["method"].as_str().unwrap(), r["path"].as_str().unwrap()))
        .filter(|(_, path)| {
            // `/c` is the guests' page and `/c/` its files and routes, not the page's; `/sign-in/`
            // is where a browser goes to and comes back from the sign-in service.
            *path != "/c"
                && !["/api/", "/t/", "/o/", "/c/", "/sign-in/", "/assets/", "/favicon.ico"]
                    .iter()
                    .any(|p| path.starts_with(p))
        })
        .map(|(method, path)| {
            assert_eq!(method, "GET", "{path}");
            path.to_owned()
        })
        .collect();
    assert_eq!(table, patterns());
}

#[test]
fn every_address_of_the_page_answers_the_same_document_whoever_asks_and_whatever_it_names() {
    let cli = Cli::new();
    cli.import().ok();
    let server = Server::start(&cli);
    let root = server.get("/");
    let cookie = server.setup("anna", "Anna", "anna's long password");
    let asset = server
        .request("/api/v1/libraries/family/timeline", &[("Cookie", cookie.as_str())])
        .json()["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(server.get("/api/v1/libraries").status, 401, "accounts exist");
    for path in addresses(&asset) {
        for (who, extra) in [("nobody", vec![]), ("anna", vec![("Cookie", cookie.as_str())])] {
            let reply = server.request(&path, &extra);
            assert_eq!(reply.status, 200, "{path} as {who}");
            assert!(reply.body == root.body, "{path} as {who}: another document");
            assert_eq!(headers(&reply), headers(&root), "{path} as {who}");
        }
    }
    let html = text(&root);
    for name in ["family", "Anna", "anna", asset.as_str()] {
        assert!(!html.contains(name), "the document names {name}");
    }
}

#[test]
fn every_asset_of_the_document_is_served_to_anyone_and_never_asked_for_again() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let Some(html) = document(&server) else { return };
    server.setup("anna", "Anna", "anna's long password");
    for address in assets(&html) {
        let reply = server.get(&address);
        assert_eq!(reply.status, 200, "{address}");
        let expected = match address.rsplit_once('.').unwrap().1 {
            "js" => "text/javascript; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "ico" => "image/x-icon",
            other => panic!("{address}: an asset of a kind not expected here ({other})"),
        };
        assert_eq!(reply.header("content-type"), Some(expected), "{address}");
        assert_eq!(
            reply.header("cache-control"),
            Some("private, max-age=31536000, immutable"),
            "{address}"
        );
        assert!(!reply.body.is_empty(), "{address}");
        // An address made of the content of the file: the name ends in a dash and a hash of 8.
        let stem = address.rsplit('/').next().unwrap().rsplit_once('.').unwrap().0;
        assert!(
            stem.len() > 9 && stem[..stem.len() - 8].ends_with('-'),
            "{address} has no hash of its content"
        );
        if !matches!(expected, "image/png" | "image/x-icon") {
            let body = text(&reply);
            for elsewhere in ["url(http", "url(//", "url(data:", "@import", "href=\"http", "href=\"//"] {
                assert!(!body.contains(elsewhere), "{address} holds {elsewhere}");
            }
        }
        assert_eq!(server.head(&address, &[]).status, 200, "{address}");
    }
}

/// The guests' page, or `None`, saying so, when this binary was built without it.
fn guest_document(server: &Server) -> Option<String> {
    let reply = server.get("/c");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("cache-control"), Some("no-cache"));
    let html = text(&reply);
    if html.contains("<meta name=\"fotela-page\" content=\"not built\">") {
        let promised = std::env::var("FOTELA_TEST_WEB").is_ok_and(|v| v == "works");
        assert!(
            !promised,
            "FOTELA_TEST_WEB=works, and this binary was built without the guests' page"
        );
        assert!(html.contains("This fotela was built without its guest page."), "{html}");
        eprintln!("NOT TESTED: this binary was built without the guests' page (web/dist/guest)");
        return None;
    }
    assert!(html.contains("<meta name=\"fotela-page\" content=\"guest\""), "{html}");
    Some(html)
}

#[test]
fn the_page_and_the_guests_page_name_only_files_of_their_own_take_no_change_and_answer_no_other_path() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    let page = document(&server);
    let root = server.get("/");
    assert_eq!(root.header("content-type"), Some("text/html; charset=utf-8"), "the document");
    assert_eq!(root.header("cache-control"), Some("no-cache"), "the document");
    assert_eq!(
        root.header("content-security-policy"),
        Some(
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; media-src 'self'; connect-src 'self'; \
             base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
        ),
        "the document"
    );

    // A path that is not declared is 404 and not the page.
    for path in [
        "/api/v1/nothing",
        "/api/nothing",
        "/api",
        "/nothing",
        "/index.html",
        "/photos",
        "/photos/",
        "/photos/family/a/b",
        "/settings",
        "/app.js",
        "/app.css",
        "/assets",
        "/assets/",
        "/assets/nothing.js",
        "/assets/index.html",
        "/assets/..%2findex.html",
        "/assets/%2e%2e/index.html",
    ] {
        let reply = server.get(path);
        assert_eq!(reply.status, 404, "{path}");
        assert!(reply.body != root.body, "{path} is answered with the page");
        assert!(!text(&reply).contains("fotela-page"), "{path}");
    }
    let missing = server.get("/assets/nothing.js");
    assert_eq!(missing.header("cache-control"), Some("no-store"), "a missing asset");

    // The page takes no change.
    for path in ["/", "/photos/family", "/settings/account", "/assets/nothing.js"] {
        let reply = server.post(path, &json!({}).to_string(), &[]);
        assert_eq!(reply.status, 405, "POST {path}");
    }

    if let Some(html) = &page {
        // No script and no style in it, and nothing named but its own assets.
        assert!(!html.contains("<style"), "a <style> element");
        assert!(!html.contains(" style=\""), "a style attribute");
        for (at, _) in html.match_indices("<script") {
            let tag = &html[at..at + html[at..].find('>').unwrap()];
            assert!(tag.contains(" src=\""), "a script without an address: {tag}");
            assert!(
                html[at..].split_once('>').unwrap().1.starts_with("</script>"),
                "a script with text: {tag}"
            );
        }
        for word in html.split(|c: char| c.is_whitespace() || c == '<' || c == '/') {
            if let Some((name, _)) = word.split_once('=') {
                assert!(
                    !name.to_ascii_lowercase().starts_with("on"),
                    "the attribute {name} runs inline script"
                );
            }
        }
        let named = assets(html);
        assert!(
            named.iter().any(|a| a.ends_with(".js")) && named.iter().any(|a| a.ends_with(".css")),
            "{named:?}"
        );
        for address in &named {
            assert!(address.starts_with("/assets/"), "{address}");
        }

        // The icon it names, and /favicon.ico is that icon.
        for (rel, ends) in [("icon", ".ico"), ("icon", ".svg"), ("apple-touch-icon", ".png")] {
            let tag = format!("<link rel=\"{rel}\" href=\"");
            let linked = html
                .match_indices(&tag)
                .map(|(at, _)| html[at + tag.len()..].split('"').next().unwrap())
                .any(|href| href.starts_with("/assets/") && href.ends_with(ends));
            assert!(linked, "no <link rel=\"{rel}\"> to a {ends} of the page's own: {named:?}");
        }
        let ico = named.iter().find(|a| a.ends_with(".ico")).unwrap();
        let reply = server.get("/favicon.ico");
        assert_eq!(reply.status, 200, "/favicon.ico");
        assert_eq!(reply.header("content-type"), Some("image/x-icon"), "/favicon.ico");
        assert_eq!(reply.header("cache-control"), Some("no-cache"), "/favicon.ico");
        assert_eq!(reply.body, server.get(ico).body, "/favicon.ico is not {ico}");
        // An ICO file: reserved 0, type 1, and the 16, 32 and 48 px pictures.
        assert_eq!(reply.body[..6], [0, 0, 1, 0, 3, 0], "/favicon.ico");
    } else {
        // Without the page there is no icon either: nothing, rather than a 404 in every log.
        let reply = server.get("/favicon.ico");
        assert_eq!(reply.status, 204, "/favicon.ico without the page");
        assert!(reply.body.is_empty(), "/favicon.ico without the page");
    }

    // The guests' page is a document of its own at /c, and its files are under /c only.
    if let Some(html) = guest_document(&server) {
        assert_ne!(Some(&html), page.as_ref(), "the guests' page is the page");
        assert!(!html.contains("<style") && !html.contains(" style=\""), "{html}");
        let named = assets(&html);
        assert!(
            named.iter().any(|a| a.ends_with(".js")) && named.iter().any(|a| a.ends_with(".css")),
            "{named:?}"
        );
        for address in &named {
            assert!(address.starts_with("/c/assets/"), "{address}");
            let reply = server.get(address);
            assert_eq!(reply.status, 200, "{address}");
            assert_eq!(
                reply.header("cache-control"),
                Some("private, max-age=31536000, immutable"),
                "{address}"
            );
            // Its script and style are its own, not the page's, nor served where the page's are (an
            // icon both draw is the same file in both).
            let file = address.trim_start_matches("/c/assets/");
            if file.ends_with(".js") || file.ends_with(".css") {
                assert_eq!(server.get(&format!("/assets/{file}")).status, 404, "{address}");
            }
        }
        let missing = server.get("/c/assets/nothing-12345678.js");
        assert_eq!(missing.status, 404, "a missing asset of the guests' page");
    }
}
