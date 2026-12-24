//! Sessions on WebSocket connections in real servers (decisions:
//! *WebSockets and pub/sub*, 5, 6, 8, 9, and 32; `@skate.session.sk8`):
//!
//! - two servers on one Redis: a sign-out on one closes the visitor's
//!   connection held by the other with 3000, and leaves another
//!   visitor's open. The app has no code of its own for this;
//! - a sign-out while the channel's Redis is down: it still signs out
//!   and closes this server's connections, with a warning;
//! - two servers on one Postgres with no `endedChannel`: the other's
//!   connection closes at its next check and not before, and the server
//!   says once why;
//! - a read that records a use while a request changes the session on
//!   another worker: the read doesn't undo the change.
//!
//! The language side, under a test's client and clock, is
//! `corpus/features/session_connections`.
//!
//! Redis and Postgres are throwaway servers started here, as in
//! `channels.rs` and `postgres_channels.rs`, from `SKATE_TEST_REDIS_BIN`
//! and `SKATE_TEST_POSTGRES_BIN` (or `PATH`, and `pg_config --bindir`).
//! Without them those tests are skipped with a message, and
//! `SKATE_TEST_REDIS=required` or `SKATE_TEST_POSTGRES=required` makes
//! that a failure.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod client;

use client::{address, socket_in, wait_up_to};

// ---- throwaway servers ----

/// Straight to the terminal: the test harness captures `eprintln!`, and
/// a skip nobody sees is how a feature goes untested.
fn shout(text: &str) {
    let _ = std::io::stderr().write_all(text.as_bytes());
}

/// The directory holding all of `programs`: from `variable`, or else
/// `pg_config --bindir` when `postgres`, or else `PATH`. `None` after
/// with a message saying what's skipped, or a failure when `required` is set.
fn bin_dir(programs: &[&str], variable: &str, required: &str, what: &str) -> Option<PathBuf> {
    let has = |dir: &Path| programs.iter().all(|p| dir.join(p).is_file());
    let found = if let Some(dir) = std::env::var_os(variable).map(PathBuf::from) {
        has(&dir).then_some(dir)
    } else {
        let from_pg_config = (programs.contains(&"initdb"))
            .then(|| Command::new("pg_config").arg("--bindir").output().ok())
            .flatten()
            .filter(|out| out.status.success())
            .map(|out| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
            .filter(|dir| has(dir));
        from_pg_config
            .or_else(|| std::env::split_paths(&std::env::var_os("PATH")?).find(|dir| has(dir)))
    };
    if found.is_none() {
        let banner = format!(
            "\n\n==============================================================\n  \
             SESSION CONNECTION TESTS ON {what} SKIPPED: no {}.\n  \
             Looked in ${variable} and $PATH.\n  \
             Sessions on connections are NOT being tested on {what}.\n\
             ==============================================================\n\n",
            programs.join(", ")
        );
        assert!(
            !std::env::var(required).is_ok_and(|v| v == "required"),
            "{required}=required:{banner}"
        );
        shout(&banner);
    }
    found
}

/// A server started by `/bin/sh` running `script` with `args`, stopped
/// when the supervising shell's stdin closes: when this is dropped, or
/// when the test process ends however it ends.
struct Supervised {
    supervisor: Child,
}

impl Supervised {
    fn start(script: &str, args: &[&str]) -> Supervised {
        let supervisor = Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .arg("sh")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Supervised { supervisor }
    }
}

impl Drop for Supervised {
    fn drop(&mut self) {
        drop(self.supervisor.stdin.take());
        let _ = self.supervisor.wait();
    }
}

/// Waits for `file` to say `ready`, given in lowercase, in any case: for
/// a Unix socket, Redis 7.0 writes "now ready" and later ones "Ready".
fn wait_for_file(file: &Path, ready: &str, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let log = std::fs::read_to_string(file).unwrap_or_default();
        if log.to_lowercase().contains(ready) {
            return;
        }
        assert!(Instant::now() < deadline, "{what} didn't start:\n{log}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A scratch directory of this test process's own, under `/tmp`, a new
/// one each time: a Unix socket's path in it must fit in 103 bytes,
/// which the system's temporary directory on macOS leaves no room for.
fn scratch(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = PathBuf::from(format!("/tmp/skate-sc-{}-{n}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A `redis-server` on a Unix socket, with no TCP port.
struct Redis {
    socket: PathBuf,
    _server: Supervised,
}

impl Redis {
    fn start() -> Option<Redis> {
        let bin = bin_dir(
            &["redis-server"],
            "SKATE_TEST_REDIS_BIN",
            "SKATE_TEST_REDIS",
            "REDIS",
        )?;
        let dir = scratch("redis");
        let script = r#"
"$1/redis-server" --port 0 --unixsocket "$2/redis.sock" --unixsocketperm 700 --save "" --appendonly no --dir "$2" --logfile "$2/log" 2>"$2/err" &
redis=$!
trap '' INT TERM HUP
read _ || true
kill "$redis" 2>/dev/null
wait "$redis" 2>/dev/null
rm -rf "$2"
"#;
        let server = Supervised::start(script, &[bin.to_str().unwrap(), dir.to_str().unwrap()]);
        wait_for_file(&dir.join("log"), "ready to accept connections", "Redis");
        Some(Redis {
            socket: dir.join("redis.sock"),
            _server: server,
        })
    }

    /// The URL a program reaches it by.
    fn url(&self) -> String {
        format!("unix://{}", self.socket.display())
    }
}

/// A throwaway Postgres, its own for the one test that uses it, on a
/// Unix socket in `dir`, with no TCP port.
struct Postgres {
    dir: PathBuf,
    _server: Supervised,
}

/// The port in the name of Postgres's socket, `.s.PGSQL.5432`: nothing
/// binds it, since the server listens on no TCP address.
const POSTGRES_PORT: u16 = 5432;

impl Postgres {
    fn start() -> Option<Postgres> {
        let bin = bin_dir(
            &["initdb", "postgres", "psql"],
            "SKATE_TEST_POSTGRES_BIN",
            "SKATE_TEST_POSTGRES",
            "POSTGRES",
        )?;
        let dir = scratch("postgres");
        let out = Command::new(bin.join("initdb"))
            .args([
                "-U",
                "skate",
                "-A",
                "trust",
                "--no-sync",
                "-E",
                "UTF8",
                "--locale=C",
                "-D",
            ])
            .arg(dir.join("data"))
            .output()
            .expect("initdb runs");
        assert!(
            out.status.success(),
            "initdb: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let script = r#"
"$1/postgres" -D "$2/data" -c listen_addresses= -c port="$3" -c unix_socket_directories="$2" -c fsync=off -c synchronous_commit=off -c full_page_writes=off >"$2/log" 2>&1 &
pg=$!
trap '' INT TERM HUP
read _ || true
kill -QUIT "$pg" 2>/dev/null
wait "$pg" 2>/dev/null
rm -rf "$2"
"#;
        let server = Supervised::start(
            script,
            &[
                bin.to_str().unwrap(),
                dir.to_str().unwrap(),
                &POSTGRES_PORT.to_string(),
            ],
        );
        wait_for_file(&dir.join("log"), "ready to accept connections", "Postgres");
        Some(Postgres {
            dir,
            _server: server,
        })
    }

    /// The URL a program reaches it by: its socket's directory as the
    /// host.
    fn url(&self) -> String {
        format!(
            "postgres://skate@{}:{POSTGRES_PORT}/postgres",
            self.dir.display().to_string().replace('/', "%2F")
        )
    }
}

// ---- the app ----

/// The app the tests serve. `STORE` is the expression that makes its
/// `SessionStore<Visitor>`, with `cache` (a `Redis` on `REDIS`) and `db`
/// (a `Database` on `DATABASE`) in scope.
///
/// - `POST /signin?name=N` signs in as `N`, under a new identifier;
///   `POST /signout` signs out; `POST /bump` adds one to the count.
/// - `GET /whoami` answers `name count`, or `nobody`; with `?slow=1`, its
///   backend's next load takes 400 ms after it has read the session.
/// - `GET /socket?tag=T` is a guarded connection: `who` is answered
///   with the session's name, read then, and its close is logged as
///   `closed T CODE REASON`.
const APP: &str = "import @skate.channel [Channel];
import @skate.http [Application, Request, Response, Routes];
import @skate.http.websocket [Closed, WebSocket, WebSocketHandler];
import @skate.lock [Lock];
import @skate.log [log];
import @skate.process [Shared];
import @skate.redis [Redis];
import @skate.session [SessionBackend, SessionStore];
import @skate.sql [Database];
import @skate.timestamp [Duration, Timestamp];

type Visitor = { name: string, count: integer };

// A backend that can be made slow, once, between reading a session and
// handing it back: the window a read's recorded use used to fall in.
type Slow extends SessionBackend = { inner: SessionBackend, slow: Shared<boolean> };

export constant load = (self: Slow, key: string): Result<string | null, Error> => {
    constant text = try self.inner.load(key);
    if (self.slow.get()) {
        self.slow.set(false);
        constant until = Timestamp.now() + Duration.fromMilliseconds(400);
        while (Timestamp.now() < until) {}
    }
    return ok(text);
};

export constant save = (self: Slow, key: string, text: string, expires: Timestamp): Result<void, Error> =>
    self.inner.save(key, text, expires);

export constant remove = (self: Slow, key: string): Result<void, Error> => self.inner.remove(key);

export constant removeExpired = (self: Slow, at: Timestamp): Result<void, Error> =>
    self.inner.removeExpired(at);

export constant lock = (self: Slow, key: string, wait: Duration): Result<Lock, Error> =>
    self.inner.lock(key, wait);

constant cache = Redis.configure('REDIS') ?? panic('configured');
constant db = Database.configure('DATABASE') ?? panic('configured');
constant slow = Shared.create(false);

constant sessions = STORE ?? panic('created');

type Context = { sessions: SessionStore<Visitor> };

constant tagOf = (socket: WebSocket): string => socket.request.url.query.get('tag') ?? '';

constant said = (socket: WebSocket, state: {}, text: string, context: Context): Result<{}, Error> => {
    constant visitor = try context.sessions.read(socket.request);
    try socket.sendText(visitor?.name ?? 'nobody');
    return ok(state);
};

constant gone = (socket: WebSocket, state: {}, closed: Closed, context: Context): Result<void, Error> => {
    log('info', `closed {tagOf(socket)} {closed.code} {closed.reason}`);
    return ok();
};

constant chat = WebSocketHandler.create(onTextMessage = said, onClose = gone);

constant join = (request: Request, response: Response, context: Context): Result<Response, Error> =>
    response.upgrade(request, context.sessions.guard(chat), context);

constant signIn = (request: Request, response: Response, context: Context): Result<Response, Error> => {
    constant session = try context.sessions.lock(request);
    constant name = request.url.query.get('name') ?? '';
    return session.save(response.setText('in'), Visitor({ name, count: 0 }), renew = true);
};

constant signOut = (request: Request, response: Response, context: Context): Result<Response, Error> => {
    constant session = try context.sessions.lock(request);
    return session.remove(response.setText('out'));
};

constant bump = (request: Request, response: Response, context: Context): Result<Response, Error> =>
    context.sessions.update(request, response.setText('bumped'), (current) =>
        Visitor({ name: current?.name ?? '', count: (current?.count ?? 0) + 1 }));

constant whoAmI = (request: Request, response: Response, context: Context): Result<Response, Error> => {
    slow.set(request.url.query.get('slow') == '1');
    constant visitor = try context.sessions.read(request);
    return ok(response.setText((visitor is null) ? 'nobody' : `{visitor.name} {visitor.count}`));
};

constant pages = Routes.create(Context)
    .add('GET', '/socket', join)
    .add('POST', '/signin', signIn)
    .add('POST', '/signout', signOut)
    .add('POST', '/bump', bump)
    .add('GET', '/whoami', whoAmI)
    .finish();

constant respond = (request: Request, response: Response, context: Context): Response =>
    pages.dispatch(request, response, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond, context = Context({ sessions }));
";

/// A project in a new temporary directory, listening on a Unix socket
/// there, serving `APP` with `store`, on the Redis and the database
/// given.
struct Project {
    dir: tempfile::TempDir,
    socket: PathBuf,
}

impl Project {
    fn new(store: &str, redis: &str, database: &str) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let project = Project {
            socket: socket_in(dir.path()),
            dir,
        };
        // A socket is granted as a file the program writes to; a server
        // on the network, as a destination.
        let mut files = vec!["'sessions.sqlite'".to_string()];
        let mut destinations = Vec::new();
        match redis.strip_prefix("unix://") {
            Some(socket) => files.push(format!("'{socket}'")),
            None => destinations.push(format!("'{redis}'")),
        }
        if let Some(rest) = database.strip_prefix("postgres://") {
            let place = rest.split('/').next().unwrap().rsplit('@').next().unwrap();
            let (host, port) = place.rsplit_once(':').unwrap();
            match host.strip_prefix("%2F") {
                Some(folder) => {
                    files.push(format!("'/{}/.s.PGSQL.{port}'", folder.replace("%2F", "/")))
                }
                None => destinations.push(format!("'postgres://{place}'")),
            }
        }
        std::fs::create_dir_all(project.dir.path().join("src")).unwrap();
        std::fs::write(
            project.dir.path().join("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n\n[http]\nhosts = ['test', 't', 'app.example.com', '127.0.0.1']\n\n[files]\nwrite = [{}]\n\n[network]\ndestinations = [{}]\n\n[profiles.production.server]\naddress = '{}'\nworkers = 4\n",
                skate_config::read_current_minor(),
                files.join(", "),
                destinations.join(", "),
                address(&project.socket)
            ),
        )
        .unwrap();
        std::fs::write(
            project.dir.path().join("src/index.sk8"),
            APP.replace("STORE", store)
                .replace("REDIS", redis)
                .replace("DATABASE", database),
        )
        .unwrap();
        project
    }

    /// `skate serve` in the foreground, in the project's directory (where
    /// `sessions.sqlite` is), once it's listening. The server keeps the
    /// directory until it's dropped.
    fn serve(self) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg(self.dir.path())
            .current_dir(self.dir.path())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let log = Arc::new(Mutex::new(String::new()));
        let server = Server {
            child,
            log: Arc::clone(&log),
            socket: self.socket.clone(),
            _dir: self.dir,
        };
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                log.lock().unwrap().push_str(&format!("{line}\n"));
            }
        });
        server.wait_for("listening on ");
        server
    }
}

/// A server in the foreground, its log read as it's written.
struct Server {
    child: Child,
    log: Arc<Mutex<String>>,
    socket: PathBuf,
    _dir: tempfile::TempDir,
}

impl Server {
    fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    /// Waits for a line containing `text`, and gives it.
    fn wait_for(&self, text: &str) -> String {
        let started = Instant::now();
        loop {
            if let Some(found) = self.log().lines().find(|line| line.contains(text)) {
                return found.to_string();
            }
            assert!(
                started.elapsed() < WAIT,
                "timed out waiting for a line with {text:?}:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// How many lines contain `text`.
    fn count(&self, text: &str) -> usize {
        self.log()
            .lines()
            .filter(|line| line.contains(text))
            .count()
    }

    /// Asks with `cookie`; the status, the cookie the response sets (its
    /// `name=value`), and the body.
    fn ask(&self, method: &str, target: &str, cookie: &str) -> (u16, String, String) {
        ask(&self.socket, method, target, cookie)
    }

    /// Signs in as `name` on this server, and gives the cookie.
    fn sign_in(&self, name: &str) -> String {
        let (status, cookie, body) = self.ask("POST", &format!("/signin?name={name}"), "");
        assert_eq!((status, body.as_str()), (200, "in"), "{}", self.log());
        cookie
    }

    /// A guarded connection, tagged `tag`, carrying `cookie`.
    fn connect(&self, tag: &str, cookie: &str) -> Socket {
        Socket::open(&self.socket, &format!("/socket?tag={tag}"), cookie)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// How long to wait for what a server does.
const WAIT: Duration = Duration::from_secs(20);

fn ask(socket: &Path, method: &str, target: &str, cookie: &str) -> (u16, String, String) {
    let mut stream = UnixStream::connect(socket).unwrap();
    let cookie = if cookie.is_empty() {
        String::new()
    } else {
        format!("Cookie: {cookie}\r\n")
    };
    write!(
        stream,
        "{method} {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\n{cookie}Connection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response[9..12].parse().unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let set = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(": ")?;
            name.eq_ignore_ascii_case("set-cookie")
                .then(|| value.split(';').next().unwrap_or_default().to_string())
        })
        .unwrap_or_default();
    (status, set, body.to_string())
}

// ---- a WebSocket client, frame by frame ----

const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
const TEXT: u8 = 0x1;
const CLOSE: u8 = 0x8;
const MASK: [u8; 4] = [0x37, 0xfa, 0x21, 0x3d];

/// A frame as the server sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Frame {
    opcode: u8,
    payload: Vec<u8>,
}

struct Socket {
    stream: UnixStream,
}

impl Socket {
    /// Opens a connection to `path` carrying `cookie`, past its 101.
    fn open(socket: &Path, path: &str, cookie: &str) -> Socket {
        let mut stream = UnixStream::connect(socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let cookie = if cookie.is_empty() {
            String::new()
        } else {
            format!("Cookie: {cookie}\r\n")
        };
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {KEY}\r\n{cookie}\r\n"
        )
        .unwrap();
        let mut head = Vec::new();
        let mut byte = [0];
        while !head.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        Socket { stream }
    }

    fn text(&mut self, text: &str) {
        let payload = text.as_bytes();
        let mut out = vec![0x80 | TEXT, 0x80 | payload.len() as u8];
        out.extend(MASK);
        out.extend(payload.iter().enumerate().map(|(i, b)| b ^ MASK[i % 4]));
        self.stream.write_all(&out).unwrap();
    }

    /// The next frame, waiting up to `wait`.
    fn frame_within(&mut self, wait: Duration) -> Option<Frame> {
        wait_up_to(&self.stream, wait);
        let mut head = [0u8; 2];
        match self.stream.read(&mut head[..1]) {
            Ok(0) => return None,
            Ok(_) => {}
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                return None;
            }
            Err(error) => panic!("{error}"),
        }
        wait_up_to(&self.stream, Duration::from_secs(5));
        self.stream.read_exact(&mut head[1..]).unwrap();
        let length = match head[1] & 0x7f {
            126 => {
                let mut n = [0; 2];
                self.stream.read_exact(&mut n).unwrap();
                u16::from_be_bytes(n) as usize
            }
            n => n as usize,
        };
        let mut payload = vec![0; length];
        self.stream.read_exact(&mut payload).unwrap();
        Some(Frame {
            opcode: head[0] & 0x0f,
            payload,
        })
    }

    /// The answer to `who`.
    fn who(&mut self) -> String {
        self.text("who");
        let frame = self
            .frame_within(Duration::from_secs(5))
            .expect("an answer within five seconds");
        assert_eq!(frame.opcode, TEXT, "{frame:?}");
        String::from_utf8(frame.payload).unwrap()
    }

    /// The close the server sends within `wait`, with no message before
    /// it: its code and reason.
    fn closed_within(&mut self, wait: Duration) -> (u16, String) {
        let frame = self
            .frame_within(wait)
            .unwrap_or_else(|| panic!("no close within {wait:?}"));
        assert_eq!(frame.opcode, CLOSE, "{frame:?}");
        let code = u16::from_be_bytes([frame.payload[0], frame.payload[1]]);
        (
            code,
            String::from_utf8(frame.payload[2..].to_vec()).unwrap(),
        )
    }
}

fn ended() -> (u16, String) {
    (3000, "session ended".to_string())
}

// ---- the tests ----

/// Two servers on one Redis, the store announcing ended sessions on a
/// channel there: Ann signs out on A, and her connection on B closes
/// with 3000, its `onClose` running there, while Bob's on B stays open
/// and still reads his session (decisions 8 and 32).
#[test]
fn a_sign_out_on_one_server_closes_the_connection_another_holds() {
    let Some(redis) = Redis::start() else { return };
    let url = redis.url();
    let store = "SessionStore.create(Visitor, SessionBackend.fromRedis(cache), endedChannel = try Channel.configure(cache, 'skate:session-ended'))";
    let a = Project::new(store, &url, "sqlite::memory:").serve();
    let b = Project::new(store, &url, "sqlite::memory:").serve();
    let ann = a.sign_in("Ann");
    let bob = a.sign_in("Bob");
    let mut ann_on_b = b.connect("ann", &ann);
    let mut bob_on_b = b.connect("bob", &bob);
    // One store, two processes: B reads what A saved.
    assert_eq!(ann_on_b.who(), "Ann");
    assert_eq!(bob_on_b.who(), "Bob");

    let (status, _, body) = a.ask("POST", "/signout", &ann);
    assert_eq!((status, body.as_str()), (200, "out"));
    assert_eq!(ann_on_b.closed_within(Duration::from_secs(5)), ended());
    b.wait_for("closed ann 3000 session ended");
    assert_eq!(bob_on_b.who(), "Bob");
    assert_eq!(b.count("closed bob"), 0, "{}", b.log());
    // Signed out everywhere: A doesn't know Ann either.
    assert_eq!(a.ask("GET", "/whoami", &ann).2, "nobody");
}

/// Sessions on Redis announce nowhere unless the store is given a
/// channel, as on any other backend (decisions: *Storage backends in
/// the std*): B says so as it first watches a connection, and Ann's
/// connection there stays open after she signs out on A, until its next
/// check.
// describes: "@skate.session.sk8"
#[test]
fn sessions_on_redis_announce_nowhere_without_a_channel() {
    let Some(redis) = Redis::start() else { return };
    let url = redis.url();
    let store = "SessionStore.create(Visitor, SessionBackend.fromRedis(cache))";
    let a = Project::new(store, &url, "sqlite::memory:").serve();
    let b = Project::new(store, &url, "sqlite::memory:").serve();
    let ann = a.sign_in("Ann");
    let mut ann_on_b = b.connect("ann", &ann);
    assert_eq!(ann_on_b.who(), "Ann");
    b.wait_for("sessions: connections are closed when a session ends in this process only");
    let (status, _, body) = a.ask("POST", "/signout", &ann);
    assert_eq!((status, body.as_str()), (200, "out"));
    // Still open, and still asking: the session's gone, so `who` says
    // nobody rather than the socket closing.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(b.count("closed ann"), 0, "{}", b.log());
    assert_eq!(ann_on_b.who(), "nobody");
}

/// The channel's Redis is stopped when Ann signs out (the sessions are
/// in a SQLite file, so the sign-out itself can work): the response is
/// still the sign-out, this server's connection still closes with 3000,
/// and a warning says the others will close at their next check
/// (decision 8).
#[test]
fn a_sign_out_with_the_channel_down_still_signs_out_and_closes_here() {
    let Some(redis) = Redis::start() else { return };
    let url = redis.url();
    let store = "SessionStore.create(Visitor, SessionBackend.fromDatabase(db), endedChannel = try Channel.configure(cache, 'session_ended'))";
    let server = Project::new(store, &url, "sqlite:sessions.sqlite").serve();
    let ann = server.sign_in("Ann");
    let mut socket = server.connect("ann", &ann);
    assert_eq!(socket.who(), "Ann");

    drop(redis);
    let (status, cookie, body) = server.ask("POST", "/signout", &ann);
    assert_eq!((status, body.as_str()), (200, "out"), "{}", server.log());
    assert!(cookie.ends_with('='), "the cookie is expired: {cookie}");
    assert_eq!(socket.closed_within(Duration::from_secs(5)), ended());
    let warning = server.wait_for("sessions: a session ended");
    assert!(warning.contains(" warning "), "{warning}");
    assert!(
        warning.contains("its connections in other processes close at their next check, within the hour, since telling them failed: publishing to the channel `session_ended` failed"),
        "{warning}"
    );
}

/// Two servers on one Postgres, the store given no `endedChannel`: Ann
/// signs out on A, and her connection on B stays open until B's next
/// check (a tenth of `idle`, 6 s, after it opened), then closes with
/// 3000. B said once, as it first watched a connection, that ended
/// sessions reach only this process, and how to reach the others
/// (decision 32).
#[test]
fn without_an_ended_channel_another_server_closes_at_its_next_check() {
    let Some(pg) = Postgres::start() else { return };
    let database = pg.url();
    let store = "SessionStore.create(Visitor, SessionBackend.fromDatabase(db), idle = Duration.fromMinutes(1))";
    // A Redis destination nothing uses, for the template's `cache`.
    let unused = "redis://127.0.0.1:1";
    let a = Project::new(store, unused, &database).serve();
    let b = Project::new(store, unused, &database).serve();
    let ann = a.sign_in("Ann");
    let mut socket = b.connect("ann", &ann);
    let opened = Instant::now();
    assert_eq!(socket.who(), "Ann");
    let told = "sessions: connections are closed when a session ends in this process only (give SessionStore.create an endedChannel to reach the others)";
    b.wait_for(told);

    assert_eq!(a.ask("POST", "/signout", &ann).2, "out");
    // Not before the check: nothing for the first three seconds.
    let quiet = Duration::from_secs(3).saturating_sub(opened.elapsed());
    assert_eq!(socket.frame_within(quiet), None);
    assert_eq!(socket.closed_within(Duration::from_secs(10)), ended());
    let closed_after = opened.elapsed();
    assert!(
        closed_after >= Duration::from_millis(5500),
        "closed after {closed_after:?}, before the check"
    );
    // Said once, and only by the server that watched a connection.
    let mut other = b.connect("again", &a.sign_in("Bob"));
    assert_eq!(other.who(), "Bob");
    assert_eq!(b.count(told), 1, "{}", b.log());
    assert_eq!(a.count(told), 0, "{}", a.log());
}

/// A read that records a use (`idle` is a second, so one is due after a
/// tenth of it) reads the session, then is held up 400 ms before it would
/// record it. Meanwhile a request on another worker changes the session:
/// the count goes to 1. The read used to save what it had read, with the
/// new time, and put the count back to 0; now it records the use under
/// the session's lock, reading the session again, and the count stays 1
/// (decision 9).
#[test]
fn a_read_that_records_a_use_keeps_a_change_made_meanwhile() {
    let store = "SessionStore.create(Visitor, Slow({ inner: SessionBackend.fromDatabase(db), slow }), idle = Duration.fromSeconds(1))";
    let server = Project::new(store, "redis://127.0.0.1:1", "sqlite:sessions.sqlite").serve();
    let ann = server.sign_in("Ann");
    std::thread::sleep(Duration::from_millis(150));
    let reader = {
        let socket = server.socket.clone();
        let ann = ann.clone();
        std::thread::spawn(move || ask(&socket, "GET", "/whoami?slow=1", &ann).2)
    };
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(server.ask("POST", "/bump", &ann).2, "bumped");
    // The read's view is from before the change.
    assert_eq!(reader.join().unwrap(), "Ann 0");
    assert_eq!(
        server.ask("GET", "/whoami", &ann).2,
        "Ann 1",
        "{}",
        server.log()
    );
}
