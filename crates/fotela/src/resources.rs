//! What the server says of the machine it runs on and of its own use of it: the
//! `resources` of `GET /api/admin/server`, and `GET /api/v1/server`, which an
//! administrator's phone asks with its device token. One builder makes both.
//!
//! Answering reads what was sampled and nothing else. The machine is sampled
//! every few seconds on a blocking thread. The caches' sizes need a walk of
//! `derived/`, so they are measured when someone asks and the last
//! measurement is ten minutes old or more, and answered as `null` until the
//! first is known. The originals' size is the index's sum of blob sizes.

use crate::serve::{App, Failure, blocking};
use axum::Json;
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use fotela_core::{CacheBytes, LibraryCounts};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use sysinfo::{MemoryRefreshKind, Pid, ProcessRefreshKind, ProcessesToUpdate, System};

/// How often the machine is sampled while the server runs.
const SAMPLE_EVERY: Duration = Duration::from_secs(5);
/// The caches are measured again once their last measurement is this old.
const MEASURE_EVERY: Duration = Duration::from_secs(600);

/// The machine and the server's use of it, as last sampled.
#[derive(Debug, Clone, Copy, Default)]
struct Machine {
    memory_total: u64,
    memory_available: u64,
    /// Resident memory of this process.
    process_memory: Option<u64>,
    /// This process's share of every core of the machine (0 to 100) between
    /// the last two samples; none before there are two.
    process_cpu_percent: Option<f64>,
    /// The file system that holds the data directory; 0 when it cannot be read.
    disk_total: u64,
    disk_available: u64,
}

/// What one sample keeps for the next.
struct Sampler {
    system: System,
    pid: Option<Pid>,
    /// When the last sample was taken, and the CPU time this process had used by then, in ms.
    last: Option<(Instant, u64)>,
}

#[derive(Default)]
struct Sizes {
    known: Option<CacheBytes>,
    measured: Option<Instant>,
    measuring: bool,
}

pub(crate) struct Resources {
    started: Instant,
    /// For the size of the file system that holds it.
    data_dir: PathBuf,
    cores: usize,
    sampler: Mutex<Sampler>,
    machine: Mutex<Machine>,
    sizes: Mutex<Sizes>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The size of the file system that holds `path`, and what is available on it to this user.
#[cfg(unix)]
pub(crate) fn disk(path: &Path) -> Option<(u64, u64)> {
    let fs = rustix::fs::statvfs(path).ok()?;
    Some((
        fs.f_blocks.saturating_mul(fs.f_frsize),
        fs.f_bavail.saturating_mul(fs.f_frsize),
    ))
}

/// A path as a mount point is written: a canonical one is `\\?\D:\photos`, or
/// `\\?\UNC\server\share` for `\\server\share`.
#[cfg(windows)]
fn without_prefix(path: &str) -> String {
    match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(path).to_owned(),
    }
}

/// The size of the disk whose mount point holds `path` (the longest that does), and what is available on it.
#[cfg(windows)]
pub(crate) fn disk(path: &Path) -> Option<(u64, u64)> {
    let path = without_prefix(&std::path::absolute(path).ok()?.to_string_lossy()).to_lowercase();
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .filter(|d| path.starts_with(&d.mount_point().to_string_lossy().to_lowercase()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| (d.total_space(), d.available_space()))
}

/// [`disk`] for a folder that may not be there yet: of the nearest folder above it that is.
pub(crate) fn disk_for(path: &Path) -> Option<(u64, u64)> {
    disk(path.ancestors().find(|p| p.is_dir())?)
}

/// Whether two folders that may not be there yet are on one disk.
pub(crate) fn same_disk(a: &Path, b: &Path) -> bool {
    let there = |path: &Path| path.ancestors().find(|p| p.is_dir()).map(Path::to_path_buf);
    let (Some(a), Some(b)) = (there(a), there(b)) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!((a.metadata(), b.metadata()), (Ok(a), Ok(b)) if a.dev() == b.dev())
    }
    #[cfg(not(unix))]
    {
        let drive = |path: &Path| {
            let path = PathBuf::from(without_prefix(&path.to_string_lossy()).to_lowercase());
            path.components().next().map(|c| c.as_os_str().to_owned())
        };
        drive(&a) == drive(&b)
    }
}

/// The load average over 1, 5 and 15 minutes; Windows has none.
#[cfg(unix)]
fn load_average() -> Option<[f64; 3]> {
    let load = System::load_average();
    Some([load.one, load.five, load.fifteen].map(|n| (n * 100.0).round() / 100.0))
}

#[cfg(windows)]
fn load_average() -> Option<[f64; 3]> {
    None
}

/// The bytes of the originals the data directory holds, those in the trash too: an external library's
/// stay in its own folder.
pub(crate) fn originals_bytes(app: &App, libraries: &[LibraryCounts]) -> u64 {
    let docs = app.libraries.now();
    libraries
        .iter()
        .filter(|counts| {
            docs.iter()
                .any(|doc| doc.library_id.to_string() == counts.library_id && doc.external_root.is_none())
        })
        .map(|counts| counts.bytes)
        .sum()
}

impl Resources {
    /// Takes the first sample at once: the memory and the disk are known from the start.
    pub(crate) fn new(data_dir: PathBuf) -> Self {
        let resources = Resources {
            started: Instant::now(),
            data_dir,
            cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
            sampler: Mutex::new(Sampler {
                system: System::new(),
                pid: sysinfo::get_current_pid().ok(),
                last: None,
            }),
            machine: Mutex::default(),
            sizes: Mutex::default(),
        };
        resources.sample();
        resources
    }

    pub(crate) fn uptime_seconds(&self) -> u64 {
        self.started.elapsed().as_secs()
    }

    /// Samples the machine and this process. Blocks: the disk may be a network share.
    fn sample(&self) {
        let mut sampler = locked(&self.sampler);
        let Sampler { system, pid, last } = &mut *sampler;
        system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        let now = Instant::now();
        let process = pid.and_then(|pid| {
            let what = ProcessRefreshKind::nothing().with_cpu().with_memory();
            system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, what);
            system.process(pid).map(|p| (p.memory(), p.accumulated_cpu_time()))
        });
        let process_cpu_percent = match (process, *last) {
            (Some((_, cpu_ms)), Some((then, then_ms))) => {
                let wall_ms = now.duration_since(then).as_secs_f64() * 1000.0;
                let share = cpu_ms.saturating_sub(then_ms) as f64 / (wall_ms * self.cores as f64) * 100.0;
                (wall_ms > 0.0).then(|| (share.min(100.0) * 10.0).round() / 10.0)
            }
            _ => None,
        };
        *last = process.map(|(_, cpu_ms)| (now, cpu_ms));
        let (disk_total, disk_available) = disk(&self.data_dir).unwrap_or_default();
        *locked(&self.machine) = Machine {
            memory_total: system.total_memory(),
            memory_available: system.available_memory(),
            process_memory: process.map(|(memory, _)| memory),
            process_cpu_percent,
            disk_total,
            disk_available,
        };
    }

    /// Measures the caches on a blocking thread when they are not known or
    /// the last measurement is old, unless a measurement runs already.
    fn measure(app: &Arc<App>) {
        {
            let mut sizes = locked(&app.resources.sizes);
            let fresh = sizes.measured.is_some_and(|at| at.elapsed() < MEASURE_EVERY);
            if fresh || sizes.measuring {
                return;
            }
            sizes.measuring = true;
        }
        let app = app.clone();
        tokio::task::spawn_blocking(move || {
            let known = app.viewer.cache_bytes();
            let mut sizes = locked(&app.resources.sizes);
            *sizes = Sizes {
                known: Some(known),
                measured: Some(Instant::now()),
                measuring: false,
            };
        });
    }

    /// Answers what was sampled and measured last, and starts a measurement of the caches if theirs is old.
    /// Where the computer is hidden (`[fixed]`), its figures are 0 or null: every key is always there, and
    /// a client knows by `cpu_cores`, which is never 0 otherwise.
    pub(crate) fn answer(app: &Arc<App>, libraries: &[LibraryCounts]) -> serde_json::Value {
        Self::measure(app);
        let m = *locked(&app.resources.machine);
        let caches = locked(&app.resources.sizes).known;
        let hidden = app.fixed.holds(fotela_core::Fixable::Computer);
        let (cores, m) = match hidden {
            true => (0, Machine::default()),
            false => (app.resources.cores, m),
        };
        serde_json::json!({
            "cpu_cores": cores,
            "load_average": load_average().filter(|_| !hidden),
            "process_cpu_percent": m.process_cpu_percent,
            "memory_total": m.memory_total,
            "memory_available": m.memory_available,
            "process_memory": m.process_memory,
            "disk_total": m.disk_total,
            "disk_available": m.disk_available,
            "originals_bytes": originals_bytes(app, libraries),
            "thumbnails_bytes": caches.map(|c| c.derived),
            "index_bytes": caches.map(|c| c.index),
        })
    }
}

/// Samples the machine every few seconds while the server runs, and measures the caches once.
pub(crate) fn sample_every(app: Arc<App>) {
    Resources::measure(&app);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(SAMPLE_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // The first tick is at once; the first sample was taken when the server started.
        tick.tick().await;
        loop {
            tick.tick().await;
            let app = app.clone();
            let _ = tokio::task::spawn_blocking(move || app.resources.sample()).await;
        }
    });
}

/// `GET /api/v1/server`: the version, how long the server has run, the
/// resources and the libraries' counts, for an administrator's page or
/// device. No path, password, hash or token.
pub(crate) async fn server(State(app): State<Arc<App>>) -> Result<Response, Failure> {
    let libraries = blocking(&app, |v| v.library_counts()).await?;
    let body = serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_seconds": app.resources.uptime_seconds(),
        "resources": Resources::answer(&app, &libraries),
        "libraries": libraries,
    });
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_canonical_path_is_on_the_disk_its_plain_one_is_on() {
        for (path, plain) in [
            (r"\\?\D:\photos", r"D:\photos"),
            (r"\\?\UNC\nas\photos\a", r"\\nas\photos\a"),
            (r"D:\photos", r"D:\photos"),
            (r"\\nas\photos", r"\\nas\photos"),
        ] {
            assert_eq!(without_prefix(path), plain);
        }
        let dir = tempfile::tempdir().unwrap();
        let canonical = dir.path().canonicalize().unwrap();
        assert!(canonical.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(disk(&canonical).unwrap().0, disk(dir.path()).unwrap().0);
        assert!(same_disk(&canonical, dir.path()));
    }

    #[test]
    fn the_process_share_of_the_machine_is_known_from_the_second_sample_and_shows_a_busy_core() {
        let data = tempfile::tempdir().unwrap();
        let resources = Resources::new(data.path().to_path_buf());
        let first = *locked(&resources.machine);
        assert_eq!(first.process_cpu_percent, None, "one sample is not a rate");
        assert!(
            first.memory_total > 0 && first.memory_available <= first.memory_total,
            "{first:?}"
        );
        assert!(first.process_memory.is_some_and(|m| m > 0), "{first:?}");
        assert!(first.disk_total > 0 && first.disk_available <= first.disk_total, "{first:?}");

        // One core kept busy for a while is about 1 / cores of the machine.
        let until = Instant::now() + Duration::from_millis(400);
        let mut spin = 0u64;
        while Instant::now() < until {
            spin = std::hint::black_box(spin.wrapping_add(1));
        }
        resources.sample();
        let busy = locked(&resources.machine)
            .process_cpu_percent
            .expect("two samples make a rate");
        let one_core = 100.0 / resources.cores as f64;
        assert!(
            busy > one_core * 0.3 && busy <= 100.0,
            "{busy} % with one of {} cores busy",
            resources.cores
        );
    }
}
