//! The one thread that writes: an [`Instance`] cannot be shared between
//! threads, so a server hands its operations to this thread and waits.
//!
//! Whatever is queued while a group is being flushed becomes the next group,
//! one journal flush per library. There is no timer: a lone operation is
//! recorded at once. When the journal or the index fails the writer stops for
//! good and refuses everything after (the instance must not be written
//! through again, see [`Instance::submit_group`]).

use crate::{Error, GroupItem, Instance, Result, Submitted};
use fotela_protocol::Op;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, OnceLock};

/// Submissions taken into one group at most.
const MAX_GROUP: usize = 1024;

/// A `run` or `run_mut` closure with its answer channel folded in.
type RunJob = Box<dyn FnOnce(&mut Instance) + Send>;

/// Where the answer to one submission goes.
type Reply = Sender<Result<Submitted>>;

enum Job {
    Submit {
        slug: String,
        item: GroupItem,
        reply: Reply,
    },
    Run(RunJob),
    /// Drop the instance (which releases the lock) and end the thread, then answer.
    Stop(Sender<()>),
}

/// Why the writer stopped, once it has: the full text every later request is
/// refused with. Set before any request is answered with it.
#[derive(Default)]
struct Shared {
    stopped: OnceLock<String>,
}

impl Shared {
    fn stop(&self, why: &str) {
        let _ = self.stopped.set(format!("the writer has stopped after an error: {why}"));
    }

    fn refusal(&self) -> Option<Error> {
        self.stopped.get().map(|s| Error::Environment(s.clone()))
    }

    /// The refusal for a request whose channel closed: the thread is gone,
    /// for a reason it recorded or by a panic it could not.
    fn gone(&self) -> Error {
        self.stop("the writer thread ended");
        self.refusal().expect("just stopped")
    }
}

/// Sets the stopped state if the writer thread unwinds.
struct PanicGuard(Arc<Shared>);

impl Drop for PanicGuard {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.stop("the writer thread panicked");
        }
    }
}

/// Cloneable, Send + Sync handle to the one thread that owns the Instance.
#[derive(Clone)]
pub struct Writer {
    jobs: Sender<Job>,
    shared: Arc<Shared>,
}

impl Writer {
    /// Moves `instance` (opened with `Instance::open`) to a new thread named "fotela-writer".
    ///
    /// The thread ends, and the instance is dropped (releasing the directory
    /// lock), once the last clone of the handle is dropped or the writer stops.
    pub fn start(instance: Instance) -> Writer {
        let (jobs, rx) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let thread_shared = shared.clone();
        std::thread::Builder::new()
            .name("fotela-writer".into())
            .spawn(move || {
                let _guard = PanicGuard(thread_shared.clone());
                fotela_store::s3::forbid_on_this_thread();
                serve(instance, rx, &thread_shared);
            })
            .expect("start the writer thread");
        Writer { jobs, shared }
    }

    /// Record one operation; blocks until it is flushed and applied.
    /// Err(Error::Rejected(_)): this operation was refused, nothing recorded for it; the writer carries on.
    /// Err(Error::Environment(_)) with the text "the writer has stopped": the writer
    /// stopped after a failure of the journal or the index (module docs).
    pub fn submit(&self, slug: &str, op: Op, op_id: Option<&str>, actor: &str) -> Result<Submitted> {
        if let Some(e) = self.shared.refusal() {
            return Err(e);
        }
        let (reply, answer) = mpsc::channel();
        let job = Job::Submit {
            slug: slug.to_owned(),
            item: GroupItem {
                op,
                op_id: op_id.map(str::to_owned),
                actor: actor.to_owned(),
            },
            reply,
        };
        self.send(job, answer)
    }

    /// Run `f` on the writer thread, in order with the submissions; blocks for its result.
    ///
    /// An error from `f` that is not a refusal ([`Error::is_refusal`]) stops the writer; this
    /// call still gets the original error. `f` must not call back into the
    /// writer: it would wait for itself.
    pub fn run<T: Send + 'static>(&self, f: impl FnOnce(&Instance) -> Result<T> + Send + 'static) -> Result<T> {
        self.run_mut(move |inst| f(inst))
    }

    /// As [`Writer::run`], with the instance to change: for what only the
    /// owner may do, such as creating a library ([`Instance::create_library`]).
    /// The thread owns the instance, so this is a second door, not a lock.
    pub fn run_mut<T: Send + 'static>(&self, f: impl FnOnce(&mut Instance) -> Result<T> + Send + 'static) -> Result<T> {
        if let Some(e) = self.shared.refusal() {
            return Err(e);
        }
        let (reply, answer) = mpsc::channel();
        let shared = self.shared.clone();
        let job = Job::Run(Box::new(move |inst: &mut Instance| {
            let result = f(inst);
            if let Err(e) = &result
                && !e.is_refusal()
            {
                shared.stop(&e.to_string());
            }
            let _ = reply.send(result);
        }));
        self.send(job, answer)
    }

    /// Stop the writer once what is already queued is done: the thread drops
    /// the instance, releasing the lock (in lease mode, writing the release
    /// after the last write), and ends. Returns when it has; at once if the
    /// thread is gone already. Later requests are refused.
    pub fn shutdown(&self) {
        let (reply, done) = mpsc::channel();
        if self.jobs.send(Job::Stop(reply)).is_ok() {
            let _ = done.recv();
        }
    }

    /// True once the writer has stopped because of a failure.
    pub fn stopped(&self) -> bool {
        self.shared.stopped.get().is_some()
    }

    fn send<T>(&self, job: Job, answer: Receiver<Result<T>>) -> Result<T> {
        if self.jobs.send(job).is_err() {
            return Err(self.shared.gone());
        }
        answer.recv().unwrap_or_else(|_| Err(self.shared.gone()))
    }
}

/// The writer thread's loop: one job, or one group of submissions, at a time.
fn serve(mut instance: Instance, rx: Receiver<Job>, shared: &Shared) {
    let fence = instance.fence();
    let mut kept: Option<RunJob> = None;
    loop {
        let job = match kept.take() {
            Some(f) => Job::Run(f),
            None => match rx.recv() {
                Ok(job) => job,
                // Every handle is gone.
                Err(_) => return,
            },
        };
        // A lost lease, or a signal that stops the process: no job runs any
        // more. The store would refuse its writes anyway; this refuses its reads.
        if let Err(e) = fence.check() {
            shared.stop(&e.to_string());
        }
        if shared.stopped.get().is_some() {
            drop(instance);
            if let Job::Stop(reply) = job {
                let _ = reply.send(());
            }
            return;
        }
        let mut group = Vec::new();
        match job {
            Job::Stop(reply) => {
                drop(instance);
                let _ = reply.send(());
                return;
            }
            Job::Run(f) => f(&mut instance),
            Job::Submit { slug, item, reply } => {
                group.push((slug, item, reply));
                // Only what is already waiting: no timer, no sleeping.
                while group.len() < MAX_GROUP {
                    match rx.try_recv() {
                        Ok(Job::Submit { slug, item, reply }) => group.push((slug, item, reply)),
                        Ok(Job::Run(f)) => {
                            kept = Some(f);
                            break;
                        }
                        Ok(Job::Stop(reply)) => {
                            // Record what came before it, then stop.
                            record(&instance, group, shared);
                            drop(instance);
                            let _ = reply.send(());
                            return;
                        }
                        Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
                    }
                }
                record(&instance, group, shared);
            }
        }
        if shared.stopped.get().is_some() {
            // The lock goes first, so that a caller who learns of the stop
            // finds the directory free. Then the requests still queued, and
            // the kept closure, are dropped with their answer channels: their
            // callers read the stopped state.
            drop(instance);
            return;
        }
    }
}

/// Record one group: one `submit_group` per library, libraries in order of
/// first appearance, each answered as soon as its call returns.
fn record(instance: &Instance, group: Vec<(String, GroupItem, Reply)>, shared: &Shared) {
    let mut libraries: Vec<(String, Vec<GroupItem>, Vec<Reply>)> = Vec::new();
    for (slug, item, reply) in group {
        match libraries.iter_mut().find(|(s, _, _)| *s == slug) {
            Some((_, items, replies)) => {
                items.push(item);
                replies.push(reply);
            }
            None => libraries.push((slug, vec![item], vec![reply])),
        }
    }
    for (slug, items, replies) in libraries {
        if let Some(e) = shared.stopped.get() {
            for reply in replies {
                let _ = reply.send(Err(Error::Environment(e.clone())));
            }
            continue;
        }
        match instance.submit_group(&slug, items) {
            Ok(results) => {
                debug_assert_eq!(results.len(), replies.len(), "one result per item");
                for (reply, result) in replies.into_iter().zip(results) {
                    let _ = reply.send(result.map_err(Error::Rejected));
                }
            }
            Err(Error::Rejected(m)) => {
                for reply in replies {
                    let _ = reply.send(Err(Error::Rejected(m.clone())));
                }
            }
            Err(Error::LookOnly) => {
                for reply in replies {
                    let _ = reply.send(Err(Error::LookOnly));
                }
            }
            Err(e) => {
                shared.stop(&e.to_string());
                let text = shared.stopped.get().expect("just stopped");
                for reply in replies {
                    let _ = reply.send(Err(Error::Environment(text.clone())));
                }
            }
        }
    }
}
