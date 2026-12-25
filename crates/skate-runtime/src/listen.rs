//! The I/O side: listens on TCP or a Unix socket, reads each request in
//! full, queues it for the pool and writes the reply, or holds the
//! connection when the reply says to.

use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{BodyExt, Either, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use skate_config::Address;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, UnixListener};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};

use crate::bodies::{Bodies, Reserved};
use crate::event_stream::{self, Feed};
use crate::head;
use crate::pool::{Job, Pool, busy};
use crate::websocket::{self, Accepted, Refusal};
use skate_hub::{Hub, Kind, Refused};
use skate_log::{Entry, Level, Reference};

use crate::{Answer, Current, GRACE, Handler, Hold, Peer, Request, Response, Settings};

/// How long a client may take to send a request's headers.
const HEADERS: Duration = Duration::from_secs(10);

/// How long a TCP connection may be idle before the system asks whether
/// its client is still there, and how often it asks again: a client
/// that vanished without closing (a phone that lost its network) is
/// found in about two minutes rather than the system's two hours.
const KEEPALIVE: Duration = Duration::from_secs(60);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(10);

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
        bodies: Bodies::new(settings.bodies),
        settings,
        hub,
    });
    let deadline = runtime.block_on(accept(listener, server, shutdown));
    let deadline = deadline.unwrap_or_else(|| Instant::now() + timeout);
    if !pool.shutdown(deadline) {
        log.line(
            Level::Warning,
            "stopping with requests still running (shutdownTimeout passed)",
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
    /// The space left for request bodies.
    bodies: Arc<Bodies>,
}

/// Accepts connections until `shutdown`, then lets them finish: an HTTP
/// connection its request in flight, a WebSocket its closing handshake,
/// sent 1001 (decisions: *WebSockets and pub/sub*, 18). Returns the
/// deadline for the workers.
///
/// At most `server.connections.maximum` are open at once: at the
/// maximum, none is accepted until one closes, and the system's backlog
/// holds the rest. A connection the server holds as a WebSocket or an
/// event stream gives its place back, since those have maxima of their
/// own.
async fn accept(
    listener: Listener,
    server: Arc<Server>,
    shutdown: impl Future<Output = ()>,
) -> Option<Instant> {
    let open = Open::new();
    let places = Arc::new(Semaphore::new(server.settings.server.connections.maximum));
    tokio::pin!(shutdown);
    loop {
        let place = tokio::select! {
            () = &mut shutdown => break,
            place = Arc::clone(&places).acquire_owned() => match place {
                Ok(place) => place,
                // Never closed.
                Err(_) => break,
            },
        };
        tokio::select! {
            () = &mut shutdown => break,
            accepted = accept_one(&listener) => match accepted {
                Ok((Stream::Tcp(stream), peer)) => {
                    keep_alive(&stream);
                    connection(stream, peer, place, &open, &server);
                }
                Ok((Stream::Unix(stream), peer)) => connection(stream, peer, place, &open, &server),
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
                "closing {} still open after shutdownTimeout",
                count(open.count() + server.hub.count(), "connection")
            ),
        );
    }
    Some(deadline)
}

/// Turns on TCP keepalive for `stream`, so the server finds a client that
/// left without closing: [`KEEPALIVE`].
fn keep_alive(stream: &tokio::net::TcpStream) {
    let keepalive = socket2::TcpKeepalive::new()
        .with_time(KEEPALIVE)
        .with_interval(KEEPALIVE_INTERVAL);
    // A socket that refuses it is served anyway.
    let _ = socket2::SockRef::from(stream).set_tcp_keepalive(&keepalive);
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
    /// Notified as each connection ends.
    ended: Arc<tokio::sync::Notify>,
}

/// Held by a connection while it's open.
struct Guard {
    open: Option<Arc<()>>,
    ended: Arc<tokio::sync::Notify>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        // Given up before the waiters are woken, so they count this
        // connection gone. Fields drop only after `drop` returns: a
        // waiter woken first counts it, waits again, and is never woken.
        self.open.take();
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
            open: Some(Arc::clone(&self.open)),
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

/// A connection's place among `server.connections.maximum`, which an
/// event stream gives back once the server holds it.
type Place = Arc<Mutex<Option<OwnedSemaphorePermit>>>;

fn connection<S>(
    stream: S,
    peer: Peer,
    place: OwnedSemaphorePermit,
    open: &Open,
    server: &Arc<Server>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let server = Arc::clone(server);
    let log = Arc::clone(&server.settings.log);
    let stall = server.settings.server.connections.stall;
    // Held until the connection closes, unless an event stream gives it
    // back first.
    let place: Place = Arc::new(Mutex::new(Some(place)));
    let holding = Arc::clone(&place);
    // Notified by an event stream whose client has stopped reading: hyper
    // owns the socket, and only dropping the connection closes it.
    let abort = Arc::new(tokio::sync::Notify::new());
    let aborting = Arc::clone(&abort);
    // What the client has sent, and how much of it had arrived when the
    // last request was answered: equal when a header timeout ends a
    // connection, nothing of a next request ever came.
    let stream = Counted::new(stream, stall);
    let read = Arc::clone(&stream.read);
    let stalled = Arc::clone(&stream.stalled);
    let answered = Arc::new(AtomicU64::new(0));
    let (reading, answering) = (Arc::clone(&read), Arc::clone(&answered));
    let service = service_fn(move |request| {
        let server = Arc::clone(&server);
        let abort = Arc::clone(&aborting);
        let place = Arc::clone(&holding);
        let (read, answered) = (Arc::clone(&reading), Arc::clone(&answering));
        async move {
            let response = respond(request, peer, server, abort, place).await;
            answered.store(read.load(Ordering::Relaxed), Ordering::Relaxed);
            Ok::<_, Infallible>(response)
        }
    });
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADERS)
        .max_header_size(head::HEAD)
        .max_headers(head::HEADERS)
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades();
    let (guard, mut stopping) = open.guard();
    tokio::spawn(async move {
        let _guard = guard;
        let _place = place;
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
        let pending = read
            .load(Ordering::Relaxed)
            .saturating_sub(answered.load(Ordering::Relaxed));
        if stalled.load(Ordering::Relaxed) {
            let message = format!(
                "closed a connection: for server.connections.stall ({}), its client didn't read what the server sent",
                skate_config::show_duration(stall)
            );
            log.write(&Entry::new(Level::Warning, &message).reference(&Reference::new()));
        } else if let Some(Err(error)) = ended
            && !(pending == 0 && error.is_timeout())
            && let Some((level, message)) = rejection(&error, pending)
        {
            log.write(&Entry::new(level, &message).reference(&Reference::new()));
        }
    });
}

/// A connection's stream, counting the bytes read from it, and failing
/// a write the client hasn't taken any of for `stall`: hyper has no
/// write timeout, so without one a client that never reads holds the
/// connection open forever.
struct Counted<S> {
    inner: S,
    read: Arc<AtomicU64>,
    stall: Duration,
    /// Set when a write first waited on the client, cleared when the
    /// client takes some.
    waiting: Option<Pin<Box<tokio::time::Sleep>>>,
    /// Whether a write waited `stall`, ending the connection.
    stalled: Arc<AtomicBool>,
}

impl<S> Counted<S> {
    fn new(inner: S, stall: Duration) -> Counted<S> {
        Counted {
            inner,
            read: Arc::new(AtomicU64::new(0)),
            stall,
            waiting: None,
            stalled: Arc::new(AtomicBool::new(false)),
        }
    }

    /// `polled`, a write's outcome, unless the client has now taken
    /// nothing for `stall`.
    fn watch<T>(
        &mut self,
        context: &mut Context<'_>,
        polled: Poll<std::io::Result<T>>,
    ) -> Poll<std::io::Result<T>> {
        if polled.is_ready() {
            self.waiting = None;
            return polled;
        }
        let stall = self.stall;
        let waiting = self
            .waiting
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(stall)));
        if waiting.as_mut().poll(context).is_ready() {
            self.stalled.store(true, Ordering::Relaxed);
            return Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the client stopped reading",
            )));
        }
        Poll::Pending
    }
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
        let polled = Pin::new(&mut self.inner).poll_write(context, bytes);
        self.watch(context, polled)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        let polled = Pin::new(&mut self.inner).poll_flush(context);
        self.watch(context, polled)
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
        let polled = Pin::new(&mut self.inner).poll_write_vectored(context, buffers);
        self.watch(context, polled)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }
}

/// What to log for a connection hyper ended itself, before any request
/// reached `respond`: a head it couldn't read (answered 400), one past
/// [`head::HEAD`] or [`head::HEADERS`] (431), or headers that didn't
/// arrive in time (the connection closed with no answer). `None` for the
/// rest, a client going away: that isn't the server refusing anything,
/// and every closed browser tab would be a warning.
///
/// hyper reports both 431s as one kind of error, so `pending`, what the
/// client had sent since its last request was answered, tells them
/// apart: a head that filled [`head::HEAD`] is the size, anything less
/// had too many headers. A client that sent the start of its next
/// request before the last was answered can make the size look like the
/// count, never the other way round.
fn rejection(error: &hyper::Error, pending: u64) -> Option<(Level, String)> {
    if error.is_timeout() {
        return Some((
            Level::Warning,
            format!(
                "a connection's request headers took longer than {} to arrive, so it was closed without an answer",
                skate_config::show_duration(HEADERS)
            ),
        ));
    }
    // hyper's own 414, for a target over 64KB, can't happen: no head
    // that long is read.
    let message = if error.is_parse_too_large() {
        if pending >= head::HEAD as u64 {
            format!(
                "a request's head (its request line and headers) was over {}KB, so the server answered 431",
                head::HEAD >> 10
            )
        } else {
            format!(
                "a request had more than {} headers, so the server answered 431",
                head::HEADERS
            )
        }
    } else if error.is_parse_version_h2() {
        format!("a request the server couldn't read was closed without an answer: {error}")
    } else if error.is_parse() {
        format!("a request the server couldn't read was answered 400: {error}")
    } else {
        return None;
    };
    Some((Level::Warning, message))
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
    place: Place,
) -> hyper::Response<Body> {
    let (pool, settings) = (&server.pool, &server.settings);
    let arrived = Instant::now();
    // Made now, so a request refused before `onRequest` has one in its line.
    let reference = Reference::new();
    // Taken before the request is, for a response that holds it.
    let upgrade = hyper::upgrade::on(&mut request);
    let (parts, body) = request.into_parts();
    let line = refused_line(&parts.method, parts.uri.path());
    let headers = match head::check_head(&parts.method, &parts.uri, &parts.headers) {
        Ok(headers) => headers,
        Err(refusal) => {
            refused(
                settings,
                &line,
                &reference,
                arrived,
                refusal.status,
                &refusal.reason,
            );
            return reply(Response::text(refusal.status, refusal.body()));
        }
    };
    // Held until the request is answered: the space its body takes.
    let (body, _reserved) = match receive(body, settings, &server.bodies).await {
        Ok(received) => received,
        Err(refusal) => {
            refused(
                settings,
                &line,
                &reference,
                arrived,
                refusal.status,
                &refusal.reason,
            );
            let mut response = match refusal.status {
                503 => busy(),
                413 => Response::text(413, "Content Too Large\n"),
                408 => Response::text(408, "Request Timeout: the body arrived too slowly\n"),
                _ => Response::text(400, "Bad Request: the body couldn't be read\n"),
            };
            // What's left of the body isn't read, so the connection
            // can't carry another request.
            response
                .headers
                .push(("connection".to_string(), "close".to_string()));
            return reply(response);
        }
    };
    let request = Request {
        method: parts.method.to_string(),
        target: parts
            .uri
            .path_and_query()
            .map_or_else(|| parts.uri.path().to_string(), |p| p.to_string()),
        headers,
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
                        accept_event_stream(asked, response, hold, handler, &server, abort, place)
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

/// `GET /path`, for a line about a request the server answered itself:
/// a path past 200 bytes is cut short, since one refused for its length
/// would otherwise fill the log.
fn refused_line(method: &hyper::Method, path: &str) -> String {
    match path.get(..200) {
        Some(start) if path.len() > 200 => format!("{method} {start}…"),
        _ => format!("{method} {path}"),
    }
}

/// Reads a request's body into one buffer, the size its `Content-Length`
/// says or growing as it arrives, within the space `limits.bodies`
/// leaves, which is held until the request is answered. Refused: a body
/// over `limits.body` (413, before any of it is read when its
/// `Content-Length` says so, so no `100 Continue` is sent), one that
/// doesn't fit in what's left of `limits.bodies` (503), one arriving
/// slower than `limits.minimumUploadPerSecond` on average once it has
/// been arriving for [`skate_config::UPLOAD_GRACE`] (408), and one that
/// can't be read (400).
async fn receive(
    mut body: Incoming,
    settings: &Settings,
    bodies: &Arc<Bodies>,
) -> Result<(Vec<u8>, Option<Reserved>), head::Refusal> {
    use hyper::body::Body as _;
    let refuse = |status: u16, reason: String| head::Refusal { status, reason };
    if body.is_end_stream() {
        return Ok((Vec::new(), None));
    }
    let limit = settings.body;
    let over = || {
        refuse(
            413,
            format!(
                "the body is over limits.body ({})",
                skate_config::show_size(limit)
            ),
        )
    };
    let full = |wanted: u64| {
        refuse(
            503,
            format!(
                "the bodies already arriving or waiting fill limits.bodies ({}), so there's no room for this one's {}",
                skate_config::show_size(settings.bodies),
                show_bytes(wanted)
            ),
        )
    };
    let length = body.size_hint().exact();
    if length.is_some_and(|length| length > limit) {
        return Err(over());
    }
    let mut reserved = match bodies.reserve(length.unwrap_or(0)) {
        Some(reserved) => reserved,
        None => return Err(full(length.unwrap_or(0))),
    };
    let mut data: Vec<u8> = Vec::new();
    data.reserve_exact(usize::try_from(length.unwrap_or(0)).unwrap_or(0));
    let minimum = settings.minimum_upload_per_second.max(1);
    let clock = &settings.clock;
    let started = clock.now();
    loop {
        let received = data.len() as u64;
        // The latest the body may have got this far: any time in the
        // grace, then `minimum` bytes for each second since it began.
        let due = started
            + skate_config::UPLOAD_GRACE.max(Duration::from_millis(
                received.saturating_mul(1000) / minimum,
            ));
        let frame = tokio::select! {
            frame = body.frame() => frame,
            () = clock.sleep_until(due) => {
                if clock.now() < due {
                    continue;
                }
                return Err(refuse(
                    408,
                    format!(
                        "the body arrived slower than limits.minimumUploadPerSecond ({}) on average: {} in {}",
                        skate_config::show_size(minimum),
                        show_bytes(received),
                        skate_config::show_duration(Duration::from_secs(
                            clock.now().saturating_sub(started).as_secs()
                        ))
                    ),
                ));
            }
        };
        let chunk = match frame {
            None => break,
            Some(Err(error)) => {
                return Err(refuse(400, format!("the body couldn't be read: {error}")));
            }
            Some(Ok(frame)) => match frame.into_data() {
                Ok(chunk) => chunk,
                // Trailers: nothing of the body.
                Err(_) => continue,
            },
        };
        let total = received + chunk.len() as u64;
        if total > limit {
            return Err(over());
        }
        if total as usize > data.capacity() {
            // Doubling, as a `Vec` grows, but never past the limit.
            let wanted = (data.capacity() as u64 * 2).max(total).min(limit);
            if !reserved.grow(wanted) {
                return Err(full(wanted));
            }
            data.reserve_exact(wanted as usize - data.len());
        }
        data.extend_from_slice(&chunk);
    }
    Ok((data, Some(reserved)))
}

/// `512B`, `12KB`, `3MB`: a size for a log line, in the largest unit it
/// has at least one of, rounded down.
fn show_bytes(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes}B"),
        1024..1_048_576 => format!("{}KB", bytes >> 10),
        _ => format!("{}MB", bytes >> 20),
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
/// 14 and 30). The stream gives its connection's place among
/// `server.connections.maximum` back, being counted under its own
/// maximum, so its connection closes when the stream ends rather than
/// carry another request without one.
fn accept_event_stream(
    asked: Asked,
    response: Response,
    hold: Hold,
    handler: Arc<Box<dyn Handler>>,
    server: &Arc<Server>,
    abort: Arc<tokio::sync::Notify>,
    place: Place,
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
    headers.push(("connection".to_string(), "close".to_string()));
    drop(place.lock().unwrap_or_else(|e| e.into_inner()).take());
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
        // As bytes: `http` takes text only in ASCII.
        builder = builder.header(name, value.as_bytes());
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
        // As bytes: `http` takes text only in ASCII.
        builder = builder.header(name, value.as_bytes());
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
    use super::{KEEPALIVE, io_threads, keep_alive};

    /// A connection the server accepts asks after a silent client once
    /// it has been idle for a minute, where the system's default is
    /// never, or two hours.
    // describes: "tools/skate-toml/server#connections"
    #[tokio::test]
    async fn an_accepted_connection_has_tcp_keepalive_on() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let _client = tokio::net::TcpStream::connect(address).await.unwrap();
        let (accepted, _) = listener.accept().await.unwrap();
        let socket = socket2::SockRef::from(&accepted);
        assert!(!socket.keepalive().unwrap());
        keep_alive(&accepted);
        assert!(socket.keepalive().unwrap());
        assert_eq!(socket.tcp_keepalive_time().unwrap(), KEEPALIVE);
    }

    #[test]
    fn io_threads_are_half_the_workers_and_at_least_two() {
        let counts: Vec<usize> = [1, 2, 4, 5, 8, 9, 16].map(io_threads).to_vec();
        assert_eq!(counts, [2, 2, 2, 2, 4, 4, 8]);
    }
}
