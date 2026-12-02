//! The I/O side: listens on TCP or a Unix socket, reads each request in
//! full, queues it for the pool and writes the reply, or holds the
//! connection when the reply says to.

use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{BodyExt, Either, Full, LengthLimitError, Limited};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use skate_config::Address;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, UnixListener};
use tokio::sync::oneshot;

use crate::event_stream::{self, Feed};
use crate::pool::{Job, Pool, busy};
use crate::websocket::{self, Accepted, Refusal};
use skate_hub::{Hub, Kind, Refused};
use skate_log::{Entry, Level, Reference};

use crate::{Answer, Current, GRACE, Handler, Hold, Peer, Request, Response, Settings};

/// How long a client may take to send a request's headers.
const HEADERS: Duration = Duration::from_secs(10);

/// Where the server is listening.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bound {
    Tcp(SocketAddr),
    Unix(PathBuf),
}

impl std::fmt::Display for Bound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Bound::Tcp(address) => write!(f, "http://{address}"),
            Bound::Unix(path) => write!(f, "unix:{}", path.display()),
        }
    }
}

#[derive(Debug)]
pub enum ServeError {
    /// The address couldn't be listened on.
    Listen(String),
    /// Another program is listening on the address.
    InUse(String),
    /// The runtime's threads couldn't start.
    Start(std::io::Error),
}

impl std::fmt::Display for ServeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServeError::Listen(message) | ServeError::InUse(message) => write!(f, "{message}"),
            ServeError::Start(error) => write!(f, "the server's threads couldn't start: {error}"),
        }
    }
}

/// The I/O threads for a pool of up to `workers`: half as many, and at
/// least two. Writing a large body can keep two busy while the workers
/// wait for them (a 150 KB file with 8 workers was served 7% faster with
/// 4); as many as the workers took cores the workers needed.
fn io_threads(workers: usize) -> usize {
    (workers / 2).max(2)
}

enum Listener {
    Tcp(TcpListener),
    Unix(UnixListener),
}

/// A socket bound, before any of the server's threads start, so an
/// address in use is found before any of the program runs. A daemon
/// binds in the process that was started, so a busy address is reported
/// there, and serves in the one it forks, which can only be forked
/// safely while it has a single thread.
///
/// It listens only in [`serve_on`], once the server's signal handlers
/// are in place: until then a connection is refused, so nothing that
/// waits for the server to accept one can signal it while a signal's
/// default action would still kill it.
#[derive(Debug)]
pub struct Listening {
    socket: socket2::Socket,
    bound: Bound,
}

impl Listening {
    /// Where it listens, once it does: with the port chosen, for an
    /// address with port 0.
    pub fn bound(&self) -> &Bound {
        &self.bound
    }

    /// Lets the address go without serving, removing a Unix socket's file:
    /// for a server that stops before it starts. A copy dropped in
    /// another process (a daemon's parent) leaves the file alone.
    pub fn close(self) {
        if let Bound::Unix(path) = &self.bound {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Binds `address` without starting a thread, to listen on in
/// [`serve_on`].
pub fn bind(address: &Address) -> Result<Listening, ServeError> {
    match address {
        Address::Tcp(written) => {
            let refused = |error: std::io::Error| {
                let message = format!("couldn't listen on {written}: {error}");
                if error.kind() == std::io::ErrorKind::AddrInUse {
                    ServeError::InUse(message)
                } else {
                    ServeError::Listen(message)
                }
            };
            // A literal address is bound as written: looking a name up
            // may start threads (macOS asks a system service), and a
            // daemon forks after binding.
            let addresses: Vec<SocketAddr> = match written.parse::<SocketAddr>() {
                Ok(address) => vec![address],
                Err(_) => std::net::ToSocketAddrs::to_socket_addrs(written.as_str())
                    .map_err(refused)?
                    .collect(),
            };
            let mut last = None;
            for address in addresses {
                match tcp(address) {
                    Ok(socket) => {
                        let bound = socket
                            .local_addr()
                            .map_err(refused)?
                            .as_socket()
                            .unwrap_or(address);
                        return Ok(Listening {
                            socket,
                            bound: Bound::Tcp(bound),
                        });
                    }
                    Err(error) => last = Some(error),
                }
            }
            Err(refused(last.unwrap_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "the name has no address")
            })))
        }
        Address::Unix(path) => {
            // Made absolute while the current directory is the one it was
            // written for: a daemon changes directory before it removes
            // the file on its way out.
            let path = &std::path::absolute(path).unwrap_or_else(|_| path.clone());
            remove_stale_socket(path)?;
            let socket = unix(path).map_err(|error| {
                ServeError::Listen(format!(
                    "couldn't listen on unix:{}: {error}",
                    path.display()
                ))
            })?;
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660));
            Ok(Listening {
                socket,
                bound: Bound::Unix(path.clone()),
            })
        }
    }
}

/// A TCP socket made as tokio's own `bind` makes one, but not yet
/// listening: the address can be bound again at once after a restart.
fn tcp(address: SocketAddr) -> std::io::Result<socket2::Socket> {
    let socket = socket2::Socket::new(
        socket2::Domain::for_address(address),
        socket2::Type::STREAM,
        None,
    )?;
    socket.set_reuse_address(true)?;
    socket.bind(&address.into())?;
    Ok(socket)
}

/// A Unix socket at `path`, not yet listening.
fn unix(path: &Path) -> std::io::Result<socket2::Socket> {
    let socket = socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None)?;
    socket.bind(&socket2::SockAddr::unix(path)?)?;
    Ok(socket)
}

/// Connections waiting to be accepted, at most.
const BACKLOG: i32 = 1024;

/// Serves until the future `shutdown` makes completes, then stops: no
/// new connections, running and waiting requests finish (up to the
/// shutdown timeout), the socket file is removed. `shutdown` is called
/// inside the runtime before the socket listens, so a signal handler it
/// installs is in place before any connection is accepted. `ready` is
/// told where the server listens once it does. Blocks the calling
/// thread.
pub fn serve<F>(
    settings: Settings,
    current: Arc<Current>,
    shutdown: impl FnOnce() -> F,
    ready: impl FnOnce(&Bound),
) -> Result<(), ServeError>
where
    F: Future<Output = ()> + Send + 'static,
{
    let listening = bind(&settings.server.address)?;
    serve_on(listening, settings, current, shutdown, ready)
}

/// [`serve`] on a socket [`bind`] made: the server's threads start here.
pub fn serve_on<F>(
    listening: Listening,
    settings: Settings,
    current: Arc<Current>,
    shutdown: impl FnOnce() -> F,
    ready: impl FnOnce(&Bound),
) -> Result<(), ServeError>
where
    F: Future<Output = ()> + Send + 'static,
{
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(io_threads(settings.server.workers.maximum()))
        .thread_name("skate-io")
        .enable_all()
        .build()
        .map_err(ServeError::Start)?;
    let pool = Pool::start(
        &settings.server,
        Arc::clone(&current),
        Arc::clone(&settings.log),
    )
    .map_err(ServeError::Start)?;
    let settings = Arc::new(settings);
    let Listening { socket, bound } = listening;
    let (listener, shutdown) = {
        let _entered = runtime.enter();
        let failed = |error: std::io::Error| {
            let message = format!("couldn't listen on {bound}: {error}");
            if error.kind() == std::io::ErrorKind::AddrInUse {
                ServeError::InUse(message)
            } else {
                ServeError::Listen(message)
            }
        };
        // The signal handlers first: once the socket listens, anything
        // that waits for a connection to be accepted may signal at once.
        let shutdown = shutdown();
        socket.listen(BACKLOG).map_err(failed)?;
        socket.set_nonblocking(true).map_err(failed)?;
        let listener = match &bound {
            Bound::Tcp(_) => Listener::Tcp(TcpListener::from_std(socket.into()).map_err(failed)?),
            Bound::Unix(_) => {
                Listener::Unix(UnixListener::from_std(socket.into()).map_err(failed)?)
            }
        };
        (listener, shutdown)
    };
    // Before `ready`, so what it starts finds the connections there.
    let hub = Arc::new(Hub::new(
        settings.websockets.maximum,
        settings.event_streams.maximum,
    ));
    current.attach_hub(&hub, runtime.handle().clone(), &settings);
    ready(&bound);

    let timeout = settings.server.shutdown_timeout;
    let log = Arc::clone(&settings.log);
    let server = Arc::new(Server {
        pool: Arc::clone(&pool),
        settings,
        hub,
    });
    let deadline = runtime.block_on(accept(listener, server, shutdown));
    let deadline = deadline.unwrap_or_else(|| Instant::now() + timeout);
    if !pool.shutdown(deadline) {
        log.line(
            Level::Warning,
            "stopping with requests still running (shutdown_timeout passed)",
        );
    }
    if let Bound::Unix(path) = &bound {
        let _ = std::fs::remove_file(path);
    }
    runtime.shutdown_timeout(Duration::from_millis(100));
    Ok(())
}

/// A socket file left by a server that stopped without removing it is
/// removed; one a running server answers on is in use.
fn remove_stale_socket(path: &Path) -> Result<(), ServeError> {
    if !path.exists() {
        return Ok(());
    }
    if std::os::unix::net::UnixStream::connect(path).is_ok() {
        return Err(ServeError::InUse(format!(
            "unix:{} is in use by another server",
            path.display()
        )));
    }
    std::fs::remove_file(path).map_err(|error| {
        ServeError::Listen(format!(
            "couldn't remove the old socket {}: {error}",
            path.display()
        ))
    })
}

/// What every connection's task needs.
struct Server {
    pool: Arc<Pool>,
    settings: Arc<Settings>,
    /// The connections held open.
    hub: Arc<Hub>,
}

/// Accepts connections until `shutdown`, then lets them finish: an HTTP
/// connection its request in flight, a WebSocket its closing handshake,
/// sent 1001 (decisions: *WebSockets and pub/sub*, 18). Returns the
/// deadline for the workers.
async fn accept(
    listener: Listener,
    server: Arc<Server>,
    shutdown: impl Future<Output = ()>,
) -> Option<Instant> {
    let open = Open::new();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            accepted = accept_one(&listener) => match accepted {
                Ok((Stream::Tcp(stream), peer)) => connection(stream, peer, &open, &server),
                Ok((Stream::Unix(stream), peer)) => connection(stream, peer, &open, &server),
                Err(error) => {
                    server
                        .settings
                        .log
                        .line(Level::Warning, &format!("couldn't accept a connection: {error}"));
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            },
        }
    }
    drop(listener);
    let timeout = server.settings.server.shutdown_timeout;
    let deadline = Instant::now() + timeout;
    open.stop();
    server.hub.close_all(1001, "");
    let drained = async {
        tokio::join!(open.drained(), server.hub.emptied());
    };
    if tokio::time::timeout(timeout, drained).await.is_err() {
        server.settings.log.line(
            Level::Warning,
            &format!(
                "closing {} still open after shutdown_timeout",
                count(open.count() + server.hub.count(), "connection")
            ),
        );
    }
    Some(deadline)
}

/// `1 connection`, `12 connections`.
fn count(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// The HTTP connections open, which shutdown asks to finish their
/// request in flight and close. hyper-util's graceful shutdown would do
/// this, but it can't watch a connection that may be upgraded, and it
/// forgets one once it is: the server keeps its own count.
struct Open {
    stopping: tokio::sync::watch::Sender<bool>,
    /// One per connection open: the strong count, less this one.
    open: Arc<()>,
    /// Rung as each connection ends.
    ended: Arc<tokio::sync::Notify>,
}

/// Held by a connection while it's open.
struct Guard {
    _open: Arc<()>,
    ended: Arc<tokio::sync::Notify>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.ended.notify_waiters();
    }
}

impl Open {
    fn new() -> Open {
        Open {
            stopping: tokio::sync::watch::channel(false).0,
            open: Arc::new(()),
            ended: Arc::new(tokio::sync::Notify::new()),
        }
    }

    fn guard(&self) -> (Guard, tokio::sync::watch::Receiver<bool>) {
        let guard = Guard {
            _open: Arc::clone(&self.open),
            ended: Arc::clone(&self.ended),
        };
        (guard, self.stopping.subscribe())
    }

    fn count(&self) -> usize {
        Arc::strong_count(&self.open) - 1
    }

    /// Asks every connection to close once its request in flight is
    /// answered.
    fn stop(&self) {
        self.stopping.send_replace(true);
    }

    /// Completes once every connection has closed.
    async fn drained(&self) {
        loop {
            let ended = self.ended.notified();
            tokio::pin!(ended);
            // Registered before counting, so an end between the two
            // isn't missed.
            ended.as_mut().enable();
            if self.count() == 0 {
                return;
            }
            ended.await;
        }
    }
}

enum Stream {
    Tcp(tokio::net::TcpStream),
    Unix(tokio::net::UnixStream),
}

/// The next connection, with what connected: a TCP peer's address,
/// unmapped, or the Unix socket, which has none.
async fn accept_one(listener: &Listener) -> std::io::Result<(Stream, Peer)> {
    match listener {
        Listener::Tcp(tcp) => tcp
            .accept()
            .await
            .map(|(stream, peer)| (Stream::Tcp(stream), Peer::tcp(peer.ip()))),
        Listener::Unix(unix) => unix
            .accept()
            .await
            .map(|(stream, _)| (Stream::Unix(stream), Peer::Unix)),
    }
}

fn connection<S>(stream: S, peer: Peer, open: &Open, server: &Arc<Server>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let server = Arc::clone(server);
    let log = Arc::clone(&server.settings.log);
    // Rung by an event stream whose client has stopped reading: hyper
    // owns the socket, and only dropping the connection closes it.
    let abort = Arc::new(tokio::sync::Notify::new());
    let aborting = Arc::clone(&abort);
    // What the client has sent, and how much of it had arrived when the
    // last request was answered: equal when a header timeout ends a
    // connection, nothing of a next request ever came.
    let stream = Counted {
        inner: stream,
        read: Arc::new(AtomicU64::new(0)),
    };
    let read = Arc::clone(&stream.read);
    let answered = Arc::new(AtomicU64::new(0));
    let (reading, answering) = (Arc::clone(&read), Arc::clone(&answered));
    let service = service_fn(move |request| {
        let server = Arc::clone(&server);
        let abort = Arc::clone(&aborting);
        let (read, answered) = (Arc::clone(&reading), Arc::clone(&answering));
        async move {
            let response = respond(request, peer, server, abort).await;
            answered.store(read.load(Ordering::Relaxed), Ordering::Relaxed);
            Ok::<_, Infallible>(response)
        }
    });
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADERS)
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades();
    let (guard, mut stopping) = open.guard();
    tokio::spawn(async move {
        let _guard = guard;
        tokio::pin!(connection);
        // `None` when an event stream gave up on its client: the
        // connection is dropped, closing the socket.
        let ended = tokio::select! {
            ended = connection.as_mut() => Some(ended),
            () = abort.notified() => None,
            _ = async { stopping.wait_for(|stopping| *stopping).await.map(|_| ()) } => {
                connection.as_mut().graceful_shutdown();
                tokio::select! {
                    ended = connection.as_mut() => Some(ended),
                    () = abort.notified() => None,
                }
            }
        };
        // A connection a browser opened ahead of need, or kept open after
        // its last request, sent nothing more: closing it isn't a refusal.
        let unused = read.load(Ordering::Relaxed) == answered.load(Ordering::Relaxed);
        if let Some(Err(error)) = ended
            && !(unused && error.is_timeout())
            && let Some((level, message)) = rejection(&error)
        {
            log.write(&Entry::new(level, &message).reference(&Reference::new()));
        }
    });
}

/// A connection's stream, counting the bytes read from it.
struct Counted<S> {
    inner: S,
    read: Arc<AtomicU64>,
}

impl<S: AsyncRead + Unpin> AsyncRead for Counted<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buffer.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(context, buffer);
        let added = buffer.filled().len() - before;
        self.read.fetch_add(added as u64, Ordering::Relaxed);
        polled
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Counted<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(context, bytes)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(context)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(context)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffers: &[std::io::IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(context, buffers)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }
}

/// What to log for a connection hyper ended itself, before any request
/// reached `respond`: a request it couldn't read (answered 400, 414 or
/// 431 by hyper, which says so in its error), or headers that didn't
/// arrive in time (the connection closed with no answer). `None` for the
/// rest, a client going away: that isn't the server refusing anything,
/// and every closed browser tab would be a warning.
fn rejection(error: &hyper::Error) -> Option<(Level, String)> {
    if error.is_timeout() {
        return Some((
            Level::Warning,
            format!(
                "a connection's request headers took longer than {} to arrive, so it was closed without an answer",
                skate_config::show_duration(HEADERS)
            ),
        ));
    }
    if !error.is_parse() {
        return None;
    }
    // hyper's own description is the only thing that tells its parse
    // errors apart; it answers each as `on_error` in its h1 role does.
    let reason = error.to_string();
    let status = if reason.contains("URI too long") {
        "answered 414"
    } else if reason.contains("message head is too large") {
        "answered 431"
    } else if reason.contains("HTTP2 preface") {
        "closed without an answer"
    } else {
        "answered 400"
    };
    Some((
        Level::Warning,
        format!("a request the server couldn't read was {status}: {reason}"),
    ))
}

/// The line for a request the server answered itself, before `onRequest`:
/// `POST /upload 413 12ms: the body is over limits.body (8MB)`, at
/// `warning` for a client's request it refused and `error` for 503, the
/// server being too busy. Always written: the app never saw the request,
/// so nothing else can say it happened.
fn refused(
    settings: &Settings,
    line: &str,
    reference: &Reference,
    arrived: Instant,
    status: u16,
    reason: &str,
) {
    let level = if status >= 500 {
        Level::Error
    } else {
        Level::Warning
    };
    let message = format!(
        "{line} {status} {}ms: {reason}",
        arrived.elapsed().as_millis()
    );
    settings
        .log
        .write(&Entry::new(level, &message).reference(reference));
}

async fn respond(
    mut request: hyper::Request<Incoming>,
    peer: Peer,
    server: Arc<Server>,
    abort: Arc<tokio::sync::Notify>,
) -> hyper::Response<Body> {
    let (pool, settings) = (&server.pool, &server.settings);
    let arrived = Instant::now();
    // Made now, so a request refused before `onRequest` has one in its line.
    let reference = Reference::new();
    // Taken before the request is, for a response that holds it.
    let upgrade = hyper::upgrade::on(&mut request);
    let (parts, body) = request.into_parts();
    let line = format!("{} {}", parts.method, parts.uri.path());
    let limit = usize::try_from(settings.body).unwrap_or(usize::MAX);
    let read = tokio::time::timeout(settings.time, Limited::new(body, limit).collect()).await;
    let body = match read {
        Err(_) => {
            let reason = format!(
                "the body took longer than limits.time ({}) to arrive",
                skate_config::show_duration(settings.time)
            );
            refused(settings, &line, &reference, arrived, 408, &reason);
            return reply(Response::text(
                408,
                "Request Timeout: the body took too long to arrive\n",
            ));
        }
        Ok(Err(error)) if error.downcast_ref::<LengthLimitError>().is_some() => {
            let reason = format!(
                "the body is over limits.body ({})",
                skate_config::show_size(settings.body)
            );
            refused(settings, &line, &reference, arrived, 413, &reason);
            return reply(Response::text(413, "Content Too Large\n"));
        }
        Ok(Err(error)) => {
            let reason = format!("the body couldn't be read: {error}");
            refused(settings, &line, &reference, arrived, 400, &reason);
            return reply(Response::text(
                400,
                "Bad Request: the body couldn't be read\n",
            ));
        }
        Ok(Ok(collected)) => collected.to_bytes(),
    };
    // A body is bytes: `message.text()` reads it as text and says so
    // when it isn't UTF-8, so the server no longer refuses one.
    let body = body.to_vec();
    let request = Request {
        method: parts.method.to_string(),
        target: parts
            .uri
            .path_and_query()
            .map_or_else(|| parts.uri.path().to_string(), |p| p.to_string()),
        headers: parts
            .headers
            .iter()
            .map(|(name, value)| {
                (
                    name.to_string(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                )
            })
            .collect(),
        body,
        peer,
        reference,
        arrived,
    };
    // Kept for the line about a request that never answers: the request
    // itself goes to the worker.
    let (line, reference) = (request.line(), request.reference.clone());
    let handshake = websocket::handshake(&request.method, &request.headers);
    let (sender, receiver) = oneshot::channel();
    let abandoned = Arc::new(AtomicBool::new(false));
    let job = Job {
        request,
        queued: Instant::now(),
        reply: sender,
        abandoned: Arc::clone(&abandoned),
    };
    if !pool.submit(job) {
        let reason = format!(
            "the queue is full (server.queue.capacity {})",
            settings.server.queue.capacity
        );
        refused(settings, &line, &reference, arrived, 503, &reason);
        return reply(busy());
    }
    let patience = settings.server.queue.wait + settings.time + GRACE;
    match tokio::time::timeout(patience, receiver).await {
        Ok(Ok(Answer {
            mut response,
            handler,
        })) => match (response.hold.take(), handler) {
            (Some(hold), Some(handler)) => {
                let asked = Asked {
                    line,
                    reference,
                    arrived,
                    handshake,
                };
                match hold.kind {
                    Kind::WebSocket => {
                        accept_websocket(asked, response, hold, handler, upgrade, &server)
                    }
                    Kind::EventStream => {
                        accept_event_stream(asked, response, hold, handler, &server, abort)
                    }
                }
            }
            _ => reply_to(response, settings, &line, &reference, arrived),
        },
        Ok(Err(_)) => reply(Response::text(500, "Internal Server Error\n")),
        Err(_) => {
            abandoned.store(true, Ordering::SeqCst);
            let message = format!(
                "{line} 500 {}ms: ran past its time limit and didn't stop; replacing its worker",
                arrived.elapsed().as_millis()
            );
            settings
                .log
                .write(&Entry::new(Level::Error, &message).reference(&reference));
            pool.replace_stuck();
            reply(Response::text(500, "Internal Server Error\n"))
        }
    }
}

/// What a handshake request was, for the response that holds it.
struct Asked {
    line: String,
    reference: Reference,
    arrived: Instant,
    handshake: Result<String, Refusal>,
}

/// Holds the connection a handler accepted, if its request is a
/// handshake and there's room, and answers it: 101, 426 for a request
/// that isn't a WebSocket handshake, or 503 when `websockets.maximum`
/// are open (decisions: *WebSockets and pub/sub*, 14).
fn accept_websocket(
    asked: Asked,
    response: Response,
    hold: Hold,
    handler: Arc<Box<dyn Handler>>,
    upgrade: hyper::upgrade::OnUpgrade,
    server: &Arc<Server>,
) -> hyper::Response<Body> {
    let settings = &server.settings;
    let Asked {
        line,
        reference,
        arrived,
        handshake,
    } = asked;
    let key = match handshake {
        Ok(key) => key,
        Err(refusal) => {
            let (response, reason) = websocket::upgrade_required(refusal);
            let reason = format!("not a WebSocket handshake: {reason}");
            refused(settings, &line, &reference, arrived, 426, &reason);
            return reply(response);
        }
    };
    let opened = server.hub.open(
        Kind::WebSocket,
        reference.clone(),
        handler.version(),
        settings.websockets.buffer,
    );
    let (id, outbound) = match opened {
        Ok(opened) => opened,
        Err(why) => {
            let reason = match why {
                Refused::Full => format!(
                    "websockets.maximum ({}) connections are open",
                    settings.websockets.maximum
                ),
                Refused::Stopping => "the server is shutting down".to_string(),
            };
            refused(settings, &line, &reference, arrived, 503, &reason);
            return reply(busy());
        }
    };
    let mut head = Response {
        status: 101,
        headers: response.headers,
        body: Bytes::new(),
        hold: None,
    };
    head.headers.retain(|(name, _)| {
        !matches!(name.as_str(), "content-type" | "upgrade")
            && !skate_hub::headers::SERVER_OWNED.contains(&name.as_str())
    });
    head.headers.extend([
        ("upgrade".to_string(), "websocket".to_string()),
        ("connection".to_string(), "Upgrade".to_string()),
        (
            "sec-websocket-accept".to_string(),
            websocket::accept_key(&key),
        ),
    ]);
    // The handshake's line, as any request's: the connection's last
    // says how it ended.
    if handler.logs_requests() {
        let message = format!("{line} 101 {}ms", arrived.elapsed().as_millis());
        settings
            .log
            .write(&Entry::new(Level::Info, &message).reference(&reference));
    }
    let accepted = Accepted {
        id,
        outbound,
        reference,
        line,
        handler,
        held: hold.held,
    };
    let server = Arc::clone(server);
    tokio::spawn(async move {
        let hub = Arc::clone(&server.hub);
        match upgrade.await {
            Ok(upgraded) => {
                let (pool, settings) = (Arc::clone(&server.pool), Arc::clone(&server.settings));
                websocket::hold(TokioIo::new(upgraded), accepted, pool, settings, hub).await;
            }
            // The client went before the 101 was written.
            Err(_) => hub.remove(id),
        }
    });
    reply(head)
}

/// Holds the event stream a handler answered with, if there's room, and
/// answers with its head and the stream as its body; 503 when
/// `eventStreams.maximum` are open (decisions: *WebSockets and pub/sub*,
/// 14 and 30).
fn accept_event_stream(
    asked: Asked,
    response: Response,
    hold: Hold,
    handler: Arc<Box<dyn Handler>>,
    server: &Arc<Server>,
    abort: Arc<tokio::sync::Notify>,
) -> hyper::Response<Body> {
    let settings = &server.settings;
    let Asked {
        line,
        reference,
        arrived,
        ..
    } = asked;
    let opened = server.hub.open(
        Kind::EventStream,
        reference.clone(),
        handler.version(),
        settings.event_streams.buffer,
    );
    let (id, outbound) = match opened {
        Ok(opened) => opened,
        Err(why) => {
            let reason = match why {
                Refused::Full => format!(
                    "eventStreams.maximum ({}) streams are open",
                    settings.event_streams.maximum
                ),
                Refused::Stopping => "the server is shutting down".to_string(),
            };
            refused(settings, &line, &reference, arrived, 503, &reason);
            return reply(busy());
        }
    };
    let mut headers = response.headers;
    // The stream's own framing, not one the handler wrote.
    headers.retain(|(name, _)| {
        !skate_hub::headers::SERVER_OWNED.contains(&name.as_str())
            && !event_stream::HEADERS
                .iter()
                .any(|(own, _)| name.as_str() == *own)
    });
    headers.extend(
        event_stream::HEADERS
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string())),
    );
    if handler.logs_requests() {
        let message = format!(
            "{line} {} {}ms",
            response.status,
            arrived.elapsed().as_millis()
        );
        settings
            .log
            .write(&Entry::new(Level::Info, &message).reference(&reference));
    }
    let accepted = event_stream::Accepted {
        id,
        outbound,
        reference,
        line,
        handler,
        held: hold.held,
    };
    let feed = event_stream::hold(
        accepted,
        Arc::clone(&server.pool),
        Arc::clone(&server.settings),
        Arc::clone(&server.hub),
        abort,
    );
    let mut builder = hyper::Response::builder().status(response.status);
    for (name, value) in &headers {
        builder = builder.header(name, value);
    }
    // A head that can't be written ends the stream: its task finds the
    // body dropped.
    builder
        .body(Either::Right(feed))
        .unwrap_or_else(|_| reply(Response::text(500, "Internal Server Error\n")))
}

/// A response's body: one written whole, or an event stream's.
type Body = Either<Full<Bytes>, Feed>;

fn reply(response: Response) -> hyper::Response<Body> {
    build(response).unwrap_or_else(|_| internal_error())
}

/// The response a handler answered with, written once more checked:
/// the handler should have refused a header the server writes itself
/// or can't write, and this is what happens when it didn't. A header in
/// [`SERVER_OWNED`](skate_hub::headers::SERVER_OWNED) is left off, so the
/// server frames the body; one it can't write makes the response a 500,
/// with a line in the log naming it, since the handler's own line has
/// the status it meant to send.
fn reply_to(
    mut response: Response,
    settings: &Settings,
    line: &str,
    reference: &Reference,
    arrived: Instant,
) -> hyper::Response<Body> {
    use skate_hub::headers::{SERVER_OWNED, check_name, check_value};
    response
        .headers
        .retain(|(name, _)| !SERVER_OWNED.contains(&name.to_ascii_lowercase().as_str()));
    let fault = response.headers.iter().find_map(|(name, value)| {
        check_name(&name.to_ascii_lowercase())
            .and_then(|()| check_value(value))
            .err()
            .map(|fault| fault.describe(name))
    });
    let built = match fault {
        Some(why) => Err(why),
        None => build(response).map_err(|error| error.to_string()),
    };
    built.unwrap_or_else(|why| {
        let message = format!(
            "{line} 500 {}ms: the handler's response wasn't sent, since {why}",
            arrived.elapsed().as_millis()
        );
        settings
            .log
            .write(&Entry::new(Level::Error, &message).reference(reference));
        internal_error()
    })
}

fn build(response: Response) -> Result<hyper::Response<Body>, hyper::http::Error> {
    let mut builder = hyper::Response::builder().status(response.status);
    for (name, value) in &response.headers {
        builder = builder.header(name, value);
    }
    builder.body(Either::Left(Full::new(response.body)))
}

fn internal_error() -> hyper::Response<Body> {
    let mut fallback = hyper::Response::new(Either::Left(Full::new(Bytes::from_static(
        b"Internal Server Error\n",
    ))));
    *fallback.status_mut() = hyper::StatusCode::INTERNAL_SERVER_ERROR;
    fallback
}

#[cfg(test)]
mod tests {
    use super::io_threads;

    #[test]
    fn io_threads_are_half_the_workers_and_at_least_two() {
        let counts: Vec<usize> = [1, 2, 4, 5, 8, 9, 16].map(io_threads).to_vec();
        assert_eq!(counts, [2, 2, 2, 2, 4, 4, 8]);
    }
}
