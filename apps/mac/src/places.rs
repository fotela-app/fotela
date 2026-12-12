//! Where the app keeps and finds things. Each place has an override, read
//! once at start, so that a test or a run by hand leaves the person's own
//! settings, photos, login items and port alone.

use std::path::{Path, PathBuf};

/// The app's bundle identifier. It names the settings folder and the login
/// item, so it never changes: an app with another one would not find the
/// photos it was given.
pub const BUNDLE_ID: &str = "app.fotela.mac";

/// The environment variables that replace a place.
pub const OVERRIDES: [&str; 5] = [
    "FOTELA_MAC_SETTINGS",
    "FOTELA_MAC_DATA",
    "FOTELA_MAC_PORT",
    "FOTELA_MAC_LOGS",
    "FOTELA_MAC_FOTELA",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// Holds `settings.json`. `~/Library/Application Support/<BUNDLE_ID>`, or `FOTELA_MAC_SETTINGS`.
    pub settings_dir: PathBuf,
    /// The folder the first window offers. `~/Fotela`, or `FOTELA_MAC_DATA`.
    pub default_data_dir: PathBuf,
    /// `--port` for `fotela serve` (this computer only), from
    /// `FOTELA_MAC_PORT`. Without it `serve` listens where its data directory
    /// says (an administrator changes that on the page), else on
    /// 127.0.0.1:8470: a port given on the command line could not be changed
    /// there, and a phone could never reach the Mac.
    pub port: Option<u16>,
    /// Holds `serve.log`. `~/Library/Logs/Fotela`, or `FOTELA_MAC_LOGS`.
    pub log_dir: PathBuf,
    /// The `fotela` program: in the app's resources, or `FOTELA_MAC_FOTELA`.
    pub fotela: PathBuf,
    /// Whether any override was given: such a run never registers a login item.
    pub overridden: bool,
}

impl Places {
    /// The places for a person whose home is `home`, with the app's
    /// resources in `resources` (none in a development run), each replaced by
    /// its variable in `var` when set.
    pub fn new(home: &Path, resources: Option<&Path>, var: impl Fn(&str) -> Option<String>) -> Result<Places, String> {
        let path = |name: &str, default: PathBuf| var(name).map(PathBuf::from).unwrap_or(default);
        let port = var("FOTELA_MAC_PORT")
            .map(|text| {
                text.parse::<u16>()
                    .map_err(|_| format!("FOTELA_MAC_PORT is not a port: {text}"))
            })
            .transpose()?;
        let fotela = match (var("FOTELA_MAC_FOTELA"), resources) {
            (Some(given), _) => PathBuf::from(given),
            (None, Some(resources)) => resources.join("fotela").join("fotela"),
            (None, None) => {
                return Err("this is not a built app: say where fotela is with FOTELA_MAC_FOTELA".into());
            }
        };
        Ok(Places {
            settings_dir: path(
                "FOTELA_MAC_SETTINGS",
                home.join("Library/Application Support").join(BUNDLE_ID),
            ),
            default_data_dir: path("FOTELA_MAC_DATA", home.join("Fotela")),
            port,
            log_dir: path("FOTELA_MAC_LOGS", home.join("Library/Logs/Fotela")),
            fotela,
            overridden: OVERRIDES.iter().any(|name| var(name).is_some()),
        })
    }

    /// Whether this app may add itself to the login items: only a release
    /// build, run from /Applications, with no override. An app opened from
    /// its disk image or a build folder would leave a login item behind that
    /// points at something about to go away.
    pub fn may_start_at_login(&self, exe: &Path, debug_build: bool) -> bool {
        !debug_build && !self.overridden && exe.starts_with("/Applications/")
    }
}

/// `path` as a person reads it: the home folder as `~`.
pub fn shown(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// The bytes free for this user on the disk that holds `path`, or would hold
/// it: a folder not made yet is measured at its nearest parent that exists.
pub fn free_bytes(path: &Path) -> std::io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let existing = path.ancestors().find(|p| p.exists()).unwrap_or(Path::new("/"));
    let c_path = std::ffi::CString::new(existing.as_os_str().as_bytes()).map_err(std::io::Error::other)?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `c_path` is a valid C string and `stats` is written by statvfs before it is read.
    if unsafe { libc::statvfs(c_path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: statvfs returned 0, so it filled `stats`.
    let stats = unsafe { stats.assume_init() };
    Ok(stats.f_bavail as u64 * stats.f_frsize)
}

/// A size as Finder says it: powers of 1000, whole numbers from 10 up.
pub fn size_text(bytes: u64) -> String {
    let (value, unit) = match bytes {
        b if b >= 1_000_000_000_000 => (b as f64 / 1e12, "TB"),
        b if b >= 1_000_000_000 => (b as f64 / 1e9, "GB"),
        b => (b as f64 / 1e6, "MB"),
    };
    if value >= 10.0 {
        format!("{value:.0} {unit}")
    } else {
        format!("{value:.1} {unit}")
    }
}
