//! The web runtime: serves HTTP and runs each request on a worker thread.
//!
//! The I/O threads (tokio and hyper; half as many as the workers, and
//! at least two) own every socket: they parse requests, read each body
//! in full, handle keep-alive and slow clients, and write responses. A
//! pool of OS threads owns the work: each takes a fully read request
//! from one bounded queue and gives it to the [`Handler`] (which runs it
//! on a VM). Nothing of a request's values crosses threads but the
//! request and the response themselves.
//!
//! When the queue is full a request gets 503 at once; one that waited
//! longer than the queue's `wait` gets 503 without running; one whose
//! client went away is skipped.
//!
//! The same queue carries [`Task`]s: runs the program asked for that
//! aren't a request's, such as a timer falling due. Each is pinned to the
//! handler (the program's version) that will run it, whatever is current
//! when a worker takes it.

mod listen;
mod pool;

use std::any::Any;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use arc_swap::ArcSwap;

pub use listen::{Bound, Listening, ServeError, bind, serve, serve_on};

/// A request, read in full.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    /// The path and the query string, as sent: `/users?page=2`.
    pub target: String,
    pub headers: Vec<(String, String)>,
    /// The body as it arrived; `message.text()` reads it as text.
    pub body: Vec<u8>,
    /// Made when the request arrives, and written on every log entry
    /// the request makes.
    pub reference: skate_log::Reference,
    /// When it arrived, before its body was read: how long a request
    /// took is measured from here.
    pub arrived: std::time::Instant,
}

impl Request {
    /// The request as its log entries name it: the method and the path
    /// as it arrived, without the query string, which often holds tokens
    /// and email addresses: `GET /entries`.
    pub fn line(&self) -> String {
        let path = self.target.split('?').next().unwrap_or_default();
        format!("{} {path}", self.method)
    }
}

/// A response to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// Shared, not copied, where it can be: a program's embedded file.
    pub body: bytes::Bytes,
}

impl Response {
    /// A response the server writes itself, rather than one the app's
    /// `onRequest` returned: it carries `X-Content-Type-Options:
    /// nosniff`, as the seed response `onRequest` is given does.
    pub fn own(status: u16, content_type: &str, body: Vec<u8>) -> Response {
        Response {
            status,
            headers: vec![
                ("content-type".to_string(), content_type.to_string()),
                ("x-content-type-options".to_string(), "nosniff".to_string()),
            ],
            body: body.into(),
        }
    }

    /// A plain-text response the server writes itself.
    pub fn text(status: u16, body: impl Into<String>) -> Response {
        Response::own(
            status,
            "text/plain; charset=utf-8",
            body.into().into_bytes(),
        )
    }
}

/// Runs requests. `handle` is called on a worker thread, once per
/// request; it may take as long as the request's limits allow, and may
/// keep running after it replies.
pub trait Handler: Send + Sync + 'static {
    fn handle(&self, request: Request, reply: Reply);

    /// Called on each worker thread once this handler has replaced
    /// another, between that thread's requests: the thread lets go of
    /// what it keeps for the old handler, which an idle worker would
    /// otherwise hold until its next request.
    fn settle(&self) {}

    /// Runs a [`Task`]'s work, on a worker thread: what the handler put
    /// in it when it was made, such as a timer that fell due.
    fn run(&self, work: Box<dyn Any + Send>) {
        let _ = work;
    }
}

/// A run the program asked for that isn't a request's: a timer falling
/// due (and later a channel's message). It waits in the requests' queue
/// and runs on a worker, on the handler it holds, so it runs on the
/// version that asked for it, which isn't let go of before it has.
pub struct Task {
    handler: Arc<Box<dyn Handler>>,
    work: Box<dyn Any + Send>,
}

impl Task {
    pub fn new(handler: Arc<Box<dyn Handler>>, work: Box<dyn Any + Send>) -> Task {
        Task { handler, work }
    }

    /// The work, back from a task that couldn't be queued.
    pub fn into_work(self) -> Box<dyn Any + Send> {
        self.work
    }

    pub(crate) fn run(self) {
        self.handler.run(self.work);
    }
}

/// Where a request's response goes: to the client at once. A request
/// whose `Reply` is dropped unused gets 500.
pub struct Reply(Option<tokio::sync::oneshot::Sender<Response>>);

impl Reply {
    pub(crate) fn new(sender: tokio::sync::oneshot::Sender<Response>) -> Reply {
        Reply(Some(sender))
    }

    /// Sends the response; only the first one counts.
    pub fn send(&mut self, response: Response) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(response);
        }
    }

    /// Whether a response was sent.
    pub fn sent(&self) -> bool {
        self.0.is_none()
    }
}

/// What the runtime needs from `skate.toml`, and the handler.
pub struct Settings {
    pub server: skate_config::ServerSettings,
    /// The request time limit: a handler running longer than this plus
    /// [`GRACE`] is given up on (500), and its worker replaced.
    pub time: Duration,
    /// The largest body accepted (413 above it).
    pub body: u64,
    /// Where the server's own lines go, beside the app's.
    pub log: Arc<skate_log::Log>,
}

/// How long past its time limit a request may run (in a native that
/// doesn't return) before its worker is replaced.
pub const GRACE: Duration = Duration::from_secs(5);

/// The handler requests run on, replaceable while serving: a worker
/// takes the current one when it starts a request, so a request runs on
/// one program from start to end, and the old handler is dropped once
/// the last request running on it has ended.
pub struct Current {
    handler: ArcSwap<Box<dyn Handler>>,
    /// Each worker's bell, rung when the handler is replaced so that an
    /// idle worker [`settle`](Handler::settle)s at once.
    bells: Mutex<Vec<crossbeam_channel::Sender<()>>>,
    /// Where tasks go: the pool once it's started, and until then a list
    /// it takes them from as it starts.
    tasks: Mutex<Tasks>,
}

#[derive(Default)]
struct Tasks {
    pool: Option<Weak<pool::Pool>>,
    early: Vec<Task>,
}

impl Current {
    pub fn new(handler: Box<dyn Handler>) -> Arc<Current> {
        Arc::new(Current {
            handler: ArcSwap::from_pointee(handler),
            bells: Mutex::new(Vec::new()),
            tasks: Mutex::new(Tasks::default()),
        })
    }

    /// The handler requests start on now, for a task that must run on
    /// it, and for a host that keeps track of its versions.
    pub fn handler(&self) -> Arc<Box<dyn Handler>> {
        self.get()
    }

    /// Queues a task beside the requests. One made before the server
    /// has started waits until it has; one the queue can't take (it's
    /// full, or the server is stopping) is given back.
    pub fn submit(&self, task: Task) -> Result<(), Task> {
        let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
        match &tasks.pool {
            None => {
                tasks.early.push(task);
                Ok(())
            }
            Some(pool) => match pool.upgrade() {
                Some(pool) => {
                    drop(tasks);
                    pool.submit_task(task)
                }
                None => Err(task),
            },
        }
    }

    /// The pool has started: tasks go to it from now on, the early ones
    /// first.
    fn attach(&self, pool: &Arc<pool::Pool>) {
        let early = {
            let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
            tasks.pool = Some(Arc::downgrade(pool));
            std::mem::take(&mut tasks.early)
        };
        for task in early {
            // One the queue can't take is dropped, and its work says
            // what that means: a timer's is armed again.
            let _ = pool.submit_task(task);
        }
    }

    /// Requests started from now on run on `handler`, and every worker
    /// settles on it between its requests. Returns the handler it
    /// replaced, which goes once the caller and every request still
    /// running on it have let go of it.
    pub fn replace(&self, handler: Box<dyn Handler>) -> Arc<Box<dyn Handler>> {
        let old = self.handler.swap(Arc::new(handler));
        let mut bells = self.bells.lock().unwrap_or_else(|e| e.into_inner());
        // A worker that has stopped has dropped its end: forgotten here.
        bells.retain(|bell| {
            !matches!(
                bell.try_send(()),
                Err(crossbeam_channel::TrySendError::Disconnected(()))
            )
        });
        old
    }

    fn get(&self) -> Arc<Box<dyn Handler>> {
        self.handler.load_full()
    }

    /// A worker's bell: it rings once for any number of replacements
    /// since the worker last heard it.
    fn bell(&self) -> crossbeam_channel::Receiver<()> {
        let (ring, bell) = crossbeam_channel::bounded(1);
        self.bells
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(ring);
        bell
    }
}
