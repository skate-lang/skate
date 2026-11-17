//! Connections to a Redis server: blocking sockets, the handshake, and
//! the pool.
//!
//! A run's I/O blocks its own worker thread, so a connection is a plain
//! socket (`TcpStream`, `UnixStream`, or rustls's `StreamOwned` over
//! TCP) whose read and write timeouts are set before every read and
//! write from the exchange's deadline: no runtime and no extra threads.
//! Replies are read with `skate-resp`'s decoder, fed whatever each read
//! returns, which asks the run for room before every allocation.
//!
//! The pool follows Postgres's rules (`postgres.rs`): a run checks a
//! connection out on its first command and keeps it to its end; at most
//! [`POOLED`] wait per set of settings, so a `Redis` configured again with
//! the same ones shares them; one idle past [`PING_AFTER`] is pinged
//! before it's reused, and one idle past [`DROP_AFTER`] is dropped. A
//! connection whose exchange broke (a timeout, a reply too large or
//! unreadable, a dropped socket) is closed, never pooled, and nothing is
//! sent again on another: a command that failed mid-flight may have run.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use skate_resp::{Decoder, Failure, Frame, Progress};
use skate_vm::Trap;

use super::{Endpoint, Settings};

/// Idle connections kept per set of `Redis` settings.
const POOLED: usize = 16;
/// An idle connection older than this is pinged before it's reused...
const PING_AFTER: Duration = Duration::from_secs(60);
/// ...and one older than this is dropped.
const DROP_AFTER: Duration = Duration::from_secs(600);
/// The most a read takes from the socket at a time.
const CHUNK: usize = 16 * 1024;
/// The longest the handshake's replies may be, whatever `maxReplyBytes`
/// says: `HELLO`'s map lists the server's modules, and a limit set for
/// the program's own replies shouldn't keep it from connecting.
const HANDSHAKE_BYTES: usize = 64 * 1024;
/// The name a connection gives itself (`CLIENT LIST` shows it) and the
/// library it says it is (`CLIENT SETINFO`).
const NAME: &str = "skate";

/// When an exchange must be done by: the `Redis`'s own `timeout` from
/// now, or the run's deadline when that comes first.
#[derive(Clone, Copy)]
pub(crate) struct Deadline {
    at: Instant,
    /// The run's deadline is the one that applies: running out of time
    /// is the run's timeout, not the command's.
    pub(crate) run_ends_first: bool,
}

impl Deadline {
    pub(crate) fn new(timeout: Duration, run: Option<Instant>) -> Deadline {
        let now = Instant::now();
        let own = now.checked_add(timeout).unwrap_or(now + DROP_AFTER);
        match run {
            Some(run) if run <= own => Deadline {
                at: run,
                run_ends_first: true,
            },
            _ => Deadline {
                at: own,
                run_ends_first: false,
            },
        }
    }

    /// What's left, or `None` once it has passed.
    fn left(&self) -> Option<Duration> {
        let left = self.at.saturating_duration_since(Instant::now());
        (!left.is_zero()).then_some(left)
    }

    /// This deadline, or `within` from now if that's sooner.
    fn within(self, within: Duration) -> Deadline {
        let soon = Instant::now() + within;
        if soon < self.at {
            Deadline {
                at: soon,
                run_ends_first: false,
            }
        } else {
            self
        }
    }
}

/// The run's check before an allocation: its memory-limit trap, if the
/// bytes wouldn't fit.
pub(crate) type Room<'r> = &'r mut dyn FnMut(usize) -> Result<(), Trap>;

/// Why an exchange broke. Each leaves the stream at an unknown point,
/// so the connection is closed.
pub(crate) enum Broke {
    /// The deadline passed first.
    Late,
    /// The server closed the connection; `partway` when some of the
    /// reply had arrived.
    Closed {
        partway: bool,
    },
    Io(String),
    /// The reply is longer than `maxReplyBytes`, this many.
    TooLarge(usize),
    /// The bytes aren't RESP3 the decoder reads.
    Protocol(String),
    /// The run's memory limit.
    Room(Trap),
}

/// Why there's no connection to use.
pub(crate) enum Unreached {
    /// Refused, or not found: the reason, for a `ConnectError`.
    Refused(String),
    /// The deadline passed first.
    Late,
    /// The deadline passed during the TLS handshake: most often a port
    /// that doesn't speak TLS, waiting for the rest of a command.
    LateTls,
    /// The run's memory limit, reading the handshake.
    Room(Trap),
}

/// Why a command failed: no connection, or the exchange broke.
pub(crate) enum Failed {
    Unreached(Unreached),
    Broke(Broke),
}

enum Stream {
    Tcp(TcpStream),
    Unix(UnixStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Stream {
    /// Reads and writes give up after `left`.
    fn set_timeouts(&self, left: Duration) -> io::Result<()> {
        match self {
            Stream::Tcp(socket) => {
                socket.set_read_timeout(Some(left))?;
                socket.set_write_timeout(Some(left))
            }
            Stream::Unix(socket) => {
                socket.set_read_timeout(Some(left))?;
                socket.set_write_timeout(Some(left))
            }
            Stream::Tls(stream) => {
                stream.sock.set_read_timeout(Some(left))?;
                stream.sock.set_write_timeout(Some(left))
            }
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Tcp(socket) => socket.read(buffer),
            Stream::Unix(socket) => socket.read(buffer),
            Stream::Tls(stream) => stream.read(buffer),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Tcp(socket) => socket.write(bytes),
            Stream::Unix(socket) => socket.write(bytes),
            Stream::Tls(stream) => stream.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Stream::Tcp(socket) => socket.flush(),
            Stream::Unix(socket) => socket.flush(),
            Stream::Tls(stream) => stream.flush(),
        }
    }
}

/// A timed-out read or write: `WouldBlock` on macOS, `TimedOut` on
/// Linux.
fn late(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}

/// One open connection, its handshake done.
pub(crate) struct Connection {
    stream: Stream,
    decoder: Decoder,
    /// Bytes read and not yet decoded: the start of the next reply.
    pending: Vec<u8>,
    idle_since: Instant,
}

impl Connection {
    /// Sends `commands` (encoded, one or more; none to read replies to
    /// ones already sent) and reads `count` replies, skipping any push
    /// the server sends unasked before one. The replies count against
    /// the limit as one, as a pipeline's must: the limit is on what a
    /// call may bring back.
    pub(crate) fn exchange(
        &mut self,
        commands: &[u8],
        count: usize,
        deadline: Deadline,
        room: Room<'_>,
    ) -> Result<Vec<Frame>, Broke> {
        if !commands.is_empty() {
            self.send(commands, deadline)?;
        }
        let mut replies = Vec::with_capacity(count);
        self.decoder.together(true);
        while replies.len() < count {
            match self.reply(deadline, room)? {
                // No subscriptions are made, so a push is data nobody
                // asked for: a client-tracking note, `DEBUG PROTOCOL
                // push`'s own.
                Frame::Push(_) => {}
                frame => replies.push(frame),
            }
        }
        self.decoder.together(false);
        Ok(replies)
    }

    /// Sends `bytes` (encoded commands) without reading a reply: for the
    /// subscriber connection, whose replies arrive among its messages.
    pub(crate) fn write(&mut self, bytes: &[u8], within: Duration) -> Result<(), Broke> {
        self.send(bytes, Deadline::new(within, None))
    }

    /// The next whole frame, waiting at most `wait` for more bytes:
    /// `None` when none came in time, with the decoder's place kept, so
    /// the subscriber connection's thread can look up between reads.
    pub(crate) fn poll(&mut self, wait: Duration) -> Result<Option<Frame>, Broke> {
        loop {
            if !self.pending.is_empty() {
                let input = std::mem::take(&mut self.pending);
                match self.decoder.decode(&input, |_| Ok::<(), Trap>(())) {
                    Ok(Progress::Frame { frame, consumed }) => {
                        self.pending = input[consumed..].to_vec();
                        return Ok(Some(frame));
                    }
                    Ok(Progress::NeedMore) => {}
                    Err(Failure::Protocol(reason)) => return Err(Broke::Protocol(reason)),
                    Err(Failure::TooLarge(limit)) => return Err(Broke::TooLarge(limit)),
                    Err(Failure::Room(trap)) => return Err(Broke::Room(trap)),
                }
            }
            self.stream
                .set_timeouts(wait)
                .map_err(|e| Broke::Io(e.to_string()))?;
            let mut chunk = [0; CHUNK];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(Broke::Closed { partway: false }),
                Ok(n) => self.pending.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if late(&e) => return Ok(None),
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    return Err(Broke::Closed { partway: false });
                }
                Err(e) => return Err(Broke::Io(e.to_string())),
            }
        }
    }

    fn send(&mut self, bytes: &[u8], deadline: Deadline) -> Result<(), Broke> {
        let left = deadline.left().ok_or(Broke::Late)?;
        self.stream
            .set_timeouts(left)
            .map_err(|e| Broke::Io(e.to_string()))?;
        self.stream
            .write_all(bytes)
            .and_then(|()| self.stream.flush())
            .map_err(|e| {
                if late(&e) {
                    Broke::Late
                } else {
                    Broke::Io(e.to_string())
                }
            })
    }

    /// The next whole reply.
    fn reply(&mut self, deadline: Deadline, room: Room<'_>) -> Result<Frame, Broke> {
        let mut partway = false;
        loop {
            if !self.pending.is_empty() {
                partway = true;
                let input = std::mem::take(&mut self.pending);
                match self.decoder.decode(&input, &mut *room) {
                    Ok(Progress::Frame { frame, consumed }) => {
                        self.pending = input[consumed..].to_vec();
                        return Ok(frame);
                    }
                    Ok(Progress::NeedMore) => {}
                    Err(Failure::Protocol(reason)) => return Err(Broke::Protocol(reason)),
                    Err(Failure::TooLarge(limit)) => return Err(Broke::TooLarge(limit)),
                    Err(Failure::Room(trap)) => return Err(Broke::Room(trap)),
                }
            }
            let left = deadline.left().ok_or(Broke::Late)?;
            self.stream
                .set_timeouts(left)
                .map_err(|e| Broke::Io(e.to_string()))?;
            let mut chunk = [0; CHUNK];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(Broke::Closed { partway }),
                Ok(n) => self.pending.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if late(&e) => return Err(Broke::Late),
                // TLS without its closing message: closed all the same.
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    return Err(Broke::Closed { partway });
                }
                Err(e) => return Err(Broke::Io(e.to_string())),
            }
        }
    }
}

/// Every connection given back, by the settings it was opened with: a
/// `Redis` configured again with the same settings (a handler that
/// configures its own in every request) takes the last one's.
static POOL: Mutex<Vec<(Arc<Settings>, Connection)>> = Mutex::new(Vec::new());

thread_local! {
    /// The current run's connections, by `Redis`, with their settings.
    static OPEN: RefCell<HashMap<u64, (Arc<Settings>, Connection)>> = RefCell::new(HashMap::new());
}

/// Ends the thread's run: its connections go back to the pool.
pub(crate) fn release() {
    let open: Vec<(Arc<Settings>, Connection)> =
        OPEN.with(|open| open.borrow_mut().drain().map(|(_, held)| held).collect());
    for (settings, mut connection) in open {
        connection.idle_since = Instant::now();
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        if pool.iter().filter(|(of, _)| **of == *settings).count() < POOLED {
            pool.push((settings, connection));
        }
    }
}

/// Closes the idle pooled connections opened with these settings.
pub(crate) fn retire(settings: &[Arc<Settings>]) {
    let closed: Vec<(Arc<Settings>, Connection)> = {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        let (closed, kept) = std::mem::take(&mut *pool)
            .into_iter()
            .partition(|(of, _)| settings.iter().any(|retired| **retired == **of));
        *pool = kept;
        closed
    };
    drop(closed);
}

/// How many idle connections are pooled for the server a handle shows
/// as `shown`.
pub(crate) fn idle(shown: &str) -> usize {
    POOL.lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(of, _)| of.url.shown() == shown)
        .count()
}

/// Runs `f` on the run's connection to the `Redis` `id`, checking one
/// out first if need be. A connection whose exchange broke is closed.
pub(crate) fn with<T>(
    id: u64,
    settings: &Arc<Settings>,
    deadline: Deadline,
    room: Room<'_>,
    f: impl FnOnce(&mut Connection, Deadline, Room<'_>) -> Result<T, Broke>,
) -> Result<T, Failed> {
    let held = OPEN.with(|open| open.borrow_mut().remove(&id));
    let mut connection = match held {
        Some((_, connection)) => connection,
        None => checkout(settings, deadline, room).map_err(Failed::Unreached)?,
    };
    let result = f(&mut connection, deadline, room).map_err(Failed::Broke)?;
    OPEN.with(|open| {
        open.borrow_mut()
            .insert(id, (Arc::clone(settings), connection))
    });
    Ok(result)
}

/// What to do with a connection that has been idle this long.
#[derive(Debug, PartialEq, Eq)]
enum Freshness {
    Ready,
    Ping,
    Stale,
}

fn freshness(idle: Duration) -> Freshness {
    if idle > DROP_AFTER {
        Freshness::Stale
    } else if idle > PING_AFTER {
        Freshness::Ping
    } else {
        Freshness::Ready
    }
}

/// A connection pooled for these settings, or a new one.
fn checkout(
    settings: &Settings,
    deadline: Deadline,
    room: Room<'_>,
) -> Result<Connection, Unreached> {
    loop {
        let found = {
            let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
            pool.iter()
                .position(|(of, _)| **of == *settings)
                .map(|at| pool.swap_remove(at).1)
        };
        let Some(mut connection) = found else { break };
        match freshness(connection.idle_since.elapsed()) {
            Freshness::Ready => return Ok(connection),
            Freshness::Stale => {}
            Freshness::Ping => {
                let mut out = Vec::new();
                skate_resp::encode::<&[u8]>(&[b"PING"], &mut out);
                let quick = deadline.within(Duration::from_secs(2));
                if let Ok(replies) = connection.exchange(&out, 1, quick, room)
                    && replies == [Frame::Simple(b"PONG".to_vec())]
                {
                    return Ok(connection);
                }
            }
        }
    }
    open(settings, deadline, room)
}

/// A new connection, its handshake done.
pub(crate) fn open(
    settings: &Settings,
    deadline: Deadline,
    room: Room<'_>,
) -> Result<Connection, Unreached> {
    let stream = match &settings.url.endpoint {
        Endpoint::Tcp { tls, host, port } => {
            let socket = tcp(host, *port, deadline)?;
            if *tls {
                Stream::Tls(Box::new(secure(settings, host, socket, deadline)?))
            } else {
                Stream::Tcp(socket)
            }
        }
        Endpoint::Socket(path) => {
            // Checked against the disk now, as Postgres's socket is: a
            // link out of the grant leads nowhere, and the path the
            // check found is the one connected to.
            let socket = crate::files::connect_socket(path)
                .map_err(Unreached::Refused)?
                .map_err(|e| Unreached::Refused(socket_refused(path, &e)))?;
            Stream::Unix(socket)
        }
    };
    let mut connection = Connection {
        stream,
        decoder: Decoder::new(HANDSHAKE_BYTES),
        pending: Vec::new(),
        idle_since: Instant::now(),
    };
    handshake(&mut connection, settings, deadline, room)?;
    connection.decoder =
        Decoder::new(usize::try_from(settings.max_reply_bytes).unwrap_or(usize::MAX));
    Ok(connection)
}

/// A TCP connection to `host`, trying each address it has in turn.
fn tcp(host: &str, port: u16, deadline: Deadline) -> Result<TcpStream, Unreached> {
    let name = host.trim_matches(['[', ']']);
    let addresses: Vec<SocketAddr> = (name, port)
        .to_socket_addrs()
        .map_err(|e| Unreached::Refused(format!("`{host}` can't be found: {e}")))?
        .collect();
    let mut reasons = Vec::new();
    for address in addresses {
        let left = deadline.left().ok_or(Unreached::Late)?;
        match TcpStream::connect_timeout(&address, left) {
            Ok(socket) => {
                let _ = socket.set_nodelay(true);
                return Ok(socket);
            }
            Err(e) if late(&e) => return Err(Unreached::Late),
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => reasons.push(format!(
                "nothing is listening at {address}: check the port, and that the server is running"
            )),
            Err(e) => reasons.push(format!("{address}: {e}")),
        }
    }
    Err(Unreached::Refused(
        reasons
            .into_iter()
            .next()
            .unwrap_or_else(|| format!("`{host}` has no address to connect to")),
    ))
}

/// `rediss://`: TLS over `socket`, verified against the system's roots
/// or `rootCertificate`, its handshake done by the deadline.
fn secure(
    settings: &Settings,
    host: &str,
    mut socket: TcpStream,
    deadline: Deadline,
) -> Result<rustls::StreamOwned<rustls::ClientConnection, TcpStream>, Unreached> {
    let config = crate::tls::config(settings.root_certificate.as_deref(), "rootCertificate")
        .map_err(Unreached::Refused)?;
    let name = rustls::pki_types::ServerName::try_from(host.trim_matches(['[', ']']).to_string())
        .map_err(|e| {
        Unreached::Refused(format!(
            "`{host}` isn't a name a certificate can be checked against: {e}"
        ))
    })?;
    let mut tls = rustls::ClientConnection::new(Arc::new(config), name)
        .map_err(|e| Unreached::Refused(e.to_string()))?;
    while tls.is_handshaking() {
        let left = deadline.left().ok_or(Unreached::LateTls)?;
        socket
            .set_read_timeout(Some(left))
            .and_then(|()| socket.set_write_timeout(Some(left)))
            .map_err(|e| Unreached::Refused(e.to_string()))?;
        match tls.complete_io(&mut socket) {
            Ok((0, 0)) => {
                return Err(Unreached::Refused(
                    "the server closed the connection during the TLS handshake".to_string(),
                ));
            }
            Ok(_) => {}
            Err(e) if late(&e) => return Err(Unreached::LateTls),
            Err(e) => {
                let root = settings.root_certificate.as_deref();
                return Err(Unreached::Refused(
                    crate::tls::refusal(&e, host, root, "rootCertificate")
                        .unwrap_or_else(|| format!("the TLS handshake failed: {e}")),
                ));
            }
        }
    }
    Ok(rustls::StreamOwned::new(tls, socket))
}

/// Why connecting to the socket `path` failed, saying what to check.
fn socket_refused(path: &str, error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => {
            format!("there's no socket at `{path}`: check the path, and that the server is running")
        }
        io::ErrorKind::ConnectionRefused => {
            format!("nothing is listening on the socket `{path}`: check that the server is running")
        }
        _ => format!("the socket `{path}`: {error}"),
    }
}

/// One round trip: `HELLO 3` (with `AUTH` and `SETNAME`), the library's
/// name and version (whose errors are ignored: older servers don't know
/// `CLIENT SETINFO`), and `SELECT` when the database isn't 0.
fn handshake(
    connection: &mut Connection,
    settings: &Settings,
    deadline: Deadline,
    room: Room<'_>,
) -> Result<(), Unreached> {
    let url = &settings.url;
    let user = url.user.as_deref().unwrap_or("default");
    let mut hello: Vec<&[u8]> = vec![b"HELLO", b"3"];
    // A user named without a password is sent with an empty one, which
    // a `nopass` user accepts: the name is never silently dropped.
    if url.password.is_some() || url.user.is_some() {
        let password = url.password.as_deref().unwrap_or("");
        hello.extend([b"AUTH" as &[u8], user.as_bytes(), password.as_bytes()]);
    }
    hello.extend([b"SETNAME" as &[u8], NAME.as_bytes()]);
    let mut out = Vec::new();
    skate_resp::encode(&hello, &mut out);
    let version = env!("CARGO_PKG_VERSION");
    skate_resp::encode::<&[u8]>(
        &[b"CLIENT", b"SETINFO", b"LIB-NAME", NAME.as_bytes()],
        &mut out,
    );
    skate_resp::encode::<&[u8]>(
        &[b"CLIENT", b"SETINFO", b"LIB-VER", version.as_bytes()],
        &mut out,
    );
    let database = url.database.to_string();
    if url.database != 0 {
        skate_resp::encode::<&[u8]>(&[b"SELECT", database.as_bytes()], &mut out);
    }
    let unread = |broke: Broke| match broke {
        Broke::Late => Unreached::Late,
        Broke::Room(trap) => Unreached::Room(trap),
        other => Unreached::Refused(format!(
            "the server's answer to `HELLO` couldn't be read: {}",
            describe(&other)
        )),
    };
    connection.send(&out, deadline).map_err(unread)?;
    // `HELLO`'s answer is read on its own first: a server that refuses
    // it may close the connection before answering the rest.
    let hello = connection
        .exchange(&[], 1, deadline, room)
        .map_err(unread)?;
    hello_answered(&hello[0], user, url.password.is_some()).map_err(Unreached::Refused)?;
    let count = 2 + usize::from(url.database != 0);
    let replies = connection
        .exchange(&[], count, deadline, room)
        .map_err(unread)?;
    if let Some(Frame::Error(text)) = replies.get(2) {
        return Err(Unreached::Refused(format!(
            "the server has no database {} (it said `{}`): use a database number below its `databases` setting, 16 unless it's changed",
            url.database,
            String::from_utf8_lossy(text)
        )));
    }
    Ok(())
}

/// Whether `HELLO`'s answer lets Skate use the server, or why not.
fn hello_answered(reply: &Frame, user: &str, password: bool) -> Result<(), String> {
    let pairs = match reply {
        Frame::Map(pairs) => pairs,
        Frame::Error(text) => {
            return Err(hello_refused(
                &String::from_utf8_lossy(text),
                user,
                password,
            ));
        }
        _ => {
            return Err(
                "the server's answer to `HELLO` isn't the map a Redis server sends: check that it's a Redis server listening there"
                    .to_string(),
            );
        }
    };
    let field = |name: &str| {
        pairs
            .iter()
            .find(
                |(key, _)| matches!(key, Frame::Bulk(k) | Frame::Simple(k) if k == name.as_bytes()),
            )
            .map(|(_, value)| value)
    };
    match field("mode") {
        Some(Frame::Bulk(mode) | Frame::Simple(mode)) if mode == b"cluster" => {
            return Err(
                "this is a Redis Cluster node, which Skate can't use yet: a command for a key another node holds would fail. Point the URL at a server that isn't part of a cluster"
                    .to_string(),
            );
        }
        Some(Frame::Bulk(mode) | Frame::Simple(mode)) if mode == b"sentinel" => {
            return Err(
                "this is a Redis Sentinel, which watches servers rather than holding data: point the URL at the primary server it names"
                    .to_string(),
            );
        }
        _ => {}
    }
    match field("proto") {
        Some(Frame::Integer(3)) => Ok(()),
        _ => Err(
            "the server answered `HELLO 3` without agreeing to RESP3, the protocol Skate speaks"
                .to_string(),
        ),
    }
}

/// What a `HELLO` refused says, by the error's first word.
fn hello_refused(text: &str, user: &str, password: bool) -> String {
    let word = text.split(' ').next().unwrap_or_default();
    if text.to_ascii_lowercase().contains("unknown command") {
        return "the server doesn't know `HELLO`, so it's older than Redis 6: Skate speaks RESP3, which needs Redis 6 or later".to_string();
    }
    match word {
        "NOPROTO" => "the server doesn't offer RESP3 (it answered `HELLO 3` with `NOPROTO`): Skate speaks only RESP3, which needs Redis 6 or later".to_string(),
        "WRONGPASS" if password => format!(
            "the server refused the password for the user `{user}` (`WRONGPASS`): check `password`, and the user name before the host in the URL (`default` when there's none)"
        ),
        "WRONGPASS" => format!(
            "the server refused the user `{user}` without a password (`WRONGPASS`): give its password as `Redis.configure`'s `password`"
        ),
        "NOAUTH" => "the server needs a password (`NOAUTH`): give it as `Redis.configure`'s `password`".to_string(),
        _ => format!("the server refused `HELLO 3`: {}", super::without_arguments(text)),
    }
}

/// A broken exchange, for a person.
pub(crate) fn describe(broke: &Broke) -> String {
    match broke {
        Broke::Late => "it ran out of time".to_string(),
        Broke::Closed { partway: false } => {
            "the server closed the connection before replying".to_string()
        }
        Broke::Closed { partway: true } => {
            "the server closed the connection partway through its reply".to_string()
        }
        Broke::Io(reason) => reason.clone(),
        Broke::TooLarge(limit) => {
            format!("the reply is longer than `maxReplyBytes`, {limit} bytes")
        }
        Broke::Protocol(reason) => format!("the reply isn't RESP3 that Skate can read: {reason}"),
        Broke::Room(trap) => trap.message.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A loopback listener answering the handshake as Redis does, and
    /// `PING`: how many connections it took, and how many pings.
    fn listening() -> (u16, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("its address").port();
        let accepted = Arc::new(AtomicUsize::new(0));
        let pings = Arc::new(AtomicUsize::new(0));
        let (counted, pinged) = (Arc::clone(&accepted), Arc::clone(&pings));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                counted.fetch_add(1, Ordering::SeqCst);
                let pinged = Arc::clone(&pinged);
                std::thread::spawn(move || {
                    let mut decoder = Decoder::new(1 << 16);
                    let mut chunk = [0; 4096];
                    loop {
                        let n = match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => n,
                        };
                        let mut input = chunk[..n].to_vec();
                        while !input.is_empty() {
                            let Ok(Progress::Frame { frame, consumed }) =
                                decoder.decode::<()>(&input, |_| Ok(()))
                            else {
                                break;
                            };
                            input.drain(..consumed);
                            let Frame::Array(words) = frame else { return };
                            let reply: &[u8] = match words.first() {
                                Some(Frame::Bulk(word)) if word == b"HELLO" => {
                                    b"%1\r\n$5\r\nproto\r\n:3\r\n"
                                }
                                Some(Frame::Bulk(word)) if word == b"PING" => {
                                    pinged.fetch_add(1, Ordering::SeqCst);
                                    b"+PONG\r\n"
                                }
                                _ => b"+OK\r\n",
                            };
                            if stream.write_all(reply).is_err() {
                                return;
                            }
                        }
                    }
                });
            }
        });
        (port, accepted, pings)
    }

    /// A connection idle for a minute is handed out as it is; past that
    /// it's pinged first, and past ten minutes closed for a new one. The
    /// clock is the connection's own `idle_since`, set back.
    #[test]
    fn a_pooled_connection_is_pinged_after_a_minute_and_replaced_after_ten() {
        let (port, accepted, pings) = listening();
        // The listener's own port, so no other test shares these
        // settings' place in the pool.
        let settings = Arc::new(Settings {
            url: super::super::parse(&format!("redis://127.0.0.1:{port}")).expect("a URL"),
            root_certificate: None,
            timeout: Duration::from_secs(2),
            max_reply_bytes: 1024,
        });
        let mut room = |_| Ok(());
        let deadline = || Deadline::new(Duration::from_secs(2), None);
        let mut idle_for = |idle: Duration| {
            let mut connection = checkout(&settings, deadline(), &mut room)
                .unwrap_or_else(|_| panic!("a connection"));
            connection.idle_since = Instant::now()
                .checked_sub(idle)
                .expect("a time that long ago");
            POOL.lock()
                .unwrap()
                .push((Arc::clone(&settings), connection));
        };
        let counts = || {
            (
                accepted.load(Ordering::SeqCst),
                pings.load(Ordering::SeqCst),
            )
        };
        let second = Duration::from_secs(1);
        // Each checkout takes the connection parked by the one before.
        idle_for(PING_AFTER - second);
        assert_eq!(counts(), (1, 0));
        idle_for(PING_AFTER + second);
        assert_eq!(counts(), (1, 0));
        // A minute and a second idle: pinged, and kept.
        idle_for(DROP_AFTER + second);
        assert_eq!(counts(), (1, 1));
        let _ = checkout(&settings, deadline(), &mut room).unwrap_or_else(|_| panic!("one"));
        assert_eq!(counts(), (2, 1));
    }

    /// An idle connection is used as it is for a minute, pinged first
    /// after that, and dropped after ten: each boundary from both sides.
    #[test]
    fn an_idle_connection_is_pinged_after_a_minute_and_dropped_after_ten() {
        let second = Duration::from_secs(1);
        assert_eq!(freshness(Duration::ZERO), Freshness::Ready);
        assert_eq!(freshness(PING_AFTER), Freshness::Ready);
        assert_eq!(freshness(PING_AFTER + second), Freshness::Ping);
        assert_eq!(freshness(DROP_AFTER), Freshness::Ping);
        assert_eq!(freshness(DROP_AFTER + second), Freshness::Stale);
        assert_eq!(PING_AFTER, Duration::from_secs(60));
        assert_eq!(DROP_AFTER, Duration::from_secs(600));
    }

    /// `HELLO`'s refusals each say which, and what to do.
    #[test]
    fn a_refused_hello_says_why() {
        let said = |text: &str, password: bool| hello_refused(text, "app", password);
        assert!(
            said("ERR unknown command 'HELLO', with args beginning with: '3' 'AUTH' 'app' 'hunter2' ", true)
                .contains("needs Redis 6 or later")
        );
        assert!(
            !said(
                "ERR unknown command 'HELLO', with args beginning with: 'hunter2' ",
                true
            )
            .contains("hunter2")
        );
        assert!(said("NOPROTO unsupported protocol version", false).contains("`NOPROTO`"));
        assert!(
            said("WRONGPASS invalid username-password pair", true)
                .contains("the password for the user `app`")
        );
        assert!(
            said("WRONGPASS invalid username-password pair", false).contains("without a password")
        );
        assert!(
            said(
                "NOAUTH HELLO must be called with the client already authenticated",
                false
            )
            .contains("needs a password")
        );
    }
}
