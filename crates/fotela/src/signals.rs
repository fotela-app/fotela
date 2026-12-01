//! Ctrl-C and SIGTERM in lease mode (design §29, OpenSpec
//! `lockless-filesystems` D9): stop writing, then release the lease, so that
//! the next process takes over at once instead of waiting a lease lifetime.
//!
//! Installed only when a lease is taken, so that a data directory on a local
//! disk behaves exactly as before (a signal ends the process; the next open
//! recovers).
//!
//! The first signal closes the fence: the store writes nothing more. Then
//! - `serve` stops its writer, which drops the instance and so writes the
//!   release after the last write; the process exits 0;
//! - a read-only command releases its lease and exits 130;
//! - any other command fails at its next write, and the instance it drops on
//!   the way out writes the release.
//!
//! A second signal exits at once, without releasing: the next open then waits
//! one lease lifetime.

use fotela_core::LeaseHandle;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static INSTALLED: OnceLock<()> = OnceLock::new();
static ON_STOP: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static STOPPING: AtomicBool = AtomicBool::new(false);

/// Whether a signal has asked the process to stop: a request refused because
/// of that must not end the process itself, the signal's own path does.
pub(crate) fn stopping() -> bool {
    STOPPING.load(Ordering::SeqCst)
}

/// Run `f` on a thread of its own and wait for it at most `limit`; true when it finished.
pub(crate) fn within(limit: std::time::Duration, f: impl FnOnce() + Send + 'static) -> bool {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        f();
        let _ = done.send(());
    });
    finished.recv_timeout(limit).is_ok()
}

/// What to do on the first signal before exiting 0: `serve` stops its writer.
pub(crate) fn on_stop(stop: impl Fn() + Send + Sync + 'static) {
    let _ = ON_STOP.set(Box::new(stop));
}

/// Start the thread that waits for signals, once per process.
pub(crate) fn install(lease: LeaseHandle) {
    if INSTALLED.set(()).is_err() {
        return;
    }
    let started = std::thread::Builder::new().name("fotela-signals".into()).spawn(move || {
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("warning: signals will not release the lease: {e}");
                return;
            }
        };
        runtime.block_on(async move {
            let mut signals = match Signals::new() {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("warning: signals will not release the lease: {e}");
                    return;
                }
            };
            signals.next().await;
            eprintln!(
                "stopping: finishing what is being written, then releasing the lease (a second Ctrl-C stops at once, and the next start then waits for the lease to expire)"
            );
            STOPPING.store(true, Ordering::SeqCst);
            lease.stop_writes();
            if let Some(stop) = ON_STOP.get() {
                // On its own thread, so that a second signal is still heard
                // while the writer finishes (or is stuck in a `hard` mount).
                std::thread::spawn(move || {
                    stop();
                    std::process::exit(0);
                });
                signals.next().await;
                std::process::exit(130);
            }
            if lease.is_reader() {
                lease.release();
                std::process::exit(130);
            }
            signals.next().await;
            std::process::exit(130);
        });
    });
    if let Err(e) = started {
        eprintln!("warning: signals will not release the lease: {e}");
    }
}

/// SIGINT and SIGTERM on Unix; Ctrl-C elsewhere.
struct Signals {
    #[cfg(unix)]
    interrupt: tokio::signal::unix::Signal,
    #[cfg(unix)]
    terminate: tokio::signal::unix::Signal,
}

impl Signals {
    fn new() -> std::io::Result<Self> {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            Ok(Self {
                interrupt: signal(SignalKind::interrupt())?,
                terminate: signal(SignalKind::terminate())?,
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self {})
        }
    }

    async fn next(&mut self) {
        #[cfg(unix)]
        {
            std::future::poll_fn(|cx| {
                if self.interrupt.poll_recv(cx).is_ready() || self.terminate.poll_recv(cx).is_ready() {
                    std::task::Poll::Ready(())
                } else {
                    std::task::Poll::Pending
                }
            })
            .await
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}
