//! How hard the helper works, so that the rest of the computer stays
//! responsive: the lowest CPU priority (chosen at start, as it cannot be
//! raised again) and the threads of the matrix products. How much of the
//! time it is busy is the caller's to decide: it waits between photos, so
//! that a query never waits behind a pause.

/// The lowest CPU priority for this process: nice 19 on Unix. On Windows
/// whoever starts the helper (`fotela`, or the `--listen` front) starts it in
/// the idle priority class instead.
pub fn lower_priority() -> Result<(), String> {
    #[cfg(unix)]
    {
        rustix::process::setpriority_process(None, 19).map_err(|e| format!("cannot lower the priority: {e}"))
    }
    #[cfg(not(unix))]
    {
        Ok(())
    }
}

/// The most threads a request may ask for.
pub const MAX_THREADS: usize = 256;

/// Makes the matrix products use `threads` threads from the next request on,
/// also in plans already built (measured: 430 ms a photo on one thread, 351
/// ms after a change to four, on the M5).
pub fn set_threads(threads: usize) -> Result<(), String> {
    use tract_linalg::multithread::{Executor, set_default_executor};
    if threads == 0 || threads > MAX_THREADS {
        return Err(format!("{threads} threads: from 1 to {MAX_THREADS}"));
    }
    set_default_executor(if threads > 1 {
        Executor::multithread(threads)
    } else {
        Executor::SingleThread
    });
    Ok(())
}
