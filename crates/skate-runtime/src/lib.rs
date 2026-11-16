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

mod listen;
mod pool;

use std::sync::Arc;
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
    /// A response the server writes itself, rather than one `main`
    /// returned: it carries `X-Content-Type-Options: nosniff`, as the
    /// seed response `main` is given does.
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
/// one program from start to end.
pub struct Current(ArcSwap<Box<dyn Handler>>);

impl Current {
    pub fn new(handler: Box<dyn Handler>) -> Arc<Current> {
        Arc::new(Current(ArcSwap::from_pointee(handler)))
    }

    /// Requests started from now on run on `handler`.
    pub fn replace(&self, handler: Box<dyn Handler>) {
        self.0.store(Arc::new(handler));
    }

    fn get(&self) -> Arc<Box<dyn Handler>> {
        self.0.load_full()
    }
}
