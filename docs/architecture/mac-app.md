---
title: The Mac app
status: current
last_reviewed: 2026-12-19
applies_to: [apps/mac/, scripts/build-mac-app.sh, scripts/mac-update-manifest.py]
---

# The Mac app

Fotela.app runs fotela for a person who never opens a terminal. The first time it opens, it asks
where the photos go, makes that folder a data directory with `fotela init`, starts `fotela serve`
there and opens the page, whose first-run wizard does the rest. From then on it lives in the menu
bar: its menu says whether fotela runs, and quitting the app stops `serve`. The app is a launcher
only. Everything a person does with their photos happens in the page.

It is `apps/mac/`: a Cargo workspace of its own, with its own `Cargo.lock`, built with
[Tauri 2](https://tauri.app). The root workspace (`crates/*`) does not include it, so the fotela
executable, the Docker image and the Linux and Windows legs of CI never compile it.

## What a person sees

- **First launch** (no settings yet): a window, "Welcome to fotela". It offers `~/Fotela`, or a
  folder chosen with **Change…**, says how much space is free there, and has **Start fotela**.
  Start makes the folder fotela's, serves it, opens the page (`http://127.0.0.1:8470/` at first) in
  the default browser, closes the window and adds the login item (below). If fotela refuses, for example
  because the folder is neither empty nor a data directory, the window shows fotela's own
  sentence and Start can be pressed again. Closing the window before Start quits the app.
- **The menu bar icon.** Its menu has, from the top: the state ("fotela is running", "Waiting for
  ~/Fotela", fotela's refusal, "fotela is stopped"); **Try again**, only while waiting or refused;
  **Open fotela**; **Show photos folder in Finder**; **Start at login** (a checkmark); **About fotela**, macOS's About panel with
  the app's icon, version and copyright from its `Info.plist`; **Check for updates…**, which installs a newer version when there is one ([Updating](#updating)); **Quit
  fotela**; and the note "Quitting stops the server. Phones can't back up until fotela runs
  again." The app has no Dock icon once the first window is gone.
- **Later launches** start `serve` on the saved folder. A launch by the person also opens the page;
  a launch by the login item does not. If the folder is not there, or holds no data directory (an
  unplugged drive), the app waits: it creates nothing and starts nothing, and **Try again** looks
  again. It never makes a new, empty library somewhere else.
- **Folders in the page.** The page's folder fields (a watched folder, the backup folder, an external
  library's folder) have a **Choose…** button that opens a folder browser of the server's folders, on
  every system. On the Mac that runs fotela it also offers macOS's own folder dialog. `serve` opens that, not the app: the page runs in the default browser, which has no way to the
  app ([serve](serve.md), "The folder dialog"). Tried with `fotela serve` run by hand, not yet under the app.
- **A second launch** while the app runs (from Finder or the Dock) opens fotela in the browser, or
  brings the first window forward while that is open.

## The core and the shell

The app is in two parts, so that the part with the decisions is tested against the real `fotela`
without a window:

- **The core** (`src/lib.rs` and its modules, no Tauri): `Settings`, `Places`, the launcher's
  `State` and `Launcher`, `Server`, and how far an update is (`Updates`, `Phase`).
  `tests/launcher.rs` drives it.
- **The shell** (`src/main.rs`, and `src/updating.rs` for updates): the first window, the tray
  icon and its menu, start at login, the ways to quit. It asks the core what to show and tells it
  what the person chose.

### The state

The launcher is in one `State` at a time, and every change of state is told to the shell, which
rebuilds the menu:

| State | When | First line of the menu |
| --- | --- | --- |
| `FirstRun` | No settings: the first window is open | fotela is not set up yet |
| `Starting` | `serve` was started and has not answered yet | fotela is starting… |
| `Running { url }` | `serve` said where it serves, and that address answers | fotela is running |
| `Waiting { data_dir }` | The saved folder is not there or has no `instance.json` | Waiting for `<folder>` |
| `Refused { sentence }` | `init` or `serve` refused, or `serve` stopped by itself | fotela's sentence |
| `Stopped` | The app stopped `serve` (it is quitting) | fotela is stopped |

`Launcher::first_start` (the first window's Start) is the only place `fotela init` runs. It runs
`init` only when the chosen folder has no `instance.json`, so a folder that already is a data
directory is used as it is, and a second press of Start after a refusal is safe. It refuses a
folder whose parent is missing, because `fotela init` makes missing parents: a folder on a drive
that went away would be made on the Mac's own disk instead. It saves the settings only after
`init` succeeded, so a refused folder leaves no settings and the first window comes back at the
next launch. `Launcher::start` (later launches, Try again) never creates anything.

### Running `fotela serve`

`Server::spawn` runs `fotela serve --data <folder>` with its standard output and error copied,
line by line, into `~/Library/Logs/Fotela/serve.log`. It gives no `--port` or `--listen`, so
`serve` listens where the data directory's `config.toml` says, else on `127.0.0.1:8470`
([listening and devices](listening-and-devices.md)). A flag would make the address the command
line's for that run, and the page would refuse to change it: a phone could never reach the Mac.
Only `FOTELA_MAC_PORT` adds `--port`.

The app takes the address from `serve`'s own `serving at <url>` line. The server is ready when it
has printed that line **and** that address answers HTTP. The port alone is not enough: another
program holding the port would answer while this `serve` is about to exit with "cannot serve on
127.0.0.1:8470: Address already in use". There is no time limit, because `serve` repairs and
rebuilds the index at start when it must.

When `serve` exits, the last line it printed that starts with `error: ` is its sentence (exit
codes and sentences are fotela's: 1 a problem in the data, 2 usage or environment). An exit with
no such line, a crash or a signal, gets a sentence naming the exit status and the log.

`Server::stop` sends SIGTERM, waits up to ten seconds, then sends SIGKILL. `serve` runs in a
process group of its own, and once it has ended, whatever of that group still runs (restic, a
decoder) gets SIGTERM, as launchd does when a service ends. On a local disk `serve` installs no
signal handler, so SIGTERM ends it at once (`crates/fotela/src/signals.rs`); in lease mode it
finishes what it writes and releases the lease first. A `Server` that is dropped while it runs
is stopped, and so is the server of a `Launcher` that is dropped.

### Quitting

The shell stops `serve` in Tauri's `RunEvent::Exit`, which every way out reaches: **Quit fotela**
(`AppHandle::exit`), Cmd-Q and a quit Apple Event (`applicationWillTerminate`), logging out and
shutting down. SIGTERM to the app (from `kill`, or from launchd ending the login item) is caught
by a handler and quits the same way. It must not be blocked instead: a program started by the app
inherits a blocked signal, and `serve` would then stop only by SIGKILL, ten seconds later. The
window closing does not quit once Start has run: `RunEvent::ExitRequested` is prevented unless the
state is still `FirstRun`.

## Updating

**Check for updates…** is the only thing the app itself connects to the internet for (the server
inside it downloads a search model only when an administrator asks for one in Administration → Search,
and afterwards an upgrade's new one, [search](search.md)). It never looks at launch or on a timer,
because fotela makes no outbound connection by default. A click does this,
with `tauri-plugin-updater` called from Rust only (no window may call it):

1. Read `latest.json` of the newest release on GitHub
   (`releases/latest/download/latest.json`; a draft or a pre-release is never the newest).
2. If its version is not newer, say so. If it is, ask: **Install and restart** or **Not now**.
3. Download the archive and check its signature, while `serve` goes on. The menu item shows the
   percentage.
4. Stop `serve`, put the new app in the old one's place, and open it again
   (`Launcher::replace_app`, then `request_restart`, which reaches `RunEvent::Exit`). `serve` stops
   first because it runs its helpers by path: it would go on with those of another version. If the
   app cannot be replaced, `serve` starts again.

Whatever fails is said in one sentence, with a button that opens the releases page. A copy that runs
from its disk image, or that macOS runs from a read-only place until it is moved (a download), cannot
be replaced and says to move it to Applications. A development run opens the releases page.

**What is trusted.** The app installs only an archive signed with the update key, whose public
half is `plugins.updater.pubkey` in `tauri.conf.json`. The signature also names the version
(`requireSignedVersion`), so an old archive cannot be offered as a new one. This signature is not
Apple's: it works without a Developer ID. An installed app trusts the key it was built with, so
**losing the private key, or changing it, means no installed app can update itself** and each
person must download the next version by hand. The key was made on 2026-12-18; a build from before
has no `pubkey` and refuses every update.

## Where things are

| What | Where | Override |
| --- | --- | --- |
| Settings (`settings.json`: the data directory) | `~/Library/Application Support/app.fotela.mac/` | `FOTELA_MAC_SETTINGS` |
| The folder the first window offers | `~/Fotela` | `FOTELA_MAC_DATA` |
| Where `serve` listens | the data directory's `config.toml`, else 127.0.0.1:8470 | `FOTELA_MAC_PORT` (passed as `--port`) |
| `serve.log` | `~/Library/Logs/Fotela/` | `FOTELA_MAC_LOGS` |
| The `fotela` program | `Fotela.app/Contents/Resources/fotela/fotela` | `FOTELA_MAC_FOTELA` |
| The login item | `~/Library/LaunchAgents/app.fotela.mac.plist` | none: any override turns it off |

The overrides are read once, at start, so that a test or a run by hand leaves the person's own
settings, photos, login items and port alone. A development run (`cargo run` in `apps/mac`) has
no resources of its own and must name `fotela` with `FOTELA_MAC_FOTELA`.

The bundle identifier `app.fotela.mac` names the settings folder, the login item and the
single-instance socket (`/tmp/app_fotela_mac_si.sock`). It must never change: an app with another
one would not find the folder it was given.

The settings are written beside and renamed into place. The app keeps nothing else: where `serve`
listens, the accounts and everything else are in the data directory.

## Start at login

`tauri-plugin-autostart`, in its LaunchAgent mode, writes
`~/Library/LaunchAgents/app.fotela.mac.plist` (label `app.fotela.mac`, `RunAtLoad`, the app's
executable with `--at-login`). It does not load it with `launchctl`: it takes effect at the next
login, and a launch with `--at-login` does not open the browser. Unchecking the menu item removes
the file.

It is added after the first Start, and the menu item works, only for a release build run from
`/Applications/` with no `FOTELA_MAC_*` override (`Places::may_start_at_login`). A login item left
by a copy run from the disk image, a build folder or a translocated download would point at
something about to go away. A debug build shows the item disabled.

## The first window

`ui/` is static HTML, CSS and JavaScript, with no build step: `index.html`, `welcome.css` (the
page's colour tokens from `web/src/theme.css`, light and dark) and `welcome.js`. It reaches the app
through `window.__TAURI__.core.invoke` (`withGlobalTauri`) and three commands of the app's own,
`first_window`, `pick_folder` (the folder picker of `tauri-plugin-dialog`, run from Rust) and
`start`. `build.rs` declares them in an app manifest, so a command runs only for a window whose
capability names it: `capabilities/welcome.json` gives the window labelled `welcome` those three
and nothing of any plugin. The content security policy allows the app's own files and its IPC
only. The test `the_first_window_may_call_its_commands_and_no_other_window_may` (`src/main.rs`)
calls them through Tauri's IPC with the capability as built.

## The bundle

`scripts/build-mac-app.sh <version>` builds the page and the release `fotela`,
`fotela-raw`, `fotela-faces` and `fotela-search`, packs the folder that the `macos-arm64` archive
ships with `scripts/package-release.sh` (the HEIC and video decoders, restic, the face models YuNet
and SFace, fotela's licences; no search model, which an administrator downloads from Administration →
Search), and runs `cargo tauri build`. Tauri's bundler puts
that folder, unchanged, in `Contents/Resources/fotela/`, where `fotela` finds its helpers beside
itself as it does in the archive, and the app's own licences in `Contents/Resources/licenses/`:
fotela's `LICENSE` and `NOTICE.txt`, which names the six crates below with their versions, where
their source is on crates.io, and their licence texts, read from the crates as downloaded, and
`rust-crates.txt`, the texts of every crate in the app's own program (`scripts/crate-licences.py`).
The app is signed ad hoc (`signingIdentity: "-"`) unless `APPLE_SIGNING_IDENTITY` names a
certificate; with a Developer ID it is also notarised
([CI and releases](../guides/ci-and-releases.md#the-mac-app)). Tauri signs the app's own program
and the bundle, and `package-release.sh` signs every program and library under
`Contents/Resources/fotela/` with the same identity and the hardened runtime, because Apple refuses
an app that holds one without it. The disk image is made with
`CI=true`, which keeps Tauri's script from asking Finder to arrange its window.

With the update key in `TAURI_SIGNING_PRIVATE_KEY`, it also makes what an installed app updates
itself from: `Fotela.app.tar.gz`, signed, and `latest.json`, written by
`scripts/mac-update-manifest.py`. That script refuses a signature made with another key than
`pubkey`, or for another version. How they are released is in
[CI and releases](../guides/ci-and-releases.md#the-mac-app).

The executable is `Contents/MacOS/fotela-mac`, the crate's name: named `Fotela`, it would collide
with the `fotela/` folder that Tauri's build copies beside it in `target/release`, on a
case-insensitive disk.

`icons/make.sh` makes the app icon (`icon.icns` and the PNGs, with the margin macOS gives every app
icon) and the menu bar icon (`tray.png`, the four blades in black, a template image) from
`web/src/icon/icon.svg`. Its output is committed.

## Licences

`deny.toml` at the top checks the app too:

```sh
cargo deny --manifest-path apps/mac/Cargo.toml --target aarch64-apple-darwin check
```

Tauri brings six crates under licences the allow-list does not have. Each is allowed by name, as
an exception that reaches only the app (accepted by the user on 2026-12-11): `option-ext`
(MPL-2.0, through `dirs`, in the app), `cssparser`, `cssparser-macros`, `selectors` and
`dtoa-short` (MPL-2.0, through `tauri-utils`, used while the app is built and not in it), and
`brotli` ("BSD-3-Clause AND MIT", which packs the window's files into the app and unpacks them
when it runs). The updater uses macOS's own TLS (`native-tls`) and needs no exception; its default,
rustls, would. MPL-2.0 stays off the allow-list, so the next MPL crate is still looked at. CI runs
this check on Linux in the `deny` job ([CI and releases](../guides/ci-and-releases.md)).

## Tests

```sh
cargo build -p fotela                       # at the top of the repository: the fotela the tests run
cd apps/mac
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

The tests run `target/debug/fotela` of the root workspace, or the program `FOTELA_MAC_TEST_FOTELA`
names, and fail without it. Each server listens on a port fotela picks (`--port 0`) and each
folder is under the system's temporary folder. They check that the first start makes, remembers
and serves the folder; that a later start on a missing folder, or on one with no data directory,
waits and creates nothing; that a second server on the same port, and a data directory another
fotela holds, are refused with fotela's own sentence; that a refused folder leaves no settings;
that a server that ends by itself is reported and can be started again; that stopping leaves no
process; that `serve` is stopped before the app is replaced and runs again when that fails; that
there is one update at a time; and that without `FOTELA_MAC_PORT` the app gives `serve` no
listening flag, so it listens where its data directory says.

## Not done, not verified

- **Not done:** a macOS job in CI (the app is built and tested on a Mac by hand); an Intel
  build; an automatic check. When an administrator changes where `serve` listens on the page, `serve` binds the new address while it
  runs, and the app does not hear of it: **Open fotela** opens the old address until the app is
  opened again. The menu does not look again by itself while it waits for a folder either: **Try
  again** does.
- **Updating, tried once:** on 2026-12-12 a copy of 0.0.1 outside Applications, signed with a
  throwaway key and pointed at a local server, was updated by a person's click: it fetched
  `latest.json` and the archive, replaced itself with 0.0.2 and opened again with one app and one
  `serve` on the same data directory and port; the page answered, `codesign --verify --deep
  --strict` passed and the copy carried no quarantine. Also checked that day: the tests below, and
  the plugin against a local server (no file, a broken answer, a stalled download, an archive whose
  signature is not accepted), each of which ended in its sentence.
- **Updating, not verified:** the password macOS asks for when the person may not write to the
  app's folder, whether macOS's App Management protection asks or refuses when the app replaces
  itself in Applications, whether permissions already given (Documents, an external drive) are
  asked for again, since each ad hoc build is a different program to macOS, and the real GitHub
  path: 0.1.0 is the first release that carries `latest.json`, so no app has had a newer one to
  find. Its address answers (2026-12-19).
- **Built at 0.1.0** on 2026-12-17 and checked from the outside: the bundled `fotela` says 0.1.0
  and finds every helper included (HEIC, DNG, video, restic, faces with SFace, search with no model
  installed); opened with overrides on a fresh data directory, it served it and, sent SIGTERM, left
  no `fotela serve`.
- **Notarised** on 2026-12-18: Apple accepted the app and the disk image at 0.1.0, both are stapled,
  and `spctl` says "Notarized Developer ID" for both. The bundled programs, signed with the hardened
  runtime (that time with a development certificate), passed `check-release.py`. The published 0.1.0
  disk image, downloaded on 2026-12-19 and given the quarantine mark a browser sets, is accepted by
  Gatekeeper, and so is the app in it. Not tried: opening a downloaded copy.
- **Not verified:** the first window and the menu driven by a person (built and checked from the
  outside only, on 2026-12-11: opened with overrides on a data directory made by `fotela init`, it
  served it where the data directory said, the default browser connected, and
  `osascript -e 'quit app "Fotela"'` left no `fotela serve`; opened on a missing folder, it created
  nothing and started nothing). Cmd-Q,
  logging out and shutting down are known to reach `RunEvent::Exit` by reading tao's
  `applicationWillTerminate`, not by trying them. The login item at a real login; whether macOS
  asks for access to a watched folder under `~/Documents` or a backup folder on an external drive
  under the app's name.
