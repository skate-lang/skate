//! Channels on a real Postgres, in a real server (decisions: *WebSockets
//! and pub/sub*, 22 to 26 and Postgres underneath; `std/channel#postgres`):
//!
//! - `LISTEN`/`NOTIFY` from `psql` and from a trigger runs the handler,
//!   in every process, in order;
//! - a publish inside a transaction is sent at commit and not on
//!   rollback, and two identical ones in one transaction arrive once;
//! - names are taken as written, and a message has a size limit;
//! - a listener whose backend is terminated reconnects and runs
//!   `onMissed`;
//! - the URL's TLS rules, and the release line after a reload;
//! - the back-office and progress-bar examples run end to end, the
//!   second through `@skate.broadcast`.
//!
//! The language side, under
//! `interceptChannels`, is `corpus/features/channels` (and
//! `corpus/features/broadcast`), the Redis side is `channels.rs`, and
//! the examples' own tests (`loseMessages`, `advanceTime`) run on
//! Postgres from `skate-test`'s `postgres.rs`.
//!
//! The server is a throwaway one, shared by the tests (each uses names
//! of its own): `initdb` into a temporary directory, from the directory
//! `SKATE_TEST_POSTGRES_BIN` names (otherwise `pg_config --bindir`, then
//! `PATH`), with `psql` from the same directory for what the tests do
//! from outside the program. Without one the tests are skipped
//! with a message, and `SKATE_TEST_POSTGRES=required` makes that a
//! failure.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

mod client;

use client::{Stream, address, socket_in};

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

/// The throwaway server: the directory its socket is in, its TCP port
/// (for the one case about TLS, which a socket doesn't have), and where
/// `psql` is.
struct Postgres {
    dir: PathBuf,
    port: u16,
    bin: PathBuf,
    _supervisor: Mutex<Supervised>,
}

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
             POSTGRES CHANNEL TESTS SKIPPED: no `initdb`, `postgres` and `psql`.\n  \
             Looked in $SKATE_TEST_POSTGRES_BIN, `pg_config --bindir` and $PATH.\n  \
             Channels are NOT being tested against Postgres by this run.\n\
             ==============================================================\n\n";
        assert!(!required, "SKATE_TEST_POSTGRES=required:{banner}");
        shout(banner);
        return None;
    };
    // Its stdin is this process's pipe: when this process ends, `read`
    // returns, and the server is stopped and its directory removed.
    let script = r#"
"$1/postgres" -D "$2/data" -c listen_addresses=127.0.0.1 -c port="$3" -c unix_socket_directories="$2" -c fsync=off -c synchronous_commit=off -c full_page_writes=off -c max_connections=200 >"$2/log" 2>&1 &
pg=$!
trap '' INT TERM HUP
read _ || true
kill -QUIT "$pg" 2>/dev/null
wait "$pg" 2>/dev/null
rm -rf "$2"
"#;
    // Its socket is what the tests use; its TCP port is for the one case
    // about TLS. A port free when it's picked can be taken before
    // Postgres binds it, by a server another test starts, and then
    // Postgres stops at once: stopping its shell removes its directory,
    // so each try starts from `initdb`, on another port.
    let mut taken = Vec::new();
    for attempt in 0..5 {
        let dir = std::env::temp_dir().join(format!(
            "skate-pg-channels-{}-{attempt}",
            std::process::id()
        ));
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
        let port = free_port();
        let supervisor = Supervised(
            Command::new("/bin/sh")
                .arg("-c")
                .arg(script)
                .arg("sh")
                .arg(&bin)
                .arg(&dir)
                .arg(port.to_string())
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
                shout(&format!(
                    "postgres channel tests: a throwaway server in {}, on 127.0.0.1:{port} for TLS\n",
                    dir.display()
                ));
                return Some(Postgres {
                    dir,
                    port,
                    bin,
                    _supervisor: Mutex::new(supervisor),
                });
            }
            if text.contains("could not bind")
                || text.contains("could not create any TCP/IP sockets")
            {
                // The shell stops, and removes the directory, when its
                // pipe closes.
                drop(supervisor);
                taken.push(text);
                break;
            }
            assert!(Instant::now() < deadline, "Postgres didn't start:\n{text}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    panic!(
        "Postgres found each port it was given taken:\n{}",
        taken.join("\n")
    );
}

impl Postgres {
    /// The URL a project connects with, on the server's socket, as
    /// `name` (its `application_name`, so a test can find its own
    /// connections).
    fn url(&self, name: &str) -> String {
        format!(
            "postgres://skate@{}:{}/postgres?application_name={name}",
            self.dir.display().to_string().replace('/', "%2F"),
            self.port
        )
    }

    /// `skate.toml`'s grants for reaching it: its socket, and its TCP
    /// port.
    fn grants(&self) -> String {
        format!(
            "[network]\ndestinations = ['postgres://127.0.0.1:{}']\n\n[files]\nwrite = ['{}/.s.PGSQL.{}']\n",
            self.port,
            self.dir.display(),
            self.port
        )
    }

    /// Runs `script` with `psql`, each statement its own transaction,
    /// as another service would; the rows it printed, one per line.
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
                &self.port.to_string(),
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
}

// ---- the app ----

/// The app the tests serve, on the database at `url`: `label` names its
/// version, and `on_start` is Skate run in `onStart` (with `context` in
/// scope), usually subscriptions.
///
/// Its handler logs `heard TEXT on CHANNEL by LABEL`, and its `onMissed`
/// logs `missed CHANNEL by LABEL`.
///
/// - `/subscribe?name=n`, `/unsubscribe` and `/publish?name=n&text=t`
///   do as they say; `/publish` with `&pad=N` pads the text with `x` to
///   `N` bytes.
/// - `/transaction?name=n&text=a,b&end=commit` publishes each text in
///   one transaction, logs `ending`, waits 300 ms, and commits (or with
///   `end=rollback` rolls back), then logs `ended`.
/// - `/query` runs a query on the run's own connection.
/// - `/slow?s=3` holds a worker on this version for three seconds.
fn app(label: &str, url: &str, on_start: &str) -> String {
    "import @skate.channel [Channel, ChannelMessage];
import @skate.http [Application, Request, Response];
import @skate.log [log];
import @skate.sql [sql, Database];
import @skate.timestamp [Duration, Timestamp];

type Context = { label: string, db: Database };

constant db = Database.configure('URL') ?? panic('configured');

constant pause = (span: Duration): void => {
    constant until = Timestamp.now() + span;
    while (Timestamp.now() < until) {}
};

constant heard = (message: ChannelMessage, context: Context): Result<void, Error> => {
    log('info', `heard {message.text} on {message.channel} by {context.label}`);
    return ok();
};

constant missed = (channel: string, context: Context): Result<void, Error> => {
    log('info', `missed {channel} by {context.label}`);
    return ok();
};

constant configured = (context: Context, name: string): Channel =>
    Channel.configure(context.db, name) ?? panic('configured');

constant prepare = (context: Context): Result<void, Error> => {
ON_START
    return ok();
};

constant param = (request: Request, name: string): string => request.url.query.get(name) ?? '';

constant said = (result: Result<void, Error>): string => match (result) {
    Error => result.message,
    void => 'published',
};

constant inTransaction = (request: Request, context: Context): Result<void, Error> => {
    constant channel = configured(context, param(request, 'name'));
    try context.db.beginTransaction();
    defer context.db.rollback();
    for (constant text in param(request, 'text').split(',')) {
        try channel.publish(text);
    }
    log('info', 'ending');
    pause(Duration.fromMilliseconds(300));
    if (param(request, 'end') == 'commit') {
        try context.db.commit();
    }
    return ok();
};

constant respond = (request: Request, response: Response, context: Context): Response => {
    constant path = request.url.path;
    if (path == '/slow') {
        pause(Duration.fromSeconds(integer.parse(param(request, 's')) ?? panic('a number')));
        return response.setText(context.label);
    }
    if (path == '/query') {
        constant one = context.db.fetchOne(integer, sql`SELECT 41::bigint + 1`) ?? panic('the query');
        return response.setText(`{one}`);
    }
    if (path == '/transaction') {
        constant result = inTransaction(request, context);
        log('info', 'ended');
        return response.setText(said(result));
    }
    constant named = configured(context, param(request, 'name'));
    if (path == '/subscribe') {
        named.subscribe(context, heard, missed);
        return response.setText('subscribed');
    }
    if (path == '/unsubscribe') {
        named.unsubscribe();
        return response.setText('unsubscribed');
    }
    constant pad = (param(request, 'pad') == '') ? 0 : integer.parse(param(request, 'pad')) ?? panic('a number');
    return response.setText(said(named.publish(param(request, 'text').padEnd(pad, 'x'))));
};

export constant app = Application.create(
    onRequest = respond,
    context = Context({ label: 'LABEL', db }),
    onStart = prepare,
);
"
    .replace("URL", url)
    .replace("LABEL", label)
    .replace("ON_START", on_start)
}

/// `onStart`'s line subscribing to `name`.
fn subscribing(name: &str) -> String {
    format!("    configured(context, '{name}').subscribe(context, heard, missed);\n")
}

/// A project in a new temporary directory, listening on a Unix socket
/// there, with `DATABASE_URL` set to `database` when it's served.
struct Project {
    dir: tempfile::TempDir,
    socket: PathBuf,
    database: Option<String>,
}

impl Project {
    /// `config` is the rest of `skate.toml`, after the address and the
    /// grants for `pg`: lines before any heading are the server's.
    fn new(pg: &Postgres, config: &str, index: &str) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let project = Project {
            socket: socket_in(dir.path()),
            dir,
            database: None,
        };
        std::fs::create_dir_all(project.dir.path().join("src")).unwrap();
        std::fs::write(
            project.dir.path().join("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n\n[http]\nhosts = ['test', 't', 'app.example.com', '127.0.0.1']\n\n{}\n[profiles.production.server]\naddress = '{}'\n{config}",
                skate_config::read_current_minor(),
                pg.grants(),
                address(&project.socket)
            ),
        )
        .unwrap();
        project.write(index);
        project
    }

    /// `examples/<name>`, on the database at `url`.
    fn example(pg: &Postgres, url: &str, name: &str) -> Project {
        let from = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(name);
        let mut project = Project::new(pg, "", "");
        project.database = Some(url.to_string());
        for name in ["index.sk8", "index.test.sk8"] {
            std::fs::copy(
                from.join("src").join(name),
                project.dir.path().join("src").join(name),
            )
            .unwrap();
        }
        project
    }

    fn write(&self, index: &str) {
        std::fs::write(self.dir.path().join("src/index.sk8"), index).unwrap();
    }

    /// `skate serve` in the foreground, once it's listening.
    fn serve(&self) -> Server {
        let mut command = Command::new(env!("CARGO_BIN_EXE_skate-serve"));
        if let Some(url) = &self.database {
            command.env("DATABASE_URL", url);
        }
        let mut child = command
            .arg(self.dir.path())
            .current_dir(std::env::temp_dir())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let log = Arc::new(Mutex::new(String::new()));
        let kept = Arc::clone(&log);
        let reader = std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                kept.lock().unwrap().push_str(&format!("{line}\n"));
            }
        });
        let server = Server {
            child,
            log,
            reader: Some(reader),
            socket: self.socket.clone(),
        };
        server.wait_for("listening on ");
        server
    }
}

/// A server in the foreground, its log read as it's written.
struct Server {
    child: Child,
    log: Arc<Mutex<String>>,
    /// Reads the server's stderr into `log`, a line at a time, until the
    /// server exits.
    reader: Option<std::thread::JoinHandle<()>>,
    socket: PathBuf,
}

impl Server {
    fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    /// The log's messages, at every level, without where the program
    /// logged them from.
    fn messages(&self) -> Vec<String> {
        messages(&self.log())
    }

    /// Waits for a line whose message starts with `start`, and gives it.
    fn wait_for(&self, start: &str) -> String {
        let started = Instant::now();
        loop {
            if let Some(found) = self.messages().into_iter().find(|m| m.starts_with(start)) {
                return found;
            }
            assert!(
                started.elapsed() < WAIT,
                "timed out waiting for a line starting {start:?}:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Waits until `count` lines start with `start`, and gives them all.
    fn wait_for_count(&self, start: &str, count: usize) -> Vec<String> {
        let started = Instant::now();
        loop {
            let found = self.lines(start);
            if found.len() >= count {
                return found;
            }
            assert!(
                started.elapsed() < WAIT,
                "timed out waiting for {count} lines starting {start:?}:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The lines whose message starts with `start`.
    fn lines(&self, start: &str) -> Vec<String> {
        self.messages()
            .into_iter()
            .filter(|m| m.starts_with(start))
            .collect()
    }

    fn get(&self, target: &str) -> (u16, String) {
        get(&self.socket, target)
    }

    fn signal(&self, name: &str) {
        let status = Command::new("kill")
            .args([&format!("-{name}"), &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(status.success());
    }

    /// Sends SIGTERM and waits for a clean exit; returns the log.
    fn stop(mut self) -> String {
        self.signal("TERM");
        let exit = self.child.wait().unwrap();
        // Every line the server wrote, once the reader has read them.
        if let Some(reader) = self.reader.take() {
            reader.join().unwrap();
        }
        let log = self.log();
        assert!(exit.success(), "{log}");
        log
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// How long to wait for what a server does: a reload compiles the
/// project, which a debug build takes its time over.
const WAIT: Duration = Duration::from_secs(20);

/// Each line's message: everything from column 47, after the time, the
/// level and the reference, which have fixed widths; without the
/// ` (src/index.sk8:N)` a program's own line ends with.
fn messages(log: &str) -> Vec<String> {
    log.lines()
        .map(|line| {
            let message = line.get(46..).unwrap_or_default();
            match message.rsplit_once(" (src/index.sk8:") {
                Some((said, _)) => said.to_string(),
                None => message.to_string(),
            }
        })
        .collect()
}

/// The level of the line whose message starts with `message`.
fn level_of(log: &str, message: &str) -> Option<String> {
    log.lines()
        .find(|line| line.get(46..).is_some_and(|m| m.starts_with(message)))
        .and_then(|line| line.get(25..32))
        .map(|level| level.trim_end().to_string())
}

fn get(socket: &Path, target: &str) -> (u16, String) {
    let stream = UnixStream::connect(socket).unwrap();
    exchange(
        stream,
        &format!("GET {target} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n"),
    )
}

/// A `POST` of `json` to `target`.
fn post(socket: &Path, target: &str, json: &str) -> (u16, String) {
    let stream = UnixStream::connect(socket).unwrap();
    exchange(
        stream,
        &format!(
            "POST {target} HTTP/1.1\r\nHost: test\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{json}",
            json.len()
        ),
    )
}

/// Sends `request` and reads the response: its status and its body.
fn exchange(mut stream: UnixStream, request: &str) -> (u16, String) {
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response[9..12].parse().unwrap();
    (
        status,
        response.split_once("\r\n\r\n").unwrap().1.to_string(),
    )
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// Gives a lane time to run what it would have run, before asserting it
/// didn't.
fn settle() {
    std::thread::sleep(Duration::from_millis(300));
}

// ---- the tests ----

/// A `NOTIFY` from `psql` and one sent by a trigger on insert each run
/// the handler subscribed in `onStart`, with the text as sent; a query
/// on the run's own connection still works while the process listens.
#[test]
fn a_notify_from_psql_or_a_trigger_runs_the_handler() {
    let Some(pg) = postgres() else { return };
    pg.psql(
        "CREATE TABLE trigger_jobs (id bigint PRIMARY KEY);
CREATE FUNCTION tell_trigger_jobs() RETURNS trigger AS $$
BEGIN PERFORM pg_notify('trigger_jobs', NEW.id::text); RETURN NULL; END $$ LANGUAGE plpgsql;
CREATE TRIGGER trigger_jobs_queued AFTER INSERT ON trigger_jobs
    FOR EACH ROW EXECUTE FUNCTION tell_trigger_jobs();",
    );
    let url = pg.url("trigger");
    let project = Project::new(pg, "", &app("one", &url, &subscribing("trigger_jobs")));
    let server = project.serve();
    pg.psql("NOTIFY trigger_jobs, '7';");
    assert_eq!(server.wait_for("heard "), "heard 7 on trigger_jobs by one");
    pg.psql("INSERT INTO trigger_jobs VALUES (8);");
    server.wait_for("heard 8 on trigger_jobs by one");
    assert_eq!(server.get("/query"), (200, "42".into()));
    pg.psql("NOTIFY trigger_jobs, 'after the query';");
    server.wait_for("heard after the query on trigger_jobs by one");
    // Listening from the start, so nothing was missed.
    assert!(server.lines("missed ").is_empty(), "{}", server.log());
    server.stop();
}

/// Two processes on one database: a publish in A runs the handler in A
/// and in B, once each; and 100 numbered notifications, each its own
/// transaction, arrive as 1 to 100, in order, in both (the nearest
/// wrong answer is a pool running a channel's messages side by side).
#[test]
fn two_processes_each_run_every_message_in_order() {
    let Some(pg) = postgres() else { return };
    let url = pg.url("two");
    let a = Project::new(
        pg,
        "workers = 4\n",
        &app("a", &url, &subscribing("two_news")),
    );
    let b = Project::new(
        pg,
        "workers = 4\n",
        &app("b", &url, &subscribing("two_news")),
    );
    let (a, b) = (a.serve(), b.serve());
    assert_eq!(
        a.get("/publish?name=two_news&text=hello"),
        (200, "published".into()),
        "{}",
        a.log()
    );
    a.wait_for("heard hello on two_news by a");
    b.wait_for("heard hello on two_news by b");
    settle();
    assert_eq!(a.lines("heard hello").len(), 1, "{}", a.log());
    assert_eq!(b.lines("heard hello").len(), 1, "{}", b.log());
    let script: String = (1..=100)
        .map(|n| format!("NOTIFY two_news, '{n}';\n"))
        .collect();
    pg.psql(&script);
    let expected: Vec<String> = (1..=100)
        .map(|n| format!("heard {n} on two_news by "))
        .collect();
    for server in [&a, &b] {
        let heard: Vec<String> = server
            .wait_for_count("heard ", 101)
            .into_iter()
            .skip(1)
            .map(|line| line.trim_end_matches(['a', 'b']).to_string())
            .collect();
        assert_eq!(heard, expected, "{}", server.log());
    }
    a.stop();
    b.stop();
}

/// Inside a transaction: a publish is sent when it commits, after the
/// request has said `ending` and not before (on a connection of its
/// own it would arrive during the 300 ms pause); one that rolls back is
/// never sent. Two identical publishes in one transaction arrive once,
/// Postgres's rule, and different ones arrive in the order published.
#[test]
fn a_publish_in_a_transaction_is_sent_at_commit_and_never_on_rollback() {
    let Some(pg) = postgres() else { return };
    let project = Project::new(
        pg,
        "workers = 4\n",
        &app("one", &pg.url("transaction"), &subscribing("tx_news")),
    );
    let server = project.serve();
    assert_eq!(
        server.get("/transaction?name=tx_news&text=undone&end=rollback"),
        (200, "published".into())
    );
    assert_eq!(
        server.get("/transaction?name=tx_news&text=done&end=commit"),
        (200, "published".into())
    );
    server.wait_for("heard done on tx_news by one");
    let said = server.messages();
    let ending: Vec<usize> = said
        .iter()
        .enumerate()
        .filter(|(_, m)| *m == "ending")
        .map(|(at, _)| at)
        .collect();
    let heard = said
        .iter()
        .position(|m| m == "heard done on tx_news by one")
        .unwrap();
    assert_eq!(ending.len(), 2, "{}", server.log());
    assert!(ending[1] < heard, "{}", server.log());
    assert!(server.lines("heard undone").is_empty(), "{}", server.log());

    assert_eq!(
        server.get("/transaction?name=tx_news&text=same,same,first,second&end=commit"),
        (200, "published".into())
    );
    server.wait_for("heard second on tx_news by one");
    settle();
    assert_eq!(
        server.lines("heard "),
        [
            "heard done on tx_news by one",
            "heard same on tx_news by one",
            "heard first on tx_news by one",
            "heard second on tx_news by one",
        ],
        "{}",
        server.log()
    );
    server.stop();
}

/// Names are taken as written: `Caps` and `caps` are two channels, and
/// `pg_notify('Caps', …)` reaches `Caps` alone, while SQL's own
/// `NOTIFY Caps` folds the name to `caps` (an unquoted `LISTEN` would
/// fold both subscriptions to `caps`, and `Caps` would hear nothing). A
/// name of 63 bytes, Postgres's longest, is listened to whole.
#[test]
fn a_channel_name_is_listened_to_as_written() {
    let Some(pg) = postgres() else { return };
    let long = format!("long_{}", "n".repeat(58));
    assert_eq!(long.len(), 63);
    let on_start = format!(
        "{}{}{}",
        subscribing("Caps"),
        subscribing("caps"),
        subscribing(&long)
    );
    let project = Project::new(pg, "", &app("one", &pg.url("caps"), &on_start));
    let server = project.serve();
    pg.psql("SELECT pg_notify('Caps', 'as written');");
    server.wait_for("heard as written on Caps by one");
    pg.psql("NOTIFY Caps, 'folded';");
    server.wait_for("heard folded on caps by one");
    pg.psql(&format!("SELECT pg_notify('{long}', 'whole');"));
    server.wait_for(&format!("heard whole on {long} by one"));
    settle();
    assert_eq!(server.lines("heard ").len(), 3, "{}", server.log());
    server.stop();
}

/// A name and text of 7,900 bytes together are published and arrive;
/// one byte more is a `PublishError` saying what to do, and nothing is
/// sent (Postgres itself would take it: its limit is 8,000).
#[test]
fn a_publish_over_the_size_limit_is_refused_before_it_is_sent() {
    let Some(pg) = postgres() else { return };
    let project = Project::new(pg, "", &app("one", &pg.url("size"), &subscribing("big")));
    let server = project.serve();
    assert_eq!(
        server.get("/publish?name=big&text=fits&pad=7897"),
        (200, "published".into())
    );
    server.wait_for("heard fitsxxx");
    assert_eq!(
        server.get("/publish?name=big&text=over&pad=7898"),
        (
            200,
            "publishing to the channel `big` failed: the channel's name and the text are 7901 bytes together, and a Postgres notification holds at most 7,900: publish an id, and let each process read the rest from the database".into()
        )
    );
    settle();
    assert!(server.lines("heard overxxx").is_empty(), "{}", server.log());
    assert_eq!(server.lines("heard ").len(), 1, "{}", server.log());
    server.stop();
}

/// `pg_terminate_backend` on the listening connection: a warning saying
/// so, a reconnect, `onMissed` once for each of its channels, and a
/// `NOTIFY` afterwards is handled.
#[test]
fn a_terminated_listener_reconnects_and_runs_on_missed() {
    let Some(pg) = postgres() else { return };
    let on_start = format!("{}{}", subscribing("kill_news"), subscribing("kill_prices"));
    let url = pg.url("terminated");
    let project = Project::new(pg, "", &app("one", &url, &on_start));
    let server = project.serve();
    assert_eq!(
        pg.psql(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
    WHERE application_name = 'terminated' AND query LIKE '%LISTEN%';"
        ),
        "t\n"
    );
    let lost = server.wait_for(&format!("the listening connection to {url} was lost: "));
    assert_eq!(
        lost,
        format!(
            "the listening connection to {url} was lost: terminating connection due to administrator command; reconnecting, and the `onMissed` of each of its 2 channels runs once it's back"
        )
    );
    assert_eq!(
        level_of(&server.log(), "the listening connection").as_deref(),
        Some("warning")
    );
    server.wait_for("missed kill_news by one");
    server.wait_for("missed kill_prices by one");
    server.wait_for(&format!(
        "the listening connection to {url} is back: listening again to 2 channels"
    ));
    pg.psql("NOTIFY kill_news, 'again';");
    server.wait_for("heard again on kill_news by one");
    settle();
    let mut missed = server.lines("missed ");
    missed.sort();
    assert_eq!(
        missed,
        ["missed kill_news by one", "missed kill_prices by one"]
    );
    server.stop();
}

/// The listener keeps to the URL's TLS rules, as a query's connection
/// does: `sslmode=require` to a server without TLS is refused, said
/// once as a warning, rather than listening in plain text (the nearest
/// wrong answer, which would hear the `NOTIFY`).
#[test]
fn the_listener_keeps_to_the_urls_tls_rules() {
    let Some(pg) = postgres() else { return };
    let url = format!(
        "postgres://skate@127.0.0.1:{}/postgres?sslmode=require",
        pg.port
    );
    let project = Project::new(pg, "", &app("one", &url, &subscribing("tls_news")));
    let server = project.serve();
    let warning = server.wait_for(&format!(
        "the listening connection to {url} couldn't be opened: "
    ));
    assert_eq!(
        warning,
        format!(
            "the listening connection to {url} couldn't be opened: error performing TLS handshake: server does not support TLS; trying again, and each channel's `onMissed` runs once it's open"
        )
    );
    assert_eq!(
        level_of(&server.log(), "the listening connection").as_deref(),
        Some("warning")
    );
    pg.psql("NOTIFY tls_news, 'plain';");
    settle();
    assert!(server.lines("heard ").is_empty(), "{}", server.log());
    server.stop();
}

/// A reload: a channel both versions subscribe to is listened to once
/// throughout, and one only the old version wanted is named in the line
/// after its release and isn't heard any more.
#[test]
fn a_reload_names_the_subscriptions_it_drops() {
    let Some(pg) = postgres() else { return };
    let url = pg.url("reload");
    let both = format!(
        "{}{}",
        subscribing("reload_kept"),
        subscribing("reload_gone")
    );
    let project = Project::new(pg, "workers = 4\n", &app("one", &url, &both));
    let server = project.serve();
    project.write(&app("two", &url, &subscribing("reload_kept")));
    server.signal("HUP");
    server.wait_for("reloaded: version 2 ");
    server.wait_for("version 1: ");
    let said = server.messages();
    let released = said
        .iter()
        .position(|m| m.starts_with("version 1 has finished"))
        .unwrap();
    assert_eq!(
        said[released + 1],
        "version 1: 2 subscriptions were dropped (reload_gone, reload_kept)",
        "{}",
        server.log()
    );
    pg.psql("NOTIFY reload_gone, 'gone';\nNOTIFY reload_kept, 'kept';\n");
    server.wait_for("heard kept on reload_kept by two");
    settle();
    assert_eq!(
        server.lines("heard "),
        ["heard kept on reload_kept by two"],
        "{}",
        server.log()
    );
    // Listened to throughout, so never missed anything.
    assert!(server.lines("missed ").is_empty(), "{}", server.log());
    server.stop();
}

/// Waits until `GET target` on `server` answers `expected`.
fn wait_for_answer(server: &Server, target: &str, expected: &str) {
    let started = Instant::now();
    loop {
        let (status, body) = server.get(target);
        if status == 200 && body == expected {
            return;
        }
        assert!(
            started.elapsed() < WAIT,
            "`{target}` still answers {status} {body}, not {expected}:\n{}",
            server.log()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The back office of the guide `guides/back-office-on-postgres`
/// (`examples/backoffice`), served by two processes on one
/// database. An `UPDATE` typed into `psql` changes the flags in both,
/// through the trigger, with nothing in Skate on the sending side. An
/// order placed in A queues a job, which is worked at once (well before
/// the minute's sweep) by exactly one of them, and the order was placed
/// with the flags the process held in memory.
#[test]
fn the_back_office_runs_in_two_processes() {
    let Some(pg) = postgres() else { return };
    let schema = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/backoffice/schema.sql");
    pg.psql(&std::fs::read_to_string(schema).unwrap());
    let url = pg.url("back_office");
    let (a, b) = (
        Project::example(pg, &url, "backoffice"),
        Project::example(pg, &url, "backoffice"),
    );
    let (a, b) = (a.serve(), b.serve());
    for server in [&a, &b] {
        assert_eq!(
            server.get("/flags"),
            (200, r#"{"newCheckout":false,"banner":null}"#.into())
        );
    }
    pg.psql("UPDATE flags SET banner = 'Sale', new_checkout = true;");
    for server in [&a, &b] {
        wait_for_answer(server, "/flags", r#"{"newCheckout":true,"banner":"Sale"}"#);
    }
    assert_eq!(
        post(&a.socket, "/orders", r#"{"item":"tea"}"#),
        (201, r#"{"id":1}"#.into())
    );
    let started = Instant::now();
    while a.lines("worked job ").is_empty() && b.lines("worked job ").is_empty() {
        assert!(
            started.elapsed() < WAIT,
            "no job worked:\n{}\n{}",
            a.log(),
            b.log()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    settle();
    let mut worked = a.lines("worked job ");
    worked.extend(b.lines("worked job "));
    assert_eq!(worked, ["worked job 1: receipt for order 1"]);
    assert_eq!(pg.psql("SELECT count(*) FROM jobs;"), "0\n");
    assert_eq!(pg.psql("SELECT checkout FROM orders;"), "new\n");
    a.stop();
    b.stop();
}

/// The progress bar of the guide `guides/progress`
/// (`examples/progress`), served by two processes on one database, a
/// page's stream open on each. An import's three batches are worked by
/// whichever process takes each, and both pages are sent the same
/// figures, in the order they were reached: each batch's figure is
/// published inside its transaction, so Postgres delivers them in the
/// order the commits happened, and every process forwards each one to
/// its own streams.
#[test]
fn the_progress_bar_runs_in_two_processes() {
    let Some(pg) = postgres() else { return };
    let schema = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/progress/schema.sql");
    pg.psql(&std::fs::read_to_string(schema).unwrap());
    let url = pg.url("progress");
    let (a, b) = (
        Project::example(pg, &url, "progress"),
        Project::example(pg, &url, "progress"),
    );
    let (a, b) = (a.serve(), b.serve());
    // Queued with nobody told, after both have swept at start: nothing
    // works it until the notification below.
    pg.psql(
        "INSERT INTO imports (total) VALUES (25);
         INSERT INTO batches (import_id, size) VALUES (1, 10), (1, 10), (1, 5);",
    );
    let mut pages = [
        Stream::open(&a.socket, "/imports/1/progress"),
        Stream::open(&b.socket, "/imports/1/progress"),
    ];
    for page in &mut pages {
        assert_eq!(page.event(), "data: {\"done\":0,\"total\":25}\n\n");
    }
    pg.psql("SELECT pg_notify('batch_queued', '');");
    // The batches finish in whichever order the processes take them
    // (10, 20, 25 or 10, 15, 25), so each page is checked for the order it
    // was sent, and against the other page.
    let sent = pages.each_mut().map(|page| {
        (0..3)
            .map(|_| {
                let event = page.event();
                event
                    .strip_prefix("data: {\"done\":")
                    .and_then(|rest| rest.strip_suffix(",\"total\":25}\n\n"))
                    .and_then(|done| done.parse::<i64>().ok())
                    .unwrap_or_else(|| panic!("not a progress event: {event:?}"))
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(sent[0], sent[1], "both pages are sent the same figures");
    let mut steps: Vec<i64> = std::iter::once(0)
        .chain(sent[0].iter().copied())
        .collect::<Vec<_>>()
        .windows(2)
        .map(|w| w[1] - w[0])
        .collect();
    steps.sort();
    assert_eq!(steps, [5, 10, 10], "one figure per batch: {:?}", sent[0]);
    assert_eq!(pg.psql("SELECT count(*) FROM batches;"), "0\n");
    drop(pages);
    a.stop();
    b.stop();
}
