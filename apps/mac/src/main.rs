//! The Mac app's shell: the first window, the menu bar icon and its menu,
//! start at login, updating (`updating.rs`) and quitting. What it shows comes
//! from the launcher (`fotela_mac`), which has no Tauri in it.

mod updating;

use fotela_mac::places::{self, BUNDLE_ID, Places};
use fotela_mac::update::{Phase, ThisCopy, Updates};
use fotela_mac::{Launcher, State};
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::async_runtime::{block_on, spawn};
use tauri::menu::{AboutMetadata, CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{ActivationPolicy, AppHandle, Manager, RunEvent, Runtime, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as _};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tokio::signal::unix::{SignalKind, signal};

const WELCOME: &str = "welcome";
const TRAY: &str = "fotela";
/// Given to the app by its login item, so that a start at login does not
/// open the browser.
const AT_LOGIN: &str = "--at-login";
const RELEASES: &str = "https://github.com/fotela-app/fotela/releases";

struct Shell {
    launcher: Launcher,
    home: PathBuf,
    /// Whether "Start at login" may add a login item (`Places::may_start_at_login`).
    login_items: bool,
    updates: Updates,
    copy: ThisCopy,
}

/// "Check for updates…", the same item in every menu made. Its text changes
/// in place while a download goes on: a new menu closes the one that is open.
struct UpdatesItem<R: Runtime>(MenuItem<R>);

fn main() {
    let at_login = std::env::args().any(|a| a == AT_LOGIN);
    let app = tauri::Builder::default()
        // First: a second launch hands over to the first and exits here.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| surface(app)))
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .app_name(BUNDLE_ID)
                .arg(AT_LOGIN)
                .macos_launcher(MacosLauncher::LaunchAgent)
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![first_window, pick_folder, start])
        .setup(move |app| {
            quit_on_sigterm(app.handle().clone())?;
            setup(app, at_login)
        })
        .build(context());
    match app {
        Ok(app) => app.run(on_event),
        Err(e) => {
            eprintln!("fotela: {e}");
            std::process::exit(2);
        }
    }
}

/// SIGTERM (`kill`, or launchd ending the login item at log out) quits as
/// the menu does, so `serve` stops with the app. Caught with a handler, not
/// blocked: a program started from here inherits a blocked signal, and
/// `serve` would not hear it either.
fn quit_on_sigterm(app: AppHandle) -> std::io::Result<()> {
    let mut sigterm = block_on(async { signal(SignalKind::terminate()) })?;
    spawn(async move {
        sigterm.recv().await;
        app.exit(0);
    });
    Ok(())
}

/// What tauri.conf.json, capabilities/ and ui/ make, compiled in: once per
/// program, so the tests use this too.
fn context<R: Runtime>() -> tauri::Context<R> {
    tauri::generate_context!()
}

fn setup(app: &mut tauri::App, at_login: bool) -> Result<(), Box<dyn std::error::Error>> {
    let home = app.path().home_dir()?;
    let exe = std::env::current_exe()?.canonicalize()?;
    // A development run has no resources of its own: FOTELA_MAC_FOTELA names fotela.
    let resources = match places::bundle_of(&exe) {
        Some(_) => Some(app.path().resource_dir()?),
        None => None,
    };
    let places = Places::new(&home, resources.as_deref(), |name| std::env::var(name).ok())?;
    let login_items = places.may_start_at_login(&exe, cfg!(debug_assertions));
    let handle = app.handle().clone();
    let launcher = Launcher::new(places, move |_| {
        let app = handle.clone();
        let _ = handle.run_on_main_thread(move || refresh(&app));
    });
    let first_run = launcher.state() == State::FirstRun;
    let handle = app.handle().clone();
    let updates = Updates::new(move |_| {
        let app = handle.clone();
        let _ = handle.run_on_main_thread(move || show_phase(&app));
    });
    app.manage(UpdatesItem(MenuItem::with_id(
        app,
        "updates",
        Phase::Idle.item(),
        true,
        None::<&str>,
    )?));
    app.manage(Shell {
        launcher,
        home,
        login_items,
        updates,
        copy: ThisCopy::of(&exe),
    });

    TrayIconBuilder::with_id(TRAY)
        .icon(tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?)
        .icon_as_template(true)
        .tooltip("fotela")
        .menu(&menu(app.handle())?)
        .show_menu_on_left_click(true)
        .on_menu_event(on_menu)
        .build(app)?;

    if first_run {
        WebviewWindowBuilder::new(app, WELCOME, WebviewUrl::App("index.html".into()))
            .title("Welcome to fotela")
            .inner_size(520.0, 440.0)
            .resizable(false)
            .maximizable(false)
            .center()
            .build()?;
    } else {
        // In the menu bar only: no Dock icon.
        app.set_activation_policy(ActivationPolicy::Accessory);
        let app = app.handle().clone();
        std::thread::spawn(move || {
            let state = app.state::<Shell>().launcher.start();
            if let (Some(url), false) = (state.url(), at_login) {
                open(&app, url);
            }
        });
    }
    Ok(())
}

fn on_event(app: &AppHandle, event: RunEvent) {
    match event {
        // Closing the first window before Start quits; after it, the app
        // stays in the menu bar.
        RunEvent::ExitRequested { code: None, api, .. } => {
            if app.state::<Shell>().launcher.state() != State::FirstRun {
                api.prevent_exit();
            }
        }
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::Destroyed,
            ..
        } if label == WELCOME => {
            let _ = app.set_activation_policy(ActivationPolicy::Accessory);
        }
        RunEvent::Reopen { .. } => surface(app),
        // Every way out: Quit in the menu, Cmd-Q, logging out, shutting down.
        RunEvent::Exit => app.state::<Shell>().launcher.stop(),
        _ => {}
    }
}

/// The menu for the state the launcher is in now.
fn menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let shell = app.state::<Shell>();
    let state = shell.launcher.state();
    let folder = shell.launcher.settings().map(|s| s.data_dir);
    let login = shell.login_items && app.autolaunch().is_enabled().unwrap_or(false);

    let item = |id: &str, text: &str, enabled: bool| MenuItem::with_id(app, id, text, enabled, None::<&str>);
    let headline = item("state", &state.headline(&shell.home), false)?;
    let again = item("again", "Try again", true)?;
    let open = item("open", "Open fotela", state.url().is_some())?;
    let finder = item("folder", "Show photos folder in Finder", folder.is_some_and(|f| f.is_dir()))?;
    let start_at_login = CheckMenuItem::with_id(app, "login", "Start at login", shell.login_items, login, None::<&str>)?;
    // macOS's own About panel: the icon, the version and the copyright come
    // from the bundle's Info.plist.
    let about = PredefinedMenuItem::about(
        app,
        Some("About fotela"),
        Some(AboutMetadata {
            name: Some("fotela".into()),
            ..Default::default()
        }),
    )?;
    let updates = app.state::<UpdatesItem<R>>();
    let quit = item("quit", "Quit fotela", true)?;
    let note = item(
        "note",
        "Quitting stops the server. Phones can't back up until fotela runs again.",
        false,
    )?;
    let (a, b, c) = (
        PredefinedMenuItem::separator(app)?,
        PredefinedMenuItem::separator(app)?,
        PredefinedMenuItem::separator(app)?,
    );

    let mut items: Vec<&dyn IsMenuItem<R>> = vec![&headline];
    if state.may_try_again() {
        items.push(&again);
    }
    items.extend([
        &a as &dyn IsMenuItem<R>,
        &open,
        &finder,
        &b,
        &start_at_login,
        &about,
        &updates.0,
        &c,
        &quit,
        &note,
    ]);
    Menu::with_items(app, &items)
}

fn refresh<R: Runtime>(app: &AppHandle<R>) {
    if let (Some(tray), Ok(menu)) = (app.tray_by_id(TRAY), menu(app)) {
        let _ = tray.set_menu(Some(menu));
    }
}

/// What the menu says of an update under way.
fn show_phase(app: &AppHandle) {
    let phase = app.state::<Shell>().updates.phase();
    let item = app.state::<UpdatesItem<tauri::Wry>>();
    let _ = item.0.set_text(phase.item());
    let _ = item.0.set_enabled(phase.may_check());
}

fn on_menu(app: &AppHandle, event: MenuEvent) {
    let shell = app.state::<Shell>();
    match event.id().as_ref() {
        "open" => {
            if let Some(url) = shell.launcher.state().url() {
                open(app, url);
            }
        }
        "folder" => {
            if let Some(settings) = shell.launcher.settings() {
                let _ = app.opener().open_path(settings.data_dir.display().to_string(), None::<&str>);
            }
        }
        "login" if shell.login_items => {
            let login = app.autolaunch();
            let _ = match login.is_enabled() {
                Ok(true) => login.disable(),
                _ => login.enable(),
            };
            refresh(app);
        }
        "updates" => updating::check(app),
        "again" => {
            let app = app.clone();
            std::thread::spawn(move || app.state::<Shell>().launcher.start());
        }
        "quit" => app.exit(0),
        _ => {}
    }
}

/// A second launch, or a click on the app in Finder while it runs: the
/// first window if it is open, else fotela in the browser.
fn surface<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(WELCOME) {
        let _ = window.unminimize();
        let _ = window.set_focus();
    } else if let Some(url) = app.state::<Shell>().launcher.state().url() {
        open(app, url);
    }
}

fn open<R: Runtime>(app: &AppHandle<R>, url: &str) {
    let _ = app.opener().open_url(url, None::<&str>);
}

/// A folder as the first window shows it.
#[derive(Serialize)]
struct Place {
    path: PathBuf,
    shown: String,
    /// "412 GB free here.", or nothing when that cannot be told.
    free: String,
}

impl Place {
    fn new(path: PathBuf, home: &Path) -> Place {
        let free = places::free_bytes(&path)
            .map(|bytes| format!("{} free here.", places::size_text(bytes)))
            .unwrap_or_default();
        Place {
            shown: places::shown(&path, home),
            path,
            free,
        }
    }
}

/// The folder the first window offers.
#[tauri::command]
fn first_window(shell: tauri::State<'_, Shell>) -> Place {
    Place::new(shell.launcher.places().default_data_dir.clone(), &shell.home)
}

/// Let the person choose another folder; nothing when they cancel.
#[tauri::command]
async fn pick_folder<R: Runtime>(app: AppHandle<R>, window: tauri::WebviewWindow<R>, current: PathBuf) -> Option<Place> {
    let begin = current.ancestors().find(|p| p.is_dir()).map(Path::to_path_buf);
    let picked = tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = app
            .dialog()
            .file()
            .set_title("Where should fotela keep your photos?")
            .set_can_create_directories(true)
            .set_parent(&window);
        if let Some(dir) = begin {
            dialog = dialog.set_directory(dir);
        }
        let path = dialog.blocking_pick_folder()?.into_path().ok()?;
        Some(Place::new(path, &app.state::<Shell>().home))
    });
    picked.await.ok().flatten()
}

/// Start: make the folder fotela's, serve it, open it in the browser and
/// close the window. fotela's sentence when it refuses.
#[tauri::command]
async fn start<R: Runtime>(app: AppHandle<R>, folder: PathBuf) -> Result<(), String> {
    let launcher_app = app.clone();
    let url = tauri::async_runtime::spawn_blocking(move || launcher_app.state::<Shell>().launcher.first_start(&folder))
        .await
        .map_err(|e| e.to_string())??;
    if app.state::<Shell>().login_items {
        let _ = app.autolaunch().enable();
    }
    open(&app, &url);
    if let Some(window) = app.get_webview_window(WELCOME) {
        let _ = window.close();
    }
    refresh(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder};
    use tauri::webview::InvokeRequest;

    /// The app with the first window's commands and capability, as built,
    /// and one window of each label.
    fn app(places: Places) -> (tauri::App<MockRuntime>, Vec<tauri::WebviewWindow<MockRuntime>>) {
        let app = mock_builder()
            .plugin(tauri_plugin_updater::Builder::new().build())
            .invoke_handler(tauri::generate_handler![first_window, pick_folder, start])
            .build(context())
            .unwrap();
        app.manage(Shell {
            launcher: Launcher::new(places, |_| {}),
            home: "/Users/anna".into(),
            login_items: false,
            updates: Updates::new(|_| {}),
            copy: ThisCopy::NotAnApp,
        });
        let windows = [WELCOME, "other"]
            .map(|label| WebviewWindowBuilder::new(&app, label, Default::default()).build().unwrap())
            .into();
        (app, windows)
    }

    fn call(window: &tauri::WebviewWindow<MockRuntime>, cmd: &str, body: serde_json::Value) -> Result<serde_json::Value, String> {
        let request = InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: "tauri://localhost".parse().unwrap(),
            body: InvokeBody::Json(body),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.into(),
        };
        get_ipc_response(window, request)
            .map(|answer| answer.deserialize().unwrap())
            .map_err(|refusal| refusal.to_string())
    }

    #[test]
    fn the_first_window_may_call_its_commands_and_no_other_window_may() {
        let scratch = std::env::temp_dir().join(format!("fotela-mac-shell-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let not_empty = scratch.join("Documents");
        std::fs::create_dir_all(&not_empty).unwrap();
        std::fs::write(not_empty.join("letter.txt"), "keep me").unwrap();
        let fotela = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/fotela");
        assert!(
            fotela.is_file(),
            "{} is missing: cargo build -p fotela at the top of the repository",
            fotela.display()
        );
        let places = Places {
            settings_dir: scratch.join("settings"),
            default_data_dir: "/Users/anna/Fotela".into(),
            port: Some(0),
            log_dir: scratch.join("logs"),
            fotela,
            overridden: true,
        };
        let (_app, windows) = app(places);
        let (welcome, other) = (&windows[0], &windows[1]);

        let offered = call(welcome, "first_window", serde_json::json!({})).unwrap();
        assert_eq!(offered["shown"], "~/Fotela");
        assert_eq!(offered["path"], "/Users/anna/Fotela");
        // Allowed, and run: fotela itself refuses the folder.
        let refused = call(welcome, "start", serde_json::json!({ "folder": not_empty })).unwrap_err();
        assert!(refused.ends_with("is not empty\""), "{refused}");

        for (cmd, body) in [
            ("first_window", serde_json::json!({})),
            ("pick_folder", serde_json::json!({ "current": "/" })),
            ("start", serde_json::json!({ "folder": not_empty })),
        ] {
            let refusal = call(other, cmd, body).unwrap_err();
            assert!(refusal.contains("not allowed"), "{cmd}: {refusal}");
        }
        // An update begins in the menu only.
        for window in [welcome, other] {
            let refusal = call(window, "plugin:updater|check", serde_json::json!({})).unwrap_err();
            assert!(refusal.contains("not allowed"), "{refusal}");
        }
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
