//! `@skate.sql`'s PostgreSQL driver, through `tokio-postgres`.
//!
//! A connection owns a current-thread tokio runtime, and every call into
//! it is `block_on` with a timeout at the request's deadline: the VM's
//! workers are plain threads, so nothing here runs inside another
//! runtime. A call that runs out of time is cancelled on the server
//! (inline, at most 250 ms) and the connection dropped.
//!
//! Rows come back in the same form SQLite's do (`rusqlite`'s values),
//! so `sql.rs` decodes both with one set of rules and the two drivers
//! give the same results for the same rows.
//!
//! TLS is rustls on `aws-lc-rs`, verified for every host but a loopback
//! address or a Unix socket. The password exchange (SCRAM) inside
//! `postgres-protocol` hashes with RustCrypto's crates: the one exception
//! to one crypto library, which the driver gives no way to swap.

use std::cell::RefCell;
use std::collections::HashMap;
use std::error::Error;
use std::net::{IpAddr, ToSocketAddrs};
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once, mpsc};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use crate::sql::Column;
use bytes::BytesMut;
use rusqlite::types::Value as SqlValue;
use skate_bytecode::TypeDesc;
use skate_vm::{Trap, TrapKind, Value};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::runtime::Runtime;
use tokio_postgres::config::{Host, SslMode};
use tokio_postgres::types::{FromSql, IsNull, Kind, ToSql, Type, to_sql_checked};
use tokio_postgres::{AsyncMessage, CancelToken, Client, Config, Statement};
use tokio_postgres_rustls::MakeRustlsConnect;

/// Idle connections kept per database. A server sets it to its
/// `workers.maximum` as it starts ([`set_pooled`]): a worker runs one
/// request at a time and holds at most one connection to each database,
/// so that many are all its requests can use at once. Under `skate run`
/// and `skate test` nothing sets it, and this small number stands: a
/// script holds one connection per database, and a test run's files,
/// each on a thread of its own, share a few.
static POOLED: AtomicUsize = AtomicUsize::new(4);
/// Statements kept per connection.
const CACHED: usize = 128;
/// An idle connection older than this is checked before it's reused...
const PING_AFTER: Duration = Duration::from_secs(60);
/// ...and one idle longer than this is closed. Five minutes carries a
/// server's connections through a lull between bursts of requests, so a
/// busy server rarely connects; and a server whose traffic has fallen
/// hands the connections it no longer needs back to Postgres, whose
/// `max_connections` every server shares, within minutes of the peak.
const IDLE_LIMIT: Duration = Duration::from_secs(5 * 60);
/// How often the pool is looked through for connections idle past
/// [`IDLE_LIMIT`], so one closes even when no request comes to notice.
const IDLE_CHECK: Duration = Duration::from_secs(30);
/// How many times a connection taken from the pool lets its other half
/// run before the request's first statement (see [`is_closed_while_idle`]).
/// Two are needed (one to hear from the operating system that the
/// socket has something to read, one to read it: with one, a closed
/// connection goes unseen); the rest are room for a runtime that takes
/// more, each a poll that doesn't wait.
const DRAIN_TURNS: usize = 8;
/// How long a cancel may take. It's sent from a thread of its own, so
/// the run that ran out of time doesn't wait for it, and a server far
/// away still has time to hear it.
const CANCEL_WITHIN: Duration = Duration::from_secs(5);
/// How long resetting a connection may take before it's pooled (see
/// [`give_back`]): slower, and it's closed instead.
const RESET_WITHIN: Duration = Duration::from_millis(250);
/// Connecting, when neither the URL nor the request says how long.
const CONNECT_WITHIN: Duration = Duration::from_secs(10);
/// Microseconds from 1970 to 2000, Postgres's epoch.
const EPOCH_2000: i64 = 946_684_800_000_000;

/// The URL keys a Postgres database takes; any other is refused by name.
const KEYS: [&str; 6] = [
    "sslmode",
    "sslrootcert",
    "connect_timeout",
    "application_name",
    "host",
    "port",
];

/// Whether a URL is for this driver.
pub(crate) fn is_postgres(url: &str) -> bool {
    url.starts_with("postgres://") || url.starts_with("postgresql://")
}

/// What `Database.configure` checks without connecting: a reason to
/// refuse, or `None`.
pub(crate) fn check(url: &str) -> Option<String> {
    parse(url).err()
}

/// Where a URL connects: a host and port over TCP, or a Unix socket's
/// file, for the checks against `skate.toml` before anything connects.
pub(crate) enum Endpoint {
    Tcp { host: String, port: u16 },
    Socket(std::path::PathBuf),
}

/// The places `url` would connect to, without connecting; empty when it
/// isn't a URL `check` accepts (which then says why).
pub(crate) fn endpoints(url: &str) -> Vec<Endpoint> {
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let kept: Vec<&str> = query
        .split('&')
        .filter(|p| !p.is_empty() && !p.starts_with("sslmode=") && !p.starts_with("sslrootcert="))
        .collect();
    let rebuilt = if kept.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", kept.join("&"))
    };
    let Ok(config) = Config::from_str(&rebuilt) else {
        return Vec::new();
    };
    let ports = config.get_ports();
    config
        .get_hosts()
        .iter()
        .enumerate()
        .map(|(i, host)| {
            let port = ports
                .get(i)
                .or_else(|| ports.first())
                .copied()
                .unwrap_or(5432);
            match host {
                Host::Tcp(name) => Endpoint::Tcp {
                    host: name.to_ascii_lowercase(),
                    port,
                },
                Host::Unix(folder) => Endpoint::Socket(folder.join(format!(".s.PGSQL.{port}"))),
            }
        })
        .collect()
}

/// `sslrootcert`'s file as the URL writes it, if it names one.
pub(crate) fn root_certificate(url: &str) -> Option<String> {
    let (_, query) = url.split_once('?')?;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix("sslrootcert="))
        .filter(|value| !value.is_empty())
        .map(decode_component)
}

/// How to reach a database: the driver's own configuration, and how
/// to wrap the connection.
struct Target {
    config: Config,
    tls: Option<Arc<rustls::ClientConfig>>,
}

/// A URL read and checked: the keys tokio-postgres doesn't take
/// (`sslmode`'s verifying values, `sslrootcert`) handled here.
fn parse(url: &str) -> Result<Target, String> {
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let mut kept = Vec::new();
    let mut mode: Option<String> = None;
    let mut root: Option<String> = None;
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if !KEYS.contains(&key) {
            return Err(format!(
                "a Postgres URL doesn't take `{key}`; the keys it takes are {}",
                KEYS.map(|k| format!("`{k}`")).join(", ")
            ));
        }
        match key {
            "sslmode" => mode = Some(value.to_string()),
            "sslrootcert" => root = Some(decode_component(value)),
            _ => kept.push(pair),
        }
    }
    let rebuilt = if kept.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", kept.join("&"))
    };
    let mut config =
        Config::from_str(&rebuilt).map_err(|e| format!("this isn't a Postgres URL: {e}"))?;
    config.ssl_mode(SslMode::Disable);
    config.options("-c TimeZone=UTC -c standard_conforming_strings=on");
    let local = config.get_hosts().iter().all(|host| match host {
        Host::Unix(_) => true,
        Host::Tcp(name) => is_loopback(name),
    });
    let verify = match mode.as_deref() {
        None => !local,
        Some("disable") => false,
        Some("require" | "verify-ca" | "verify-full") => true,
        Some(other @ ("prefer" | "allow")) => {
            return Err(format!(
                "`sslmode={other}` falls back to an unencrypted connection without saying so; write `sslmode=require` (verified) or `sslmode=disable`"
            ));
        }
        Some(other) => {
            return Err(format!(
                "`sslmode={other}` isn't a mode; write `require` (verified) or `disable`"
            ));
        }
    };
    if config.get_hosts().is_empty() {
        return Err("a Postgres URL needs a host, such as `postgres://user@db.example.com/app`, or a socket directory as `host=/run/postgresql`".to_string());
    }
    let tls = if verify {
        config.ssl_mode(SslMode::Require);
        Some(Arc::new(crate::tls::config(
            root.as_deref(),
            "sslrootcert",
        )?))
    } else {
        None
    };
    Ok(Target { config, tls })
}

/// A `%XX`-escaped URL component, as written (a bad escape is left).
pub(crate) fn decode_component(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && at + 3 <= bytes.len()
            && let Some(hex) = text.get(at + 1..at + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// One open connection, with the runtime its I/O runs on.
pub(crate) struct Pg {
    runtime: Runtime,
    client: Client,
    cancel: CancelToken,
    tls: Option<Arc<rustls::ClientConfig>>,
    statements: HashMap<String, Statement>,
    in_transaction: bool,
    url: String,
    /// The notifications this connection has heard and nothing has read
    /// yet: the sender's process id, the channel and the text. Only a
    /// test's connection listens (see [`notify_and_hear`]).
    heard: Heard,
    /// This connection's process id on the server, once asked.
    pid: Option<i32>,
    /// Whether it has run `LISTEN`, so `UNLISTEN *` before it's pooled.
    listening: bool,
}

type Heard = Arc<Mutex<Vec<(i32, String, String)>>>;

/// A connection in the pool: the database it's to, and since when it's
/// been idle.
struct Idle<C> {
    url: String,
    since: Instant,
    connection: C,
}

static POOL: Mutex<Vec<Idle<Pg>>> = Mutex::new(Vec::new());

/// Sets how many idle connections the pool keeps for each Postgres
/// database: a server's `workers.maximum`, as it starts.
pub(crate) fn set_pooled(maximum: usize) {
    POOLED.store(maximum, Ordering::SeqCst);
}

/// Keeps `connection` to `url`, idle from `now`, unless `maximum` are
/// kept for `url` already: then it's handed back, to be closed outside
/// the pool's lock.
fn keep<C>(
    pool: &mut Vec<Idle<C>>,
    url: &str,
    connection: C,
    now: Instant,
    maximum: usize,
) -> Option<C> {
    if pool.iter().filter(|idle| idle.url == url).count() >= maximum {
        return Some(connection);
    }
    pool.push(Idle {
        url: url.to_string(),
        since: now,
        connection,
    });
    None
}

/// Takes the connection to `url` kept last. Reusing the freshest keeps
/// the fewest in use when traffic falls: the rest go unused, pass
/// [`IDLE_LIMIT`] and are closed.
fn take_latest<C>(pool: &mut Vec<Idle<C>>, url: &str) -> Option<Idle<C>> {
    let at = pool.iter().rposition(|idle| idle.url == url)?;
    Some(pool.remove(at))
}

/// Takes every connection idle longer than [`IDLE_LIMIT`] at `now`, to
/// be closed outside the pool's lock.
fn take_expired<C>(pool: &mut Vec<Idle<C>>, now: Instant) -> Vec<C> {
    let (expired, kept): (Vec<_>, Vec<_>) = std::mem::take(pool)
        .into_iter()
        .partition(|idle| now.saturating_duration_since(idle.since) > IDLE_LIMIT);
    *pool = kept;
    expired.into_iter().map(|idle| idle.connection).collect()
}

/// Closes the pool's expired connections every [`IDLE_CHECK`], from a
/// thread started with the first connection pooled.
fn start_closing_idle() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("postgres-idle".to_string())
            .spawn(|| {
                loop {
                    std::thread::sleep(IDLE_CHECK);
                    let expired = {
                        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
                        take_expired(&mut pool, Instant::now())
                    };
                    drop(expired);
                }
            });
    });
}

thread_local! {
    /// The current request's (or test's) connections, by resource.
    static OPEN: RefCell<HashMap<u64, Pg>> = RefCell::new(HashMap::new());
    /// The cancel just sent for this thread's run, waiting to be told
    /// where to log if it fails: [`timeout`] tells it.
    static CANCELLING: RefCell<Option<mpsc::Sender<LogTo>>> = const { RefCell::new(None) };
}

/// Where a line about a run goes: its log, and its reference there.
type LogTo = (Arc<skate_log::Log>, Option<skate_log::Reference>);

/// Ends the thread's request or test: its connections go back to the
/// pool, each reset first (see [`give_back`]).
pub(crate) fn release() {
    let open: Vec<Pg> = OPEN.with(|open| open.borrow_mut().drain().map(|(_, pg)| pg).collect());
    for pg in open {
        give_back(pg);
    }
}

/// Pools `pg` once what a run left on its session is undone, so none of
/// it reaches the next run: an open transaction is rolled back, cursors
/// kept past it (`WITH HOLD`) closed, the session's user and role put
/// back to the ones it connected as, every setting a plain `SET`
/// changed put back with `RESET ALL` (to what the connection opened
/// with, `TimeZone=UTC` included), `LISTEN` undone, session advisory
/// locks released, temporary tables dropped and what `currval` and
/// `lastval` remember forgotten. That's `DISCARD ALL` without
/// `DEALLOCATE ALL`, which would also drop the statements cached on it,
/// or `DISCARD PLANS`, which only costs them their plans. The user goes
/// back before the rest, so they run as the one that connected, and
/// putting it back ends a `SET ROLE` too, so there's no `RESET ROLE`
/// (which `RESET ALL` would skip). One round trip, whatever it holds; a
/// connection that can't be reset is closed.
fn give_back(mut pg: Pg) {
    if pg.client.is_closed() {
        return;
    }
    let mut reset = Vec::new();
    if pg.in_transaction {
        reset.push("ROLLBACK");
    }
    reset.extend([
        "CLOSE ALL",
        "SET SESSION AUTHORIZATION DEFAULT",
        "RESET ALL",
    ]);
    if pg.listening {
        reset.push("UNLISTEN *");
    }
    reset.extend([
        "SELECT pg_advisory_unlock_all()",
        "DISCARD TEMP",
        "DISCARD SEQUENCES",
    ]);
    let reset = reset.join("; ");
    let done = pg.runtime.block_on(async {
        tokio::time::timeout(RESET_WITHIN, pg.client.batch_execute(&reset)).await
    });
    if !matches!(done, Ok(Ok(()))) {
        return;
    }
    pg.in_transaction = false;
    pg.listening = false;
    pg.heard.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let url = pg.url.clone();
    let refused = {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        keep(
            &mut pool,
            &url,
            pg,
            Instant::now(),
            POOLED.load(Ordering::SeqCst),
        )
    };
    match refused {
        Some(pg) => drop(pg),
        None => start_closing_idle(),
    }
}

/// Closes the idle pooled connections to the Postgres servers these
/// handles name (see [`crate::retire`]).
pub(crate) fn retire(resources: &[skate_vm::Resource]) {
    let closed: Vec<Idle<Pg>> = {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        let (closed, kept) = std::mem::take(&mut *pool).into_iter().partition(|idle| {
            resources
                .iter()
                .any(|r| r.kind == "Database" && r.settings == idle.url)
        });
        *pool = kept;
        closed
    };
    drop(closed);
}

/// The idle connections pooled for the Postgres URL `settings`. No
/// handle's settings are kept: the handle holds its URL (see
/// [`crate::kept`]).
pub(crate) fn kept_for(settings: &str) -> crate::Kept {
    let idle = POOL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|idle| idle.url == settings)
        .count();
    crate::Kept { handles: 0, idle }
}

pub(crate) fn disconnect(id: u64) {
    if let Some(pg) = OPEN.with(|open| open.borrow_mut().remove(&id)) {
        give_back(pg);
    }
}

pub(crate) fn connected(id: u64) -> bool {
    OPEN.with(|open| open.borrow().contains_key(&id))
}

/// What can go wrong in a call: the reason (and SQLSTATE) of a failed
/// query, the request running out of time, not reaching the server, or
/// rows that wouldn't fit the run's memory (the trap that stops it).
pub(crate) enum Failed {
    Query {
        reason: String,
        code: Option<String>,
    },
    Timeout,
    Connect(String),
    Stopped(Trap),
}

/// Runs `f` with the request's connection, opening one if need be.
fn with<T>(
    id: u64,
    url: &str,
    deadline: Option<Instant>,
    f: impl FnOnce(&mut Pg, Option<Instant>) -> Result<T, Failed>,
) -> Result<T, Failed> {
    let opened = OPEN.with(|open| open.borrow().contains_key(&id));
    if !opened {
        let pg = checkout(url, deadline).map_err(Failed::Connect)?;
        OPEN.with(|open| open.borrow_mut().insert(id, pg));
    }
    let result = OPEN.with(|open| {
        let mut open = open.borrow_mut();
        let pg = open.get_mut(&id).expect("just opened");
        f(pg, deadline)
    });
    // A call that ran out of time was cancelled, and its connection may
    // still be finishing it: never reused. Nor is one whose rows were
    // left unread when the run ran out of memory.
    if matches!(result, Err(Failed::Timeout | Failed::Stopped(_))) {
        OPEN.with(|open| open.borrow_mut().remove(&id));
    }
    result
}

/// A connection to `url` for a run: a pooled one if one is alive,
/// otherwise a new one.
///
/// A pooled connection found dead here is closed and the next one tried,
/// and the run never hears of it: nothing of the run's has been sent on
/// it yet. That is the only place a connection is replaced. Once a run's
/// statement has been handed to a connection, any part of it may have
/// reached the server and run there, so a failure after that is the
/// run's to see, never retried on another connection.
fn checkout(url: &str, deadline: Option<Instant>) -> Result<Pg, String> {
    loop {
        let (found, expired) = {
            let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
            let expired = take_expired(&mut pool, Instant::now());
            (take_latest(&mut pool, url), expired)
        };
        drop(expired);
        let Some(Idle {
            since,
            connection: pg,
            ..
        }) = found
        else {
            break;
        };
        if is_closed_while_idle(&pg) {
            continue;
        }
        // A server that vanished without closing (a machine gone, a
        // firewall that forgot the connection) leaves nothing to read,
        // so after a minute idle the pool asks it, with a statement of
        // its own: still before any of the run's.
        if since.elapsed() > PING_AFTER {
            let alive = pg.runtime.block_on(async {
                tokio::time::timeout(Duration::from_secs(2), pg.client.simple_query("SELECT 1"))
                    .await
            });
            if !matches!(alive, Ok(Ok(_))) {
                continue;
            }
        }
        return Ok(pg);
    }
    open(url, deadline)
}

/// Whether the server closed `pg` while it sat in the pool, found without
/// sending anything. A connection's other half runs only inside a
/// `block_on`, so nothing has read what the server sent while it was
/// idle: letting it run a few turns reads that now, and a server's last
/// message (Postgres's `FATAL` from `pg_terminate_backend`, a restart or
/// `idle_session_timeout`, then the end of the stream) ends it, which
/// closes the client. With no request queued, the other half writes
/// nothing.
fn is_closed_while_idle(pg: &Pg) -> bool {
    pg.runtime.block_on(async {
        for _ in 0..DRAIN_TURNS {
            tokio::task::yield_now().await;
        }
    });
    pg.client.is_closed()
}

/// A connection's other half: what reads from the server and writes to
/// it, driven by whoever holds it. A pooled connection's is spawned on
/// its runtime and keeps the notifications among what the server sends
/// unasked, which only a test's ever hears; a listener's is polled for
/// them.
pub(crate) trait Messages: Send {
    fn poll_message(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<AsyncMessage, tokio_postgres::Error>>>;
}

impl<S, T> Messages for tokio_postgres::Connection<S, T>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
    T: AsyncRead + AsyncWrite + Unpin + Send,
{
    fn poll_message(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<AsyncMessage, tokio_postgres::Error>>> {
        tokio_postgres::Connection::poll_message(self, cx)
    }
}

/// A connection: its runtime, its client, and its other half, which
/// nothing drives yet.
pub(crate) struct Opened {
    pub(crate) runtime: Runtime,
    pub(crate) client: Client,
    pub(crate) messages: Box<dyn Messages>,
    tls: Option<Arc<rustls::ClientConfig>>,
}

/// Connects, for a run, and drives the connection whenever the run
/// waits on it.
fn open(url: &str, deadline: Option<Instant>) -> Result<Pg, String> {
    let Opened {
        runtime,
        client,
        mut messages,
        tls,
    } = connect_to(url, deadline, false)?;
    let heard = Heard::default();
    let keep = Arc::clone(&heard);
    // Driven whenever the runtime is: inside a call's `block_on`. A
    // notification is read before the reply that follows it, so it's
    // kept by the time the call that waited for that reply returns.
    runtime.spawn(std::future::poll_fn(move |cx| {
        loop {
            match messages.poll_message(cx) {
                Poll::Ready(Some(Ok(AsyncMessage::Notification(n)))) => {
                    keep.lock().unwrap_or_else(|e| e.into_inner()).push((
                        n.process_id(),
                        n.channel().to_string(),
                        n.payload().to_string(),
                    ));
                }
                Poll::Ready(Some(Ok(_))) => {}
                Poll::Ready(_) => return Poll::Ready(()),
                Poll::Pending => return Poll::Pending,
            }
        }
    }));
    let cancel = client.cancel_token();
    Ok(Pg {
        runtime,
        client,
        cancel,
        tls,
        statements: HashMap::new(),
        in_transaction: false,
        url: url.to_string(),
        heard,
        pid: None,
        listening: false,
    })
}

/// The connection a server's channels listen on, to the database at
/// `url`: never a pooled one, whose other half drops notifications. It's
/// opened as any other is (the URL's TLS rules, its socket checked
/// against `[files]`), after the check of `skate.toml` that
/// `Database.configure` makes.
pub(crate) fn listener(url: &str) -> Result<Opened, String> {
    if let Some(reason) = crate::sql::postgres_refusal(url) {
        return Err(reason);
    }
    connect_to(url, None, true)
}

/// How long connecting to `url` may take: its `connect_timeout`, or ten
/// seconds.
pub(crate) fn connect_within(url: &str) -> Duration {
    parse(url)
        .ok()
        .and_then(|target| target.config.get_connect_timeout().copied())
        .unwrap_or(CONNECT_WITHIN)
}

/// An error and its causes, one line, as a failed query says them.
pub(crate) fn said(error: &tokio_postgres::Error) -> String {
    chain(error)
}

/// Connects to `url` (`listening` for a listener) on a runtime of its
/// own, within `deadline` (or the URL's `connect_timeout`, or ten
/// seconds), trying each address the
/// host resolves to in turn, and saying why the first one that answered
/// refused (tokio-postgres would report only the last address's error,
/// often "Connection refused").
fn connect_to(url: &str, deadline: Option<Instant>, listening: bool) -> Result<Opened, String> {
    let Target { config, tls } = parse(url)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let within = match deadline {
        Some(deadline) => deadline.saturating_duration_since(Instant::now()),
        None => config
            .get_connect_timeout()
            .copied()
            .unwrap_or(CONNECT_WITHIN),
    };
    let mut configs = Vec::new();
    for (i, host) in config.get_hosts().iter().enumerate() {
        let port = config
            .get_ports()
            .get(i)
            .or(config.get_ports().first())
            .copied()
            .unwrap_or(5432);
        match host {
            Host::Unix(folder) => {
                // Checked against the disk as a SQLite file is when it's
                // opened, and connected to by the path that check found,
                // so a link out of the grant leads nowhere.
                let socket = folder.join(format!(".s.PGSQL.{port}"));
                let resolved = crate::files::socket(&socket.display().to_string())?;
                let folder = resolved.parent().unwrap_or(&resolved);
                configs.push(on_socket(&config, folder, port));
            }
            Host::Tcp(name) => {
                let addresses: Vec<_> = (name.trim_matches(['[', ']']), port)
                    .to_socket_addrs()
                    .map_err(|e| format!("`{name}` can't be found: {e}"))?
                    .collect();
                for address in addresses {
                    let mut one = config.clone();
                    one.hostaddr(address.ip());
                    configs.push(one);
                }
            }
        }
    }
    let mut reasons = Vec::new();
    for one in configs {
        let attempt = runtime.block_on(async {
            match &tls {
                Some(tls) => {
                    let connector = MakeRustlsConnect::new((**tls).clone());
                    match tokio::time::timeout(within, one.connect(connector)).await {
                        Ok(Ok((client, connection))) => {
                            Ok((client, Box::new(connection) as Box<dyn Messages>))
                        }
                        // A certificate refused is said in plain words, as
                        // Redis's is; anything else is the driver's.
                        Ok(Err(e)) => Err(crate::tls::refusal(
                            &e,
                            &tls_host(&one),
                            root_certificate(url).as_deref(),
                            "sslrootcert",
                        )
                        .unwrap_or_else(|| chain(&e))),
                        Err(_) => Err(late(listening, within)),
                    }
                }
                None => {
                    match tokio::time::timeout(within, one.connect(tokio_postgres::NoTls)).await {
                        Ok(Ok((client, connection))) => {
                            Ok((client, Box::new(connection) as Box<dyn Messages>))
                        }
                        Ok(Err(e)) => Err(chain(&e)),
                        Err(_) => Err(late(listening, within)),
                    }
                }
            }
        });
        match attempt {
            Ok((client, messages)) => {
                return Ok(Opened {
                    runtime,
                    client,
                    messages,
                    tls,
                });
            }
            Err(reason) => reasons.push(reason),
        }
    }
    // The reason that says most: not "refused" when another address
    // answered and refused for a reason.
    let best = reasons
        .iter()
        .find(|r| !r.contains("Connection refused"))
        .or(reasons.first())
        .cloned()
        .unwrap_or_else(|| "no address to connect to".to_string());
    Err(best)
}

/// Why connecting gave up: a run's time, or (for a listener, which no run
/// waits on) the `within` it may take.
fn late(listening: bool, within: Duration) -> String {
    if listening {
        format!(
            "connecting took longer than {}",
            skate_config::show_duration(within)
        )
    } else {
        "connecting took longer than the request may run".to_string()
    }
}

/// `config` for the one socket in `folder`: what a URL can set (its keys
/// and its user, password and database) and what [`parse`] adds, with
/// that folder as the only host.
fn on_socket(config: &Config, folder: &std::path::Path, port: u16) -> Config {
    let mut one = Config::new();
    one.host_path(folder)
        .port(port)
        .ssl_mode(config.get_ssl_mode());
    if let Some(user) = config.get_user() {
        one.user(user);
    }
    if let Some(password) = config.get_password() {
        one.password(password);
    }
    if let Some(name) = config.get_dbname() {
        one.dbname(name);
    }
    if let Some(options) = config.get_options() {
        one.options(options);
    }
    if let Some(name) = config.get_application_name() {
        one.application_name(name);
    }
    if let Some(within) = config.get_connect_timeout() {
        one.connect_timeout(*within);
    }
    one
}

/// The name a TLS connection made from `config` checks the server's
/// certificate against: its host, not the address it resolved to.
fn tls_host(config: &Config) -> String {
    match config.get_hosts().first() {
        Some(Host::Tcp(name)) => name.clone(),
        _ => String::new(),
    }
}

/// An error and its causes, one line.
fn chain(error: &tokio_postgres::Error) -> String {
    if let Some(db) = error.as_db_error() {
        return db.message().to_string();
    }
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(inner) = source {
        let more = inner.to_string();
        if !text.contains(&more) {
            text.push_str(": ");
            text.push_str(&more);
        }
        source = inner.source();
    }
    text
}

/// A failed query: the server's message (its detail line, which can
/// hold row data, kept out) and its SQLSTATE.
fn failed(error: &tokio_postgres::Error) -> Failed {
    match error.as_db_error() {
        Some(db) => Failed::Query {
            reason: db.message().to_string(),
            code: Some(db.code().code().to_string()),
        },
        None => Failed::Query {
            reason: chain(error),
            code: None,
        },
    }
}

/// Runs a future on the connection's runtime within the deadline;
/// cancels on the server when it's passed.
fn run<T>(
    pg: &Pg,
    deadline: Option<Instant>,
    future: impl std::future::Future<Output = Result<T, tokio_postgres::Error>>,
) -> Result<T, Failed> {
    let outcome = pg.runtime.block_on(async {
        match deadline {
            Some(deadline) => {
                let left = deadline.saturating_duration_since(Instant::now());
                tokio::time::timeout(left, future).await.ok()
            }
            None => Some(future.await),
        }
    });
    match outcome {
        Some(Ok(value)) => Ok(value),
        Some(Err(error)) => Err(failed(&error)),
        None => {
            let cancel = pg.cancel.clone();
            let tls = pg.tls.clone();
            let sending = async move {
                match tls {
                    Some(tls) => {
                        cancel
                            .cancel_query(MakeRustlsConnect::new((*tls).clone()))
                            .await
                    }
                    None => cancel.cancel_query(tokio_postgres::NoTls).await,
                }
            };
            let server = skate_vm::redact_url(&pg.url);
            let (tell, told) = mpsc::channel();
            CANCELLING.with(|cancelling| *cancelling.borrow_mut() = Some(tell));
            cancel_in_background(sending, CANCEL_WITHIN, told, move |reason| {
                not_cancelled(&server, &reason)
            });
            Err(Failed::Timeout)
        }
    }
}

/// Sends a cancel from a thread of its own, giving it `within`; if it
/// fails, writes `line(why)` as a warning where `told` says, which the
/// run that ran out of time sends as it reports the timeout. Told
/// nothing within a second of the cancel's end, it writes nothing.
fn cancel_in_background<F>(
    sending: F,
    within: Duration,
    told: mpsc::Receiver<LogTo>,
    line: impl FnOnce(String) -> String + Send + 'static,
) -> Option<std::thread::JoinHandle<()>>
where
    F: std::future::Future<Output = Result<(), tokio_postgres::Error>> + Send + 'static,
{
    std::thread::Builder::new()
        .name("postgres-cancel".to_string())
        .spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            let reason =
                match runtime.block_on(async { tokio::time::timeout(within, sending).await }) {
                    Ok(Ok(())) => return,
                    Ok(Err(error)) => said(&error),
                    Err(_) => format!(
                        "the server didn't answer within {}",
                        skate_config::show_duration(within)
                    ),
                };
            if let Ok((log, reference)) = told.recv_timeout(Duration::from_secs(1)) {
                log.write(&skate_log::Entry {
                    reference: reference.as_ref(),
                    ..skate_log::Entry::new(skate_log::Level::Warning, &line(reason))
                });
            }
        })
        .ok()
}

/// The warning for a cancel that didn't reach the server at `server`.
fn not_cancelled(server: &str, reason: &str) -> String {
    format!(
        "a query that ran out of time may still be running on {server}, holding its locks until it ends: cancelling it failed ({reason}). To have Postgres stop such a query itself, give the app's role a time limit a little longer than the request's: `ALTER ROLE CURRENT_USER SET statement_timeout = '35s';`"
    )
}

/// The statement for `text`, prepared once per connection.
fn prepare(pg: &mut Pg, deadline: Option<Instant>, text: &str) -> Result<Statement, Failed> {
    if let Some(statement) = pg.statements.get(text) {
        return Ok(statement.clone());
    }
    let statement = run(pg, deadline, pg.client.prepare(text))?;
    if pg.statements.len() >= CACHED {
        pg.statements.clear();
    }
    pg.statements.insert(text.to_string(), statement.clone());
    Ok(statement)
}

/// A query's rows, in the form `sql.rs` decodes: names, then each row's
/// columns.
pub(crate) type Rows = (Vec<String>, Vec<Vec<Column>>);

/// Runs a query that returns rows. The rows are read one at a time, and
/// `room` is asked, after each, whether the run has room for the rows
/// read so far: a query returning more than the run's memory holds
/// stops there ([`Failed::Stopped`]) rather than once every row is in.
pub(crate) fn query(
    id: u64,
    url: &str,
    deadline: Option<Instant>,
    text: &str,
    values: &[(Value, TypeDesc)],
    room: &dyn Fn(usize) -> Result<(), Trap>,
) -> Result<Rows, Failed> {
    with(id, url, deadline, |pg, deadline| {
        let statement = prepare(pg, deadline, text)?;
        let params = encode_all(&statement, values)?;
        let refs: Vec<&(dyn ToSql + Sync)> =
            params.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
        let names: Vec<String> = statement
            .columns()
            .iter()
            .map(|c| c.name().to_string())
            .collect();
        let reading = async {
            let stream = pg
                .client
                .query_raw(&statement, refs.iter().copied())
                .await?;
            let mut stream = std::pin::pin!(stream);
            let mut out = Vec::new();
            let mut held = 0usize;
            while let Some(row) =
                std::future::poll_fn(|cx| futures_core::Stream::poll_next(stream.as_mut(), cx))
                    .await
            {
                let row = row?;
                let columns = match read_row(&statement, &row) {
                    Ok(columns) => columns,
                    Err(failed) => return Ok(Err(failed)),
                };
                held = held.saturating_add(columns.iter().map(measure_read_column).sum::<usize>());
                out.push(columns);
                if let Err(trap) = room(held) {
                    return Ok(Err(Failed::Stopped(trap)));
                }
            }
            Ok(Ok(out))
        };
        let out = run(pg, deadline, reading)??;
        Ok((names, out))
    })
}

/// A row's columns, read from the bytes Postgres sent.
fn read_row(statement: &Statement, row: &tokio_postgres::Row) -> Result<Vec<Column>, Failed> {
    let mut columns = Vec::with_capacity(statement.columns().len());
    for (i, column) in statement.columns().iter().enumerate() {
        let raw: Raw = row.try_get(i).map_err(|e| failed(&e))?;
        columns.push(read_column(
            column.name(),
            column.type_(),
            raw.0.as_deref(),
        )?);
    }
    Ok(columns)
}

/// What a column read takes, as [`crate::sql::measure_column`] counts it.
fn measure_read_column(column: &Column) -> usize {
    match column {
        Column::One(value) => crate::sql::measure_column(value),
        Column::Array(items) => items.iter().map(crate::sql::measure_column).sum(),
    }
}

/// Runs a query for its effect; the number of rows it touched.
pub(crate) fn execute(
    id: u64,
    url: &str,
    deadline: Option<Instant>,
    text: &str,
    values: &[(Value, TypeDesc)],
) -> Result<u64, Failed> {
    with(id, url, deadline, |pg, deadline| {
        let statement = prepare(pg, deadline, text)?;
        let params = encode_all(&statement, values)?;
        let refs: Vec<&(dyn ToSql + Sync)> =
            params.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
        run(pg, deadline, pg.client.execute(&statement, &refs))
    })
}

/// `SELECT pg_notify(channel, text)` on the run's connection, so inside
/// a transaction Postgres sends it at commit, and not at all on
/// rollback.
pub(crate) fn notify(
    id: u64,
    url: &str,
    deadline: Option<Instant>,
    channel: &str,
    text: &str,
) -> Result<(), Failed> {
    with(id, url, deadline, |pg, deadline| {
        let statement = prepare(pg, deadline, "SELECT pg_notify($1, $2)")?;
        run(
            pg,
            deadline,
            pg.client.execute(&statement, &[&channel, &text]),
        )?;
        Ok(())
    })
}

/// A publish under `interceptChannels`: [`notify`]'s `pg_notify`, on a
/// connection that listens to the channel itself, so that Postgres
/// decides when it's heard, as it does for a server's listeners: at
/// once outside a transaction, at commit inside one, and never if it
/// rolls back. Returns what the connection heard itself send by the
/// time the publish returns (the channel and the text, in order), and
/// keeps the rest for [`heard`] after a commit. What other connections
/// send is dropped: a test hears its own publishes only, even when
/// another test publishes to the same database at the same time.
pub(crate) fn notify_and_hear(
    id: u64,
    url: &str,
    deadline: Option<Instant>,
    channel: &str,
    text: &str,
) -> Result<Vec<(String, String)>, Failed> {
    with(id, url, deadline, |pg, deadline| {
        if pg.pid.is_none() {
            let row = run(
                pg,
                deadline,
                pg.client.query_one("SELECT pg_backend_pid()", &[]),
            )?;
            pg.pid = Some(row.get(0));
        }
        // Inside a transaction, Postgres listens from the commit on,
        // which is when what the transaction sent arrives.
        let listen = format!("LISTEN {}", quoted(channel));
        run(pg, deadline, pg.client.batch_execute(&listen))?;
        pg.listening = true;
        let statement = prepare(pg, deadline, "SELECT pg_notify($1, $2)")?;
        run(
            pg,
            deadline,
            pg.client.execute(&statement, &[&channel, &text]),
        )?;
        if !pg.in_transaction {
            // `execute` returns at the statement's end, and the
            // notification comes after it, before the server says it's
            // ready again, which an empty query waits for.
            run(pg, deadline, pg.client.batch_execute(""))?;
        }
        Ok(take_heard(pg))
    })
}

/// What the run's connection to the database `id` has heard itself
/// send and nothing has read yet: after a commit, what the transaction
/// published. Nothing when the run has no connection to it.
pub(crate) fn heard(id: u64) -> Vec<(String, String)> {
    OPEN.with(|open| open.borrow().get(&id).map(take_heard).unwrap_or_default())
}

fn take_heard(pg: &Pg) -> Vec<(String, String)> {
    let heard = std::mem::take(&mut *pg.heard.lock().unwrap_or_else(|e| e.into_inner()));
    heard
        .into_iter()
        .filter(|(pid, _, _)| Some(*pid) == pg.pid)
        .map(|(_, channel, text)| (channel, text))
        .collect()
}

/// `name` as a quoted identifier: taken as written, capitals and all.
pub(crate) fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Opens a connection without querying.
pub(crate) fn connect(id: u64, url: &str, deadline: Option<Instant>) -> Result<(), Failed> {
    with(id, url, deadline, |_, _| Ok(()))
}

/// `BEGIN`; `false` if one is open already.
pub(crate) fn begin(id: u64, url: &str, deadline: Option<Instant>) -> Result<bool, Failed> {
    with(id, url, deadline, |pg, deadline| {
        if pg.in_transaction {
            return Ok(false);
        }
        run(pg, deadline, pg.client.batch_execute("BEGIN"))?;
        pg.in_transaction = true;
        Ok(true)
    })
}

/// `COMMIT`; `false` if none is open. A transaction a failed query has
/// aborted can't be committed: Postgres would answer `COMMIT` with a
/// rollback and report success, so the `SELECT 1` in front of it fails
/// first, the transaction is rolled back, and that's the failure.
pub(crate) fn commit(id: u64, url: &str, deadline: Option<Instant>) -> Result<bool, Failed> {
    with(id, url, deadline, |pg, deadline| {
        if !pg.in_transaction {
            return Ok(false);
        }
        let committed = run(pg, deadline, pg.client.batch_execute("SELECT 1; COMMIT"));
        if let Err(Failed::Query { reason, code }) = committed {
            let _ = run(pg, deadline, pg.client.batch_execute("ROLLBACK"));
            pg.in_transaction = false;
            return Err(Failed::Query {
                reason: format!(
                    "the transaction was rolled back: a query in it failed earlier ({reason})"
                ),
                code,
            });
        }
        committed?;
        pg.in_transaction = false;
        Ok(true)
    })
}

/// `ROLLBACK`, when a transaction is open; never fails.
pub(crate) fn rollback(id: u64) {
    OPEN.with(|open| {
        if let Some(pg) = open.borrow_mut().get_mut(&id)
            && pg.in_transaction
        {
            let _ = pg.runtime.block_on(async {
                tokio::time::timeout(Duration::from_secs(5), pg.client.batch_execute("ROLLBACK"))
                    .await
            });
            pg.in_transaction = false;
        }
    });
}

/// A column's bytes as the driver gives them, whatever its type.
struct Raw(Option<Vec<u8>>);

impl<'a> FromSql<'a> for Raw {
    fn from_sql(_: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        Ok(Raw(Some(raw.to_vec())))
    }

    fn from_sql_null(_: &Type) -> Result<Self, Box<dyn Error + Sync + Send>> {
        Ok(Raw(None))
    }

    fn accepts(_: &Type) -> bool {
        true
    }
}

fn be<const N: usize>(raw: &[u8]) -> Result<[u8; N], Failed> {
    raw.try_into().map_err(|_| Failed::Query {
        reason: "the server sent a value of the wrong size".to_string(),
        code: None,
    })
}

/// A column as a message names it. Postgres calls a column with no name
/// `?column?`, which is neither something to look for in the query nor
/// SQL to write in a fix, so that one is "the column with no name", and
/// the fix's expression is `…` with a hint to name it.
struct Named {
    subject: String,
    expression: String,
}

fn named(name: &str) -> Named {
    if name == "?column?" {
        Named {
            subject: "the column with no name (give it one with `AS`)".to_string(),
            expression: "…".to_string(),
        }
    } else {
        Named {
            subject: format!("`{name}`"),
            expression: name.to_string(),
        }
    }
}

/// A column: an array's items one by one, or the one value.
fn read_column(name: &str, ty: &Type, raw: Option<&[u8]>) -> Result<Column, Failed> {
    match (ty.kind(), raw) {
        (Kind::Array(item), Some(raw)) => read_array(name, item, raw).map(Column::Array),
        _ => read(name, ty, raw).map(Column::One),
    }
}

/// An array in Postgres's binary form: its dimensions, then each item's
/// length (-1 for NULL) and bytes. One dimension or none (`'{}'`); more
/// is refused, since a `T[][]` would need every row the same length,
/// which Postgres requires and Skate's arrays don't say.
fn read_array(name: &str, item: &Type, raw: &[u8]) -> Result<Vec<SqlValue>, Failed> {
    let refuse = |reason: String| Failed::Query { reason, code: None };
    let torn = || {
        refuse(format!(
            "the server sent `{name}` as an array that ends too soon"
        ))
    };
    let mut at = 0;
    let take = |at: &mut usize, length: usize| -> Result<&[u8], Failed> {
        let bytes = raw.get(*at..*at + length).ok_or_else(torn)?;
        *at += length;
        Ok(bytes)
    };
    let word =
        |at: &mut usize| -> Result<i32, Failed> { Ok(i32::from_be_bytes(be(take(at, 4)?)?)) };
    let dimensions = word(&mut at)?;
    let _has_nulls = word(&mut at)?;
    let _item_oid = word(&mut at)?;
    let count = match dimensions {
        0 => 0,
        1 => {
            let length = word(&mut at)?;
            let _lower_bound = word(&mut at)?;
            usize::try_from(length).map_err(|_| torn())?
        }
        _ => {
            return Err(refuse(format!(
                "{} is an array of {dimensions} dimensions, and a field reads one: select `unnest({})`, or one dimension of it",
                named(name).subject,
                named(name).expression
            )));
        }
    };
    let mut items = Vec::with_capacity(count.min(raw.len()));
    for _ in 0..count {
        let length = word(&mut at)?;
        let value = match usize::try_from(length) {
            Ok(length) => Some(take(&mut at, length)?),
            // -1: NULL.
            Err(_) => None,
        };
        items.push(read(name, item, value)?);
    }
    Ok(items)
}

/// A column read into the shared form. A type Skate doesn't read is a
/// failed query naming the cast that reads it.
fn read(name: &str, ty: &Type, raw: Option<&[u8]>) -> Result<SqlValue, Failed> {
    let Some(raw) = raw else {
        return Ok(SqlValue::Null);
    };
    let refuse = |reason: String| Failed::Query { reason, code: None };
    Ok(match *ty {
        Type::BOOL => SqlValue::Integer(i64::from(raw.first() == Some(&1))),
        Type::INT2 => SqlValue::Integer(i64::from(i16::from_be_bytes(be(raw)?))),
        Type::INT4 => SqlValue::Integer(i64::from(i32::from_be_bytes(be(raw)?))),
        Type::INT8 => SqlValue::Integer(i64::from_be_bytes(be(raw)?)),
        Type::OID => SqlValue::Integer(i64::from(u32::from_be_bytes(be(raw)?))),
        Type::FLOAT4 => SqlValue::Real(f64::from(f32::from_be_bytes(be(raw)?))),
        Type::FLOAT8 => SqlValue::Real(f64::from_be_bytes(be(raw)?)),
        Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME | Type::UNKNOWN | Type::JSON => {
            SqlValue::Text(String::from_utf8_lossy(raw).into_owned())
        }
        Type::JSONB => {
            SqlValue::Text(String::from_utf8_lossy(raw.get(1..).unwrap_or(&[])).into_owned())
        }
        Type::BYTEA => SqlValue::Blob(raw.to_vec()),
        Type::UUID => {
            let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
            if hex.len() != 32 {
                return Err(refuse(
                    "the server sent a UUID of the wrong size".to_string(),
                ));
            }
            SqlValue::Text(format!(
                "{}-{}-{}-{}-{}",
                &hex[0..8],
                &hex[8..12],
                &hex[12..16],
                &hex[16..20],
                &hex[20..32]
            ))
        }
        Type::TIMESTAMPTZ => {
            let micros = i64::from_be_bytes(be(raw)?);
            let since_1970 = micros.checked_add(EPOCH_2000).ok_or_else(|| {
                refuse(format!(
                    "{} is a time outside the range a `Timestamp` holds",
                    named(name).subject
                ))
            })?;
            let text = crate::timestamp::sqlite(since_1970).map_err(|trap| refuse(trap.message))?;
            SqlValue::Text(text)
        }
        Type::TIMESTAMP => {
            return Err(refuse(format!(
                "{} is a `timestamp` without a time zone, which doesn't say which instant it is; read it as one: `{} AT TIME ZONE 'UTC'`",
                named(name).subject,
                named(name).expression
            )));
        }
        Type::NUMERIC => SqlValue::Text(numeric_text(name, raw)?),
        _ => {
            let shown = ty.name();
            return Err(refuse(format!(
                "{} is `{shown}`, which Skate doesn't read yet; cast it in the query, such as `{}::text`",
                named(name).subject,
                named(name).expression
            )));
        }
    })
}

/// A `numeric` written out exactly, or refused when a `decimal` can't
/// hold it (more than 28 decimal places, or 29 digits in all): never rounded.
fn numeric_text(name: &str, raw: &[u8]) -> Result<String, Failed> {
    let refuse = |reason: String| Failed::Query { reason, code: None };
    if raw.len() < 8 {
        return Err(refuse("the server sent a malformed `numeric`".to_string()));
    }
    let word = |at: usize| u16::from_be_bytes([raw[at], raw[at + 1]]);
    let count = usize::from(word(0));
    let weight = i32::from(word(2) as i16);
    let sign = word(4);
    let scale = usize::from(word(6));
    match sign {
        0x0000 | 0x4000 => {}
        _ => {
            return Err(refuse(format!(
                "{} isn't a number a `decimal` holds (`NaN` or infinity)",
                named(name).subject
            )));
        }
    }
    if raw.len() < 8 + 2 * count {
        return Err(refuse("the server sent a malformed `numeric`".to_string()));
    }
    let digit = |i: i32| -> u16 {
        if i < 0 || i as usize >= count {
            0
        } else {
            word(8 + 2 * i as usize)
        }
    };
    let mut whole = String::new();
    if weight < 0 {
        whole.push('0');
    } else {
        for i in 0..=weight {
            if i == 0 {
                whole.push_str(&digit(i).to_string());
            } else {
                whole.push_str(&format!("{:04}", digit(i)));
            }
        }
    }
    let mut fraction = String::new();
    let mut i = weight + 1;
    while fraction.len() < scale {
        fraction.push_str(&format!("{:04}", digit(i)));
        i += 1;
    }
    fraction.truncate(scale);
    let digits = whole.trim_start_matches('0').len() + fraction.len();
    if scale > 28 || digits > 29 {
        return Err(refuse(format!(
            "{} has more digits than a `decimal` holds (28 decimal places, 29 digits); round it in the query, such as `round({}, 2)`",
            named(name).subject,
            named(name).expression
        )));
    }
    let mut text = String::new();
    if sign == 0x4000 {
        text.push('-');
    }
    text.push_str(&whole);
    if !fraction.is_empty() {
        text.push('.');
        text.push_str(&fraction);
    }
    Ok(text)
}

/// A `decimal` as a binary `numeric`.
fn numeric_bytes(value: rust_decimal::Decimal) -> Vec<u8> {
    let scale = value.scale() as usize;
    let mut digits = value.abs().mantissa().to_string();
    if digits.len() <= scale {
        digits = format!("{}{digits}", "0".repeat(scale + 1 - digits.len()));
    }
    let (whole, fraction) = digits.split_at(digits.len() - scale);
    let whole = format!("{}{whole}", "0".repeat((4 - whole.len() % 4) % 4));
    let fraction = format!("{fraction}{}", "0".repeat((4 - fraction.len() % 4) % 4));
    let mut groups: Vec<u16> = whole
        .as_bytes()
        .chunks(4)
        .chain(fraction.as_bytes().chunks(4))
        .map(|chunk| {
            std::str::from_utf8(chunk)
                .unwrap_or("0")
                .parse()
                .unwrap_or(0)
        })
        .collect();
    let mut weight = (whole.len() / 4) as i32 - 1;
    while groups.first() == Some(&0) {
        groups.remove(0);
        weight -= 1;
    }
    while groups.last() == Some(&0) {
        groups.pop();
    }
    if groups.is_empty() {
        weight = 0;
    }
    let negative = value.is_sign_negative() && !value.is_zero();
    let mut out = Vec::with_capacity(8 + 2 * groups.len());
    out.extend_from_slice(&(groups.len() as u16).to_be_bytes());
    out.extend_from_slice(&(weight as i16).to_be_bytes());
    out.extend_from_slice(&(if negative { 0x4000u16 } else { 0 }).to_be_bytes());
    out.extend_from_slice(&(scale as u16).to_be_bytes());
    for group in groups {
        out.extend_from_slice(&group.to_be_bytes());
    }
    out
}

/// A parameter, already in Postgres's binary form for the type the
/// server inferred.
#[derive(Debug)]
enum Param {
    Null,
    Bytes(Vec<u8>),
}

impl ToSql for Param {
    fn to_sql(&self, _: &Type, out: &mut BytesMut) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        match self {
            Param::Null => Ok(IsNull::Yes),
            Param::Bytes(bytes) => {
                out.extend_from_slice(bytes);
                Ok(IsNull::No)
            }
        }
    }

    fn accepts(_: &Type) -> bool {
        true
    }

    to_sql_checked!();
}

fn encode_all(statement: &Statement, values: &[(Value, TypeDesc)]) -> Result<Vec<Param>, Failed> {
    statement
        .params()
        .iter()
        .zip(values)
        .enumerate()
        .map(|(i, (param, (value, ty)))| encode(i + 1, value, ty, param))
        .collect()
}

/// A value as the parameter the server inferred, strictly: no integer to
/// a float, no text to a number. A mismatch names the cast that makes
/// the server take it.
fn encode(n: usize, value: &Value, ty: &TypeDesc, param: &Type) -> Result<Param, Failed> {
    if let (Value::Secret(inner), TypeDesc::Secret(inner_ty)) = (value, ty) {
        return encode(n, &inner.0, inner_ty, param);
    }
    let ty = crate::json::member_of(ty, value).unwrap_or(ty);
    let mismatch = |kind: &str, cast: &str| Failed::Query {
        reason: format!(
            "`${n}` is a `{}` in this query, and the value is a `{kind}`: cast the interpolation, `{{…}}::{cast}`",
            param.name()
        ),
        code: None,
    };
    let bytes = match (value, ty) {
        (Value::Null, _) => return Ok(Param::Null),
        (Value::Int(micros), TypeDesc::Timestamp) => match *param {
            Type::TIMESTAMPTZ => (micros - EPOCH_2000).to_be_bytes().to_vec(),
            Type::TIMESTAMP => {
                return Err(Failed::Query {
                    reason: format!(
                        "`${n}` is a `timestamp` without a time zone, which doesn't say which instant it is; write the column as `timestamptz`, or the interpolation as `{{…}} AT TIME ZONE 'UTC'`"
                    ),
                    code: None,
                });
            }
            _ => return Err(mismatch("Timestamp", "timestamptz")),
        },
        (Value::Bool(b), _) => match *param {
            Type::BOOL => vec![u8::from(*b)],
            _ => return Err(mismatch("boolean", "boolean")),
        },
        (Value::Int(i), _) => match *param {
            Type::INT8 => i.to_be_bytes().to_vec(),
            Type::INT4 => i32::try_from(*i)
                .map_err(|_| mismatch("integer", "bigint"))?
                .to_be_bytes()
                .to_vec(),
            Type::INT2 => i16::try_from(*i)
                .map_err(|_| mismatch("integer", "bigint"))?
                .to_be_bytes()
                .to_vec(),
            _ => return Err(mismatch("integer", "bigint")),
        },
        (Value::Float(f), _) => match *param {
            Type::FLOAT8 => f.to_be_bytes().to_vec(),
            Type::FLOAT4 => (*f as f32).to_be_bytes().to_vec(),
            _ => return Err(mismatch("float", "double precision")),
        },
        (Value::Decimal(d), _) => match *param {
            Type::NUMERIC => numeric_bytes(d.decimal()),
            _ => return Err(mismatch("decimal", "numeric")),
        },
        // A `Json` value, as JSON text (see `pg_statement`).
        (Value::Str(text), TypeDesc::Json) => match *param {
            Type::JSON | Type::TEXT | Type::UNKNOWN => text.as_bytes().to_vec(),
            // `jsonb`'s binary form is its text after a version byte.
            Type::JSONB => [&[1], text.as_bytes()].concat(),
            _ => return Err(mismatch("Json", "jsonb")),
        },
        (Value::Str(_), _) if matches!(*param, Type::JSON | Type::JSONB) => {
            return Err(Failed::Query {
                reason: format!(
                    "`${n}` is a `{}` in this query, and the value is a `string`: bind a `Json`, such as `try Json.decode(Json, text)` for JSON text",
                    param.name()
                ),
                code: None,
            });
        }
        (Value::Str(text), _) => match *param {
            Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME | Type::UNKNOWN => {
                text.as_bytes().to_vec()
            }
            Type::UUID => uuid_bytes(text).ok_or_else(|| Failed::Query {
                reason: format!(
                    "`${n}` is a `uuid` in this query, and `{}` isn't one",
                    text.as_str()
                ),
                code: None,
            })?,
            _ => return Err(mismatch("string", "text")),
        },
        (Value::Bytes(data), _) => match *param {
            Type::BYTEA => data.to_vec(),
            _ => return Err(mismatch("bytes", "bytea")),
        },
        _ => {
            return Err(Failed::Query {
                reason: format!("`${n}`: a value bound that no driver encodes"),
                code: None,
            });
        }
    };
    Ok(Param::Bytes(bytes))
}

fn uuid_bytes(text: &str) -> Option<Vec<u8>> {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    (0..16)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok())
        .collect()
}

/// A timeout as the VM's trap, as SQLite's driver reports one. The
/// cancel sent for it learns where the run logs, for the warning it
/// writes if it fails.
pub(crate) fn timeout(vm: &skate_vm::Vm<'_>) -> Trap {
    if let Some(tell) = CANCELLING.with(|cancelling| cancelling.borrow_mut().take()) {
        let _ = tell.send(vm.log_for_later());
    }
    Trap::new(
        TrapKind::Timeout,
        "the request ran out of time during a database query",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pool keeps as many idle connections to a database as it's
    /// told, each database counted on its own: twenty of twenty-one kept
    /// with twenty allowed (where the old sixteen kept sixteen), and
    /// the one over handed back to be closed. The connections are
    /// numbers here; a real server's are `postgres_pool.rs` in
    /// `skate-serve`.
    #[test]
    fn the_pool_keeps_up_to_its_maximum_for_each_database() {
        let now = Instant::now();
        let mut pool = Vec::new();
        let refused: Vec<u32> = (0..21)
            .filter_map(|n| keep(&mut pool, "a", n, now, 20))
            .collect();
        assert_eq!(refused, [20]);
        assert_eq!(keep(&mut pool, "b", 100, now, 20), None);
        assert_eq!(pool.iter().filter(|idle| idle.url == "a").count(), 20);
        assert_eq!(pool.len(), 21);
    }

    /// The connection kept last is taken first, and only one to the URL
    /// asked for, so under light traffic the same few are reused and the
    /// rest are left to expire.
    #[test]
    fn the_connection_kept_last_is_taken_first() {
        let now = Instant::now();
        let mut pool = Vec::new();
        keep(&mut pool, "a", 1, now, 4);
        keep(&mut pool, "a", 2, now, 4);
        keep(&mut pool, "b", 3, now, 4);
        let taken = |pool: &mut Vec<Idle<u32>>, url| take_latest(pool, url).map(|i| i.connection);
        assert_eq!(taken(&mut pool, "a"), Some(2));
        assert_eq!(taken(&mut pool, "a"), Some(1));
        assert_eq!(taken(&mut pool, "a"), None);
        assert_eq!(taken(&mut pool, "b"), Some(3));
    }

    /// A connection idle longer than five minutes is taken out to be
    /// closed, and one idle just under it stays: the clock is the `now`
    /// each is given, so no test waits five minutes.
    // describes: "std/sql#postgres"
    #[test]
    fn a_connection_idle_past_the_limit_is_taken_to_be_closed() {
        let start = Instant::now();
        let mut pool = Vec::new();
        keep(&mut pool, "a", 1, start, 4);
        keep(&mut pool, "a", 2, start + Duration::from_secs(60), 4);
        let at = |seconds| start + Duration::from_secs(seconds);
        assert_eq!(take_expired(&mut pool, at(300)), Vec::<u32>::new());
        assert_eq!(take_expired(&mut pool, at(301)), [1]);
        assert_eq!(take_expired(&mut pool, at(360)), Vec::<u32>::new());
        assert_eq!(take_expired(&mut pool, at(361)), [2]);
        assert!(pool.is_empty());
    }

    /// A channel's listener is refused a host `skate.toml` doesn't list,
    /// as `Database.configure` is, before anything connects.
    #[test]
    fn a_listener_is_refused_a_host_skate_toml_does_not_list() {
        let Err(reason) = listener("postgres://app@db.example.com/app") else {
            panic!("a listener to a host nobody granted");
        };
        assert_eq!(
            reason,
            "`postgres://db.example.com` isn't in `skate.toml`'s `[network] destinations`, so the program may not connect to it: add `'postgres://db.example.com'` there"
        );
    }

    fn round_trip(text: &str) -> String {
        let value = rust_decimal::Decimal::from_str(text).unwrap();
        numeric_text("n", &numeric_bytes(value)).unwrap_or_else(|_| "refused".to_string())
    }

    /// Witnesses with digits in every group position, a fraction that
    /// isn't a whole group, zero with places, and a negative.
    #[test]
    fn numeric_round_trips_exactly() {
        for text in [
            "0",
            "0.00",
            "1",
            "-1",
            "10000",
            "12345.6789",
            "0.0001",
            "-0.005",
            "99999999.123",
            "1.10",
        ] {
            assert_eq!(round_trip(text), text);
        }
    }

    #[test]
    fn urls_are_checked_before_connecting() {
        assert!(
            check("postgres://u@db.example.com/app?pool=5")
                .unwrap()
                .contains("`pool`")
        );
        assert!(
            check("postgres://u@db.example.com/app?sslmode=prefer")
                .unwrap()
                .contains("falls back")
        );
        assert!(check("postgres://u@db.example.com/app").is_none());
        assert!(check("postgres://u@127.0.0.1/app").is_none());
        assert!(check("postgresql://u@localhost/app?host=%2Ftmp").is_none());
    }

    #[test]
    fn a_url_component_is_decoded() {
        assert_eq!(
            decode_component("/srv/my%20app/ca.pem"),
            "/srv/my app/ca.pem"
        );
        assert_eq!(decode_component("100%"), "100%");
    }

    /// A temporary working directory with `[files]` granted in it, set
    /// for this thread.
    fn granted(read: &[&str], write: &[&str]) -> tempfile::TempDir {
        use skate_config::{FileEntry, FileGrants};
        let entry = |text: &&str| FileEntry {
            path: text.trim_end_matches('/').to_string(),
            folder: text.ends_with('/'),
            at: 0..0,
        };
        let dir = tempfile::tempdir().expect("a folder");
        let grants = FileGrants {
            read: read.iter().map(entry).collect(),
            write: write.iter().map(entry).collect(),
        };
        crate::files::set_files(crate::files::Files::new(&grants, dir.path()), true);
        dir
    }

    /// `sslrootcert` is checked against the disk when it's read, as a
    /// SQLite file is when it's opened: a link that stays inside the
    /// grant is followed, and one that leads out of it is refused.
    #[test]
    #[allow(clippy::disallowed_methods)] // the test's own files
    fn a_root_certificate_through_a_link_out_of_its_grant_is_refused() {
        let dir = granted(&["certs/"], &[]);
        let outside = tempfile::tempdir().expect("another folder");
        let certs = dir.path().join("certs");
        std::fs::create_dir(&certs).expect("certs/");
        std::fs::write(certs.join("ca.pem"), "").expect("a certificate");
        std::fs::write(outside.path().join("ca.pem"), "").expect("another");
        std::os::unix::fs::symlink(certs.join("ca.pem"), certs.join("within.pem")).expect("a link");
        std::os::unix::fs::symlink(outside.path().join("ca.pem"), certs.join("out.pem"))
            .expect("a link");
        let read = |name: &str| {
            crate::tls::config(Some(&certs.join(name).display().to_string()), "sslrootcert")
        };
        assert!(read("ca.pem").is_ok());
        assert!(read("within.pem").is_ok());
        let Err(refused) = read("out.pem") else {
            panic!("a link out of the grant was read")
        };
        assert!(
            refused.contains("but a symbolic link leads out of it"),
            "{refused}"
        );
    }

    /// A socket listening at `path`, counting the connections it gets
    /// (each closed at once, so the client fails fast).
    fn listening(path: &std::path::Path) -> Arc<std::sync::atomic::AtomicUsize> {
        let listener = std::os::unix::net::UnixListener::bind(path).expect("a socket");
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = count.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                drop(stream);
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
        count
    }

    /// A Unix socket is checked against the disk before connecting: a
    /// link that stays inside the grant is followed (as `/tmp` is on
    /// macOS), and one that leads out of it is refused without
    /// connecting to what it leads to.
    #[test]
    #[allow(clippy::disallowed_methods)] // the test's own folders
    fn a_socket_through_a_link_out_of_its_grant_is_refused() {
        // A socket's name starts with `.`, which a folder entry doesn't
        // reach, so each is named.
        let dir = granted(
            &[],
            &[
                "pg/real/.s.PGSQL.5432",
                "pg/within/.s.PGSQL.5432",
                "pg/out/.s.PGSQL.5432",
            ],
        );
        let outside = tempfile::tempdir().expect("another folder");
        let pg = dir.path().join("pg");
        std::fs::create_dir(&pg).expect("pg/");
        std::fs::create_dir(pg.join("real")).expect("pg/real/");
        let inside = listening(&pg.join("real/.s.PGSQL.5432"));
        let elsewhere = listening(&outside.path().join(".s.PGSQL.5432"));
        std::os::unix::fs::symlink(pg.join("real"), pg.join("within")).expect("a link");
        std::os::unix::fs::symlink(outside.path(), pg.join("out")).expect("a link");
        let url = |folder: &str| {
            format!(
                "postgres://u@{}/app",
                pg.join(folder).display().to_string().replace('/', "%2F")
            )
        };
        let deadline = || Some(Instant::now() + Duration::from_secs(5));
        let Err(refused) = open(&url("out"), deadline()) else {
            panic!("connected through a link out of the grant")
        };
        assert!(
            refused.contains("but a symbolic link leads out of it"),
            "{refused}"
        );
        assert!(open(&url("within"), deadline()).is_err(), "no server there");
        let seen = |count: &std::sync::atomic::AtomicUsize| {
            let until = Instant::now() + Duration::from_secs(5);
            while count.load(std::sync::atomic::Ordering::SeqCst) == 0 && Instant::now() < until {
                std::thread::yield_now();
            }
            count.load(std::sync::atomic::Ordering::SeqCst)
        };
        assert_eq!(seen(&inside), 1, "the link inside the grant is followed");
        assert_eq!(
            elsewhere.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "nothing reached the socket outside"
        );
    }

    /// A log whose lines a test can read.
    fn captured() -> (Arc<skate_log::Log>, Arc<Mutex<Vec<u8>>>) {
        #[derive(Clone)]
        struct Shared(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Shared {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let written = Arc::new(Mutex::new(Vec::new()));
        let log = skate_log::Log::to(
            Box::new(Shared(Arc::clone(&written))),
            skate_log::Level::Info,
        );
        (Arc::new(log), written)
    }

    /// A cancel the server never answers is given up after its time,
    /// and says so, as a warning with the run's reference, where the run
    /// logged; one that's answered says nothing. The nearest wrong
    /// answer, the cancel dropped in silence, writes nothing either way.
    #[test]
    fn a_cancel_that_fails_says_so_where_the_run_logged() {
        let (log, written) = captured();
        let reference = skate_log::Reference::new();
        let (tell, told) = mpsc::channel();
        tell.send((Arc::clone(&log), Some(reference.clone())))
            .unwrap();
        let unanswered = std::future::pending::<Result<(), tokio_postgres::Error>>();
        cancel_in_background(unanswered, Duration::from_millis(50), told, |reason| {
            not_cancelled("postgres://app@db.internal/app", &reason)
        })
        .expect("a thread")
        .join()
        .unwrap();
        let text = String::from_utf8(written.lock().unwrap().clone()).unwrap();
        assert!(text.contains("warning"), "{text}");
        assert!(text.contains(reference.as_str()), "{text}");
        assert!(
            text.contains("a query that ran out of time may still be running on postgres://app@db.internal/app"),
            "{text}"
        );
        assert!(
            text.contains("cancelling it failed (the server didn't answer within 50ms)"),
            "{text}"
        );

        let (log, written) = captured();
        let (tell, told) = mpsc::channel();
        tell.send((log, None)).unwrap();
        let answered = std::future::ready(Ok::<(), tokio_postgres::Error>(()));
        cancel_in_background(answered, Duration::from_millis(50), told, |reason| reason)
            .expect("a thread")
            .join()
            .unwrap();
        assert!(written.lock().unwrap().is_empty());
    }
}
