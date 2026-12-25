//! Keeps a photo out of what a failing program leaves behind.

/// A panic's message may quote what it failed on, so only its place is printed, and no core file is
/// written. For every process of this program.
pub fn leave_no_traces() {
    std::panic::set_hook(Box::new(|panic| {
        let at = panic
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        eprintln!("fotela-worker: stopped by a fault at {at}");
    }));
    if let Err(e) = no_core() {
        eprintln!("fotela-worker: core files cannot be turned off: {e}");
    }
}

/// No core file, for this process and those it starts. On Linux no memory of this process is handed to
/// a program that collects them either (`core_pattern` with a pipe), which the kernel does not hold to
/// the size limit; that also keeps another process of the same user from reading its memory. The
/// decoders are other programs, and that part does not reach them (README).
fn no_core() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use rustix::process::{Resource, Rlimit, setrlimit};
        let none = Rlimit {
            current: Some(0),
            maximum: Some(0),
        };
        setrlimit(Resource::Core, none)?;
    }
    #[cfg(target_os = "linux")]
    {
        use rustix::process::{DumpableBehavior, set_dumpable_behavior};
        set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    }
    Ok(())
}
