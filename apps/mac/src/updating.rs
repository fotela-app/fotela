//! "Check for updates…": asks GitHub for the newest version, asks the person,
//! downloads it, puts it in this app's place and opens the app again. All of
//! it only when the person clicks: nothing here runs at launch or on a timer,
//! because fotela makes no connection that nobody asked for.

use crate::{RELEASES, Shell};
use fotela_mac::update::{Phase, ThisCopy, UnderWay};
use std::error::Error as _;
use std::time::Duration;
use tauri::async_runtime::block_on;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_updater::{Error, UpdaterExt};

/// How long GitHub has to take the connection, and then to send more. There
/// is no limit on the whole: the download is over 100 MB, and a slow line is
/// not a broken one.
const CONNECT_WITHIN: Duration = Duration::from_secs(15);
const SILENT_AT_MOST: Duration = Duration::from_secs(30);

/// How an update ended that did not fail.
enum Done {
    /// This version is the newest one.
    Newest,
    NotNow,
    /// The new version is in place and the app is about to open again.
    Replaced,
}

/// The menu item was clicked. Returns at once: the dialogs, the download and
/// the installing wait on a thread of their own, some of them for the main one.
pub fn check(app: &AppHandle) {
    let app = app.clone();
    let copy = app.state::<Shell>().copy;
    match copy {
        ThisCopy::NotAnApp => crate::open(&app, RELEASES),
        ThisCopy::ReadOnly => {
            std::thread::spawn(move || {
                say(
                    &app,
                    "fotela is running from its disk image or from Downloads, so it cannot be replaced. \
                     Quit it, move it to Applications, open it there, then check again.",
                )
            });
        }
        ThisCopy::Replaceable => {
            std::thread::spawn(move || {
                let shell = app.state::<Shell>();
                let Some(under_way) = shell.updates.begin() else {
                    return;
                };
                let done = update(&app, &under_way);
                // The menu says so first: the dialogs wait for the person.
                drop(under_way);
                match done {
                    Ok(Done::Newest) => {
                        let version = &app.package_info().version;
                        say(&app, &format!("fotela {version} is the newest version."));
                    }
                    Ok(Done::NotNow | Done::Replaced) => {}
                    Err(sentence) => failed(&app, &sentence),
                }
            });
        }
    }
}

fn update(app: &AppHandle, under_way: &UnderWay<'_>) -> Result<Done, String> {
    let newest = app
        .updater_builder()
        .configure_client(|client| client.connect_timeout(CONNECT_WITHIN).read_timeout(SILENT_AT_MOST))
        .build()
        .and_then(|updater| block_on(updater.check()))
        .map_err(|e| format!("fotela could not check for updates: {}.", why(e)))?;
    let Some(update) = newest else {
        return Ok(Done::Newest);
    };
    let version = &update.version;
    if !may_install(app, version, &update.current_version) {
        return Ok(Done::NotNow);
    }

    // `serve` goes on until the download is here and its signature checked.
    let mut got = 0;
    under_way.now(Phase::downloading(version, got, None));
    let archive = block_on(update.download(
        |chunk, total| {
            got += chunk as u64;
            under_way.now(Phase::downloading(version, got, total));
        },
        || {},
    ))
    .map_err(|e| format!("fotela {version} could not be downloaded: {}.", why(e)))?;

    under_way.now(Phase::Installing {
        version: version.clone(),
    });
    app.state::<Shell>()
        .launcher
        .replace_app(|| update.install(&archive).map_err(why))
        .map_err(|why| format!("fotela {version} could not be installed: {why}."))?;
    // Not `restart`, which does not always reach `RunEvent::Exit`.
    app.request_restart();
    Ok(Done::Replaced)
}

/// Why it failed, as the end of a sentence.
fn why(e: Error) -> String {
    let why = match e {
        // Every answer that is not a success: no such file, or GitHub in trouble.
        Error::ReleaseNotFound => "GitHub answered, but did not say which version is the newest".into(),
        Error::TargetNotFound(_) | Error::TargetsNotFound(_) => "the newest version has no download for this Mac".into(),
        Error::Reqwest(e) if e.is_connect() => "GitHub cannot be reached".into(),
        Error::Reqwest(e) if e.is_timeout() => "GitHub stopped answering".into(),
        Error::Reqwest(e) => {
            // Without the address: that of a download is hundreds of characters long.
            let e = e.without_url();
            let cause = std::iter::successors(e.source(), |&cause| cause.source()).last();
            let cause = cause.map_or_else(|| e.to_string(), |cause| cause.to_string());
            format!("GitHub's answer could not be read ({cause})")
        }
        Error::Network(why) => why,
        e @ (Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::SignedVersionMismatch { .. }
        | Error::MissingSignedVersion) => format!("its signature was not accepted ({e})"),
        e => e.to_string(),
    };
    why.trim_end_matches('.').to_owned()
}

fn may_install(app: &AppHandle, version: &str, current: &str) -> bool {
    ask(
        app,
        &format!("fotela {version} is available. You have {current}. fotela stops while it is replaced, then opens again."),
        MessageDialogKind::Info,
        "Install and restart",
        "Not now",
    )
}

fn failed(app: &AppHandle, sentence: &str) {
    if ask(app, sentence, MessageDialogKind::Warning, "Open the releases page", "Close") {
        crate::open(app, RELEASES);
    }
}

fn ask(app: &AppHandle, message: &str, kind: MessageDialogKind, yes: &str, no: &str) -> bool {
    app.dialog()
        .message(message)
        .title("fotela")
        .kind(kind)
        .buttons(MessageDialogButtons::OkCancelCustom(yes.into(), no.into()))
        .blocking_show()
}

fn say(app: &AppHandle, message: &str) {
    app.dialog().message(message).title("fotela").blocking_show();
}
