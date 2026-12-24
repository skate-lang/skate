//! A server's pool of Postgres connections, on a real Postgres
//! (`std/sql#postgres`):
//!
//! - it keeps as many idle connections as the server has workers, so
//!   twenty workers busy at once reuse their twenty connections, where a
//!   pool of sixteen would open new ones each time;
//! - a connection that Postgres closed while it was in the pool is
//!   replaced before the request's first statement, so the statement
//!   doesn't fail;
//! - a connection lost once a statement was sent is never retried;
//! - a connection goes back to the pool reset, so neither a plain `SET`
//!   nor a transaction left open reaches the next request.
//!
//! `skate-test`'s `postgres.rs`, which can see the pool, tests that a
//! connection whose reset fails is closed, not pooled. A unit test in
//! `skate-std`'s `postgres.rs`, which can move the pool's clock, tests
//! how long an idle connection is kept.
//!
//! The server is a throwaway one, shared by the tests (each connects as
//! an `application_name` of its own), as in `postgres_channels.rs`:
//! `initdb` into a temporary directory, from the directory
//! `SKATE_TEST_POSTGRES_BIN` names (otherwise `pg_config --bindir`, then
//! `PATH`), with `psql` from the same directory for what the tests look
//! at from outside the program. Without one the tests are skipped
//! with a message, and `SKATE_TEST_POSTGRES=required` makes that a
//! failure.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

mod client;

use client::{address, socket_in};

// ---- a throwaway Postgres ----

/// Straight to the terminal: the test harness captures `eprintln!`, and
/// a skip nobody sees is how a feature goes untested.
fn shout(text: &str) {
    let _ = std::io::stderr().write_all(text.as_bytes());
}

fn bin_dir() -> Option<PathBuf> {
    let has = |dir: &Path| {
        ["initdb", "postgres", "psql"]
            .iter()
            .all(|p| dir.join(p).is_file())
    };
    if let Some(dir) = std::env::var_os("SKATE_TEST_POSTGRES_BIN").map(PathBuf::from) {
        return has(&dir).then_some(dir);
    }
    if let Ok(out) = Command::new("pg_config").arg("--bindir").output()
        && out.status.success()
    {
        let dir = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        if has(&dir) {
            return Some(dir);
        }
    }
    std::env::split_paths(&std::env::var_os("PATH")?).find(|dir| has(dir))
}

/// The throwaway server: the directory its socket is in, and where
/// `psql` is.
struct Postgres {
    dir: PathBuf,
    bin: PathBuf,
    _supervisor: Mutex<Supervised>,
}

/// The port in the name of Postgres's socket, `.s.PGSQL.5432`: nothing
/// binds it, since the server listens on no TCP address.
const PORT: u16 = 5432;

/// The shell that runs the server: stopped, with the server, when this
/// is dropped (its pipe closes) or when the test process ends.
struct Supervised(Child);

impl Drop for Supervised {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

/// The server the tests share, or `None` after a message that they
/// are skipped.
fn postgres() -> Option<&'static Postgres> {
    static SERVER: OnceLock<Option<Postgres>> = OnceLock::new();
    SERVER.get_or_init(start).as_ref()
}

fn start() -> Option<Postgres> {
    let Some(bin) = bin_dir() else {
        let required = std::env::var("SKATE_TEST_POSTGRES").is_ok_and(|v| v == "required");
        let banner = "\n\n==============================================================\n  \
             POSTGRES POOL TESTS SKIPPED: no `initdb`, `postgres` and `psql`.\n  \
             Looked in $SKATE_TEST_POSTGRES_BIN, `pg_config --bindir` and $PATH.\n  \
             The connection pool is NOT being tested against Postgres by this run.\n\
             ==============================================================\n\n";
        assert!(!required, "SKATE_TEST_POSTGRES=required:{banner}");
        shout(banner);
        return None;
    };
    // Under `/tmp`: a Unix socket's path must fit in 103 bytes, which the
    // system's temporary directory on macOS leaves no room for.
    let dir = PathBuf::from(format!("/tmp/skate-pg-pool-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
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
    // Its stdin is this process's pipe: when this process ends, `read`
    // returns, and the server is stopped and its directory removed.
    let script = r#"
"$1/postgres" -D "$2/data" -c listen_addresses= -c port="$3" -c unix_socket_directories="$2" -c fsync=off -c synchronous_commit=off -c full_page_writes=off >"$2/log" 2>&1 &
pg=$!
trap '' INT TERM HUP
read _ || true
kill -QUIT "$pg" 2>/dev/null
wait "$pg" 2>/dev/null
rm -rf "$2"
"#;
    let supervisor = Supervised(
        Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .arg("sh")
            .arg(&bin)
            .arg(&dir)
            .arg(PORT.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the supervising shell starts"),
    );
    let log = dir.join("log");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        if text.contains("ready to accept connections") {
            return Some(Postgres {
                dir,
                bin,
                _supervisor: Mutex::new(supervisor),
            });
        }
        assert!(Instant::now() < deadline, "Postgres didn't start:\n{text}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Postgres {
    /// The URL a project connects with, on the server's socket, as
    /// `name` (its `application_name`, so a test can count its own
    /// connections).
    fn url(&self, name: &str) -> String {
        format!(
            "postgres://skate@{}:{PORT}/postgres?application_name={name}",
            self.dir.display().to_string().replace('/', "%2F"),
        )
    }

    /// Runs `script` with `psql`; the rows it printed, one per line.
    fn psql(&self, script: &str) -> String {
        let mut child = Command::new(self.bin.join("psql"))
            .args([
                "-X",
                "-q",
                "-A",
                "-t",
                "-v",
                "ON_ERROR_STOP=1",
                "-h",
                &self.dir.display().to_string(),
                "-p",
                &PORT.to_string(),
                "-U",
                "skate",
                "-d",
                "postgres",
                "-f",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("psql runs");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(script.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "psql: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    /// How many connections the program connected as `name` holds open.
    fn connections(&self, name: &str) -> usize {
        self.psql(&format!(
            "SELECT count(*) FROM pg_stat_activity WHERE application_name = '{name}';"
        ))
        .trim()
        .parse()
        .unwrap()
    }
}

// ---- the app ----

/// The app the tests serve, on the database at `url`.
///
/// - `/session` answers the connection's backend: its process id and
///   when it started, which together no other connection has. With
///   `?hold=1` it holds the connection half a second first.
/// - `/once` takes the next number from the sequence `tries` and, in the
///   same statement, has the server end the connection: the statement
///   was sent, so a retry would take a second number.
/// - `/set` changes the session's `search_path` and `TimeZone` with a
///   plain `SET`, and answers them as `SHOW` reads them; `/settings`
///   only reads them.
/// - `/panic` and `/fail` begin a transaction and insert into
///   `left_open`, then panic, or return the query that failed after the
///   insert, with the transaction still open.
/// - `/fresh` answers whether its statement runs in a transaction that
///   has written nothing (one with no transaction id yet), then begins
///   and commits one.
/// - `/leave` leaves on the session what `RESET ALL` doesn't undo: a
///   temporary table, a session advisory lock, a cursor kept past its
///   transaction, a number taken from the sequence `counted`, and last
///   `SET ROLE visitor`; `?as=1` uses `SET SESSION AUTHORIZATION
///   visitor` in place of the `SET ROLE`. It answers what `/left` does,
///   then.
/// - `/left` answers the current and session users, whether the
///   temporary table is there, how many advisory locks and held cursors
///   the session has, and what `lastval()` says.
fn app(url: &str) -> String {
    "import @skate.http [Application, Request, Response];
import @skate.sql [sql, Database];

type Context = { db: Database };

constant db = Database.configure('URL') ?? panic('configured');

constant said = (result: Result<string, Error>): string => match (result) {
    Error => `failed: {result.message}`,
    string => result,
};

constant set = (database: Database): Result<string, Error> => {
    try database.execute(sql`SET search_path = elsewhere`);
    try database.execute(sql`SET TimeZone = 'Asia/Tokyo'`);
    return settings(database);
};

constant settings = (database: Database): Result<string, Error> => {
    constant path = try database.fetchOne(string, sql`SHOW search_path`);
    constant zone = try database.fetchOne(string, sql`SHOW TimeZone`);
    return ok(`{path} | {zone}`);
};

constant panicMidTransaction = (database: Database): Result<string, Error> => {
    try database.beginTransaction();
    try database.execute(sql`INSERT INTO left_open VALUES (1)`);
    panic('on purpose, mid-transaction');
};

constant failMidTransaction = (database: Database): Result<string, Error> => {
    try database.beginTransaction();
    try database.execute(sql`INSERT INTO left_open VALUES (2)`);
    try database.execute(sql`SELECT 1 / 0`);
    return ok('unreachable');
};

constant showFresh = (database: Database): Result<string, Error> => {
    constant state = try database.fetchOne(string, sql`SELECT (pg_current_xact_id_if_assigned() IS NULL)::text`);
    try database.beginTransaction();
    try database.commit();
    return ok(`{state}, begun and committed`);
};

constant leave = (database: Database, authorize: boolean): Result<string, Error> => {
    try database.execute(sql`CREATE TEMPORARY TABLE scratch (n integer)`);
    try database.execute(sql`SELECT pg_advisory_lock(42)`);
    try database.execute(sql`DECLARE kept CURSOR WITH HOLD FOR SELECT 1`);
    try database.execute(sql`SELECT nextval('counted')`);
    if (authorize) {
        try database.execute(sql`SET SESSION AUTHORIZATION visitor`);
    } else {
        try database.execute(sql`SET ROLE visitor`);
    }
    return left(database);
};

constant left = (database: Database): Result<string, Error> => {
    constant state = try database.fetchOne(string, sql`SELECT current_user || ' ' || session_user
        || ' | table ' || (to_regclass('pg_temp.scratch') IS NOT NULL)::text
        || ' | locks ' || (SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND pid = pg_backend_pid())::text
        || ' | cursors ' || (SELECT count(*) FROM pg_cursors WHERE is_holdable)::text`);
    constant last = said(database.fetchOne(string, sql`SELECT lastval()::text`));
    return ok(`{state} | lastval {last}`);
};

constant respond = (request: Request, response: Response, context: Context): Response => {
    constant path = request.url.path;
    if (path == '/session') {
        constant query = (request.url.query.get('hold') == '1')
            ? sql`SELECT pg_backend_pid()::text || ' ' || backend_start::text FROM pg_stat_activity, pg_sleep(0.5) WHERE pid = pg_backend_pid()`
            : sql`SELECT pg_backend_pid()::text || ' ' || backend_start::text FROM pg_stat_activity WHERE pid = pg_backend_pid()`;
        return response.setText(said(context.db.fetchOne(string, query)));
    }
    if (path == '/once') {
        return response.setText(said(context.db.fetchOne(string, sql`SELECT (nextval('tries') + pg_terminate_backend(pg_backend_pid())::int)::text`)));
    }
    if (path == '/set') {
        return response.setText(said(set(context.db)));
    }
    if (path == '/settings') {
        return response.setText(said(settings(context.db)));
    }
    if (path == '/panic') {
        return response.setText(said(panicMidTransaction(context.db)));
    }
    if (path == '/fail') {
        return response.setText(said(failMidTransaction(context.db)));
    }
    if (path == '/leave') {
        return response.setText(said(leave(context.db, request.url.query.get('as') == '1')));
    }
    if (path == '/left') {
        return response.setText(said(left(context.db)));
    }
    if (path == '/fresh') {
        return response.setText(said(showFresh(context.db)));
    }
    return response.setText('not found');
};

export constant app = Application.create(onRequest = respond, context = Context({ db }));
"
    .replace("URL", url)
}

/// A project in a new temporary directory, listening on a Unix socket
/// there, serving `app` on `pg` with `workers` workers.
struct Project {
    dir: tempfile::TempDir,
    socket: PathBuf,
}

impl Project {
    fn new(pg: &Postgres, name: &str, workers: usize) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let project = Project {
            socket: socket_in(dir.path()),
            dir,
        };
        std::fs::create_dir_all(project.dir.path().join("src")).unwrap();
        std::fs::write(
            project.dir.path().join("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n\n[http]\nhosts = ['test']\n\n[files]\nwrite = ['{}/.s.PGSQL.{PORT}']\n\n[profiles.production.server]\naddress = '{}'\nworkers = {workers}\n",
                skate_config::read_current_minor(),
                pg.dir.display(),
                address(&project.socket)
            ),
        )
        .unwrap();
        std::fs::write(project.dir.path().join("src/index.sk8"), app(&pg.url(name))).unwrap();
        project
    }

    /// `skate serve` in the foreground, once it's listening.
    fn serve(&self) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg(self.dir.path())
            .current_dir(std::env::temp_dir())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let log = Arc::new(Mutex::new(String::new()));
        let kept = Arc::clone(&log);
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                kept.lock().unwrap().push_str(&format!("{line}\n"));
            }
        });
        let server = Server {
            child,
            log,
            socket: self.socket.clone(),
        };
        let started = Instant::now();
        while !server.log().contains("listening on ") {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "the server didn't start:\n{}",
                server.log()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        server
    }
}

/// A server in the foreground, its log read as it's written.
struct Server {
    child: Child,
    log: Arc<Mutex<String>>,
    socket: PathBuf,
}

impl Server {
    fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    /// `GET target`: the response's status and body.
    fn get(&self, target: &str) -> (u16, String) {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        stream
            .write_all(
                format!("GET {target} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let status = response[9..12].parse().unwrap();
        (
            status,
            response.split_once("\r\n\r\n").unwrap().1.to_string(),
        )
    }

    /// The backend `/session` ran on, which must have answered.
    fn session(&self, target: &str) -> String {
        let (status, body) = self.get(target);
        assert_eq!(status, 200, "{body}\n{}", self.log());
        assert!(!body.starts_with("failed: "), "{body}\n{}", self.log());
        body
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---- the tests ----

/// Twenty workers, each holding a connection at once, four times over:
/// the pool keeps all twenty between rounds, so every request runs on
/// one of the same twenty backends, and twenty stay open, idle, after.
/// A pool of sixteen (the old fixed size) would close four after each
/// round and open four new ones in the next: 32 backends, 16 left open.
// describes: "std/sql#postgres"
#[test]
fn a_server_keeps_a_connection_for_each_worker() {
    let Some(pg) = postgres() else { return };
    let project = Project::new(pg, "per_worker", 20);
    let server = Arc::new(project.serve());
    let mut seen = BTreeSet::new();
    for _ in 0..4 {
        let round: Vec<_> = (0..20)
            .map(|_| {
                let server = Arc::clone(&server);
                std::thread::spawn(move || server.session("/session?hold=1"))
            })
            .collect();
        let round: BTreeSet<String> = round.into_iter().map(|t| t.join().unwrap()).collect();
        // Every worker was busy at once, each on a connection of its own.
        assert_eq!(round.len(), 20, "{round:?}");
        seen.extend(round);
    }
    assert_eq!(seen.len(), 20, "{seen:?}");
    assert_eq!(pg.connections("per_worker"), 20);
}

/// A pooled connection the server ended while it sat idle is replaced
/// before the request's statement is sent: the request answers, on a
/// new backend, rather than failing on the dead one.
// describes: "std/sql#postgres"
#[test]
fn a_connection_closed_while_pooled_is_replaced_unseen() {
    let Some(pg) = postgres() else { return };
    let project = Project::new(pg, "closed_idle", 1);
    let server = project.serve();
    let first = server.session("/session");
    let pid = first.split(' ').next().unwrap();
    assert_eq!(
        pg.psql(&format!("SELECT pg_terminate_backend({pid});")),
        "t\n"
    );
    // Gone on the server's side, so its end has reached the socket.
    let started = Instant::now();
    while pg.connections("closed_idle") > 0 {
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    }
    let second = server.session("/session");
    assert_ne!(first, second);
    assert_eq!(pg.connections("closed_idle"), 1);
}

/// A connection lost once its statement was sent isn't tried again on
/// another: the request sees the failure, and the statement ran once,
/// as the sequence it took a number from says. The next request runs
/// on a new connection.
// describes: "std/sql#postgres"
#[test]
fn a_connection_lost_after_a_statement_was_sent_is_not_retried() {
    let Some(pg) = postgres() else { return };
    pg.psql("CREATE SEQUENCE tries;");
    let project = Project::new(pg, "lost_mid_statement", 1);
    let server = project.serve();
    let (status, body) = server.get("/once");
    assert_eq!(status, 200);
    assert!(
        body.starts_with("failed: ") && body.contains("terminating connection"),
        "{body}"
    );
    assert_eq!(pg.psql("SELECT last_value FROM tries;"), "1\n");
    server.session("/session");
}

/// A plain `SET` is the session's, and the session is the pooled
/// connection's: it's reset when the connection goes back to the pool,
/// so a request after it, on the same backend, sees the defaults. The
/// `TimeZone` default is the driver's own `UTC`, sent as the connection
/// opened, not the server's: the reset goes back to what the connection
/// started with, not to nothing. The statements cached on the connection
/// survive it, as `DISCARD ALL` would not let them: `/settings` and
/// `/session` run theirs again after it.
// describes: "std/sql#postgres"
#[test]
fn a_plain_set_does_not_reach_the_next_request() {
    let Some(pg) = postgres() else { return };
    let project = Project::new(pg, "session_settings", 1);
    let server = project.serve();
    let backend = server.session("/session");
    let defaults = "\"$user\", public | UTC";
    assert_eq!(server.session("/settings"), defaults);
    assert_eq!(server.session("/set"), "elsewhere | Asia/Tokyo");
    assert_eq!(server.session("/settings"), defaults);
    assert_eq!(server.session("/session"), backend);
}

/// A request that panics, or returns, with its transaction open leaves
/// none open for the next request on its connection: what it inserted
/// is gone, and the next request, on the same backend, runs outside the
/// transaction that wrote it (inside, it would have the insert's
/// transaction id, or after the failed query fail itself) and can begin
/// a transaction of its own.
// describes: "std/sql#transactions"
#[test]
fn a_transaction_left_open_does_not_reach_the_next_request() {
    let Some(pg) = postgres() else { return };
    pg.psql("CREATE TABLE left_open (n integer);");
    let project = Project::new(pg, "left_open", 1);
    let server = project.serve();
    let backend = server.session("/session");
    let fresh = "true, begun and committed";
    let (status, _) = server.get("/panic");
    assert_eq!(status, 500, "{}", server.log());
    assert_eq!(server.session("/fresh"), fresh);
    let (status, body) = server.get("/fail");
    assert_eq!(status, 200);
    assert!(
        body.starts_with("failed: ") && body.contains("division by zero"),
        "{body}"
    );
    assert_eq!(server.session("/fresh"), fresh);
    assert_eq!(server.session("/session"), backend);
    assert_eq!(pg.psql("SELECT count(*) FROM left_open;"), "0\n");
}

/// What `RESET ALL` doesn't undo is undone too as a connection goes back
/// to the pool: a request that changes its role, or its session's user,
/// and leaves a temporary table, a session advisory lock, a held cursor
/// and a sequence's last value behind passes none of it to the next
/// request on the same backend. The witnesses are each on before the
/// reset, as `/leave` answers, and the next request runs as `skate`,
/// the user the connection opened as. The `SET ROLE` round is the one
/// that shows putting the session's user back ends a role too, with no
/// `RESET ROLE`.
// describes: "std/sql#postgres"
#[test]
fn what_reset_all_leaves_does_not_reach_the_next_request() {
    let Some(pg) = postgres() else { return };
    pg.psql(
        "CREATE ROLE visitor; CREATE SEQUENCE counted; GRANT USAGE ON SEQUENCE counted TO visitor;",
    );
    let project = Project::new(pg, "left_behind", 1);
    let server = project.serve();
    let backend = server.session("/session");
    let clean = "skate skate | table false | locks 0 | cursors 0 | lastval failed: ";
    let left = server.session("/left");
    assert!(
        left.starts_with(clean) && left.contains("lastval"),
        "{left}"
    );
    for (target, user) in [
        ("/leave", "visitor skate"),
        ("/leave?as=1", "visitor visitor"),
    ] {
        let leaving = server.session(target);
        assert!(
            leaving.starts_with(&format!(
                "{user} | table true | locks 1 | cursors 1 | lastval "
            )),
            "{target}: {leaving}"
        );
        assert!(!leaving.contains("failed"), "{target}: {leaving}");
        let left = server.session("/left");
        assert!(left.starts_with(clean), "after {target}: {left}");
        assert_eq!(server.session("/session"), backend);
    }
}
