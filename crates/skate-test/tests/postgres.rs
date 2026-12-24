//! Runs `corpus/test/database_portable` on a real Postgres, over TCP
//! and over a unix socket, and requires the report SQLite gives: the
//! portable project is the evidence that a query means the same on
//! either driver. Its SQLite run is also in `cli.rs`'s snapshots.
//!
//! The server is a throwaway: `initdb` into a temporary directory, run
//! by a shell that stops it and removes the directory when this process
//! ends, however it ends. `SKATE_TEST_POSTGRES_BIN` names the directory
//! holding `initdb` and `postgres` (otherwise `pg_config --bindir`, then
//! `PATH`); `SKATE_TEST_POSTGRES_URL` uses a server you already run
//! instead (TCP only). With neither, the tests are skipped with a
//! message, and `SKATE_TEST_POSTGRES=required` makes that a failure.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Counts every allocation, for a run's peak (`rows_past_the_memory_limit_stop_as_they_arrive`).
#[global_allocator]
static PEAK: peak_alloc::PeakAlloc = peak_alloc::PeakAlloc;

struct Server {
    tcp: String,
    socket: Option<String>,
    _supervisor: Option<Mutex<Supervised>>,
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

fn find_bin_dir() -> Option<PathBuf> {
    let has = |dir: &Path| ["initdb", "postgres"].iter().all(|p| dir.join(p).is_file());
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

/// Straight to the terminal: the test harness captures `eprintln!`, and
/// a skip nobody sees is how a driver goes untested for months.
fn shout(text: &str) {
    let _ = std::io::stderr().write_all(text.as_bytes());
}

fn share_server() -> Option<&'static Server> {
    static SERVER: OnceLock<Option<Server>> = OnceLock::new();
    SERVER.get_or_init(start).as_ref()
}

fn start() -> Option<Server> {
    if let Ok(url) = std::env::var("SKATE_TEST_POSTGRES_URL") {
        return Some(Server {
            tcp: url,
            socket: None,
            _supervisor: None,
        });
    }
    let Some(bin) = find_bin_dir() else {
        let required = std::env::var("SKATE_TEST_POSTGRES").is_ok_and(|v| v == "required");
        let banner = "\n\n==============================================================\n  \
             POSTGRES TESTS SKIPPED: no `initdb` and `postgres` found.\n  \
             Looked in $SKATE_TEST_POSTGRES_BIN, `pg_config --bindir` and $PATH,\n  \
             or set $SKATE_TEST_POSTGRES_URL to a server you run.\n  \
             The Postgres driver is NOT being tested by this run.\n\
             ==============================================================\n\n";
        assert!(!required, "SKATE_TEST_POSTGRES=required:{banner}");
        shout(banner);
        return None;
    };
    // Its stdin is this process's pipe: when this process ends, `read`
    // returns, and the server is stopped and its directory removed.
    let script = r#"
"$1/postgres" -D "$2/data" -c listen_addresses=127.0.0.1 -c port="$3" -c unix_socket_directories="$2" -c fsync=off -c synchronous_commit=off -c full_page_writes=off >"$2/log" 2>&1 &
pg=$!
trap '' INT TERM HUP
read _ || true
kill -QUIT "$pg" 2>/dev/null
wait "$pg" 2>/dev/null
rm -rf "$2"
"#;
    // A port free when it's picked can be taken before Postgres binds
    // it, by a server another test starts, and then Postgres stops at
    // once: stopping its shell removes its directory, so each try starts
    // from `initdb`, on another port.
    let mut taken = Vec::new();
    for attempt in 0..5 {
        let dir = std::env::temp_dir().join(format!("skate-pg-{}-{attempt}", std::process::id()));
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
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .expect("a free port")
            .port();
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
                    "postgres tests: a throwaway server on 127.0.0.1:{port}, in {}\n",
                    dir.display()
                ));
                let socket_dir = dir.display().to_string().replace('/', "%2F");
                return Some(Server {
                    tcp: format!("postgres://skate@127.0.0.1:{port}/postgres?sslmode=disable"),
                    socket: Some(format!("postgres://skate@{socket_dir}:{port}/postgres")),
                    _supervisor: Some(Mutex::new(supervisor)),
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

/// What `skate.toml` must add for a program to reach the database at
/// `url`: its host and port in `[network] destinations`, or its socket's
/// file in `[files] write`. The throwaway server's port is only known
/// once it's running, so a corpus project can't list it itself.
fn describe_grants(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, rest)| rest);
    let place = rest.split(['/', '?']).next().unwrap_or_default();
    let (host, port) = place.rsplit_once(':').unwrap_or((place, "5432"));
    if let Some(folder) = host.strip_prefix("%2F") {
        let folder = folder.replace("%2F", "/");
        format!("\n[files]\nwrite = ['/{folder}/.s.PGSQL.{port}']\n")
    } else {
        format!("\n[network]\ndestinations = ['postgres://{host}:{port}']\n")
    }
}

/// A copy of `from` in `to`, folders and all.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a folder");
    for entry in std::fs::read_dir(from).expect("the project") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("its type").is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("a copy");
        }
    }
}

/// `skate test` on a project of the repository (`corpus/postgres/database`,
/// `examples/backoffice`), on this database (or
/// SQLite, for the portable project, with none), from a copy whose
/// `skate.toml` lets it reach the database.
fn run(project: &str, url: Option<&str>) -> (String, i32) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(project);
    let dir = tempfile::tempdir().expect("a copy of the project");
    copy(&from, dir.path());
    let config = dir.path().join("skate.toml");
    if let Some(url) = url {
        let mut text = std::fs::read_to_string(&config).expect("skate.toml");
        text.push_str(&describe_grants(url));
        std::fs::write(&config, text).expect("skate.toml");
    }
    let mut command = Command::new(env!("CARGO_BIN_EXE_skate-test"));
    command
        .arg(&config)
        .env_remove("CI")
        .env_remove("DATABASE_URL");
    if let Some(url) = url {
        command.env("DATABASE_URL", url);
    }
    let output = command.output().expect("skate-test runs");
    (
        String::from_utf8(output.stdout).expect("UTF-8"),
        output.status.code().unwrap_or(-1),
    )
}

fn run_portable(url: Option<&str>) -> (String, i32) {
    run("corpus/test/database_portable", url)
}

// One test for the three runs, which recreate the same tables. The
// projects share the database too, but not a table name.
#[test]
fn the_portable_project_reports_the_same_on_postgres() {
    let Some(server) = share_server() else { return };
    let sqlite = run_portable(None);
    assert_eq!(sqlite.1, 0, "on SQLite:\n{}", sqlite.0);
    // Without this, a project that ignored `DATABASE_URL` would pass
    // by running on SQLite three times.
    let nowhere = run_portable(Some(
        "postgres://skate@127.0.0.1:1/postgres?sslmode=disable",
    ));
    assert_ne!(nowhere.1, 0, "a server that isn't there:\n{}", nowhere.0);
    assert!(nowhere.0.contains("connect: "), "{}", nowhere.0);
    let tcp = run_portable(Some(&server.tcp));
    assert_eq!(tcp, sqlite, "over TCP ({}):\n{}", server.tcp, tcp.0);
    if let Some(socket) = &server.socket {
        let unix = run_portable(Some(socket));
        assert_eq!(unix, sqlite, "over a unix socket ({socket}):\n{}", unix.0);
    }
}

#[test]
fn what_only_postgres_has_works_on_postgres() {
    let Some(server) = share_server() else { return };
    let (report, code) = run("corpus/postgres/database", Some(&server.tcp));
    assert_eq!(code, 0, "{report}");
}

/// `corpus/postgres/channels`: under `interceptChannels`, a publish on
/// Postgres is heard when Postgres delivers it: at once outside a
/// transaction, at commit inside one, never after a rollback or a
/// refused commit, and once for the same text twice or from two
/// connections; and a connection is pooled listening to nothing. All
/// nine run, and pass; over a unix socket too.
#[test]
fn an_intercepted_publish_on_postgres_is_heard_when_postgres_delivers_it() {
    let Some(server) = share_server() else { return };
    let mut urls = vec![&server.tcp];
    urls.extend(&server.socket);
    for url in urls {
        let (report, code) = run("corpus/postgres/channels", Some(url));
        assert_eq!(code, 0, "{url}:\n{report}");
        assert!(report.contains("9 passed"), "{url}:\n{report}");
    }
}

/// The back office of the guide `guides/back-office-on-postgres`, on Postgres, its
/// channels intercepted: flags read again when told and when news was
/// lost, a job worked when it's queued, when its news was lost, and by
/// the sweep when nothing was said. Its two tests both run, and pass.
/// `skate-serve`'s `postgres_channels.rs` serves it.
#[test]
fn the_back_office_runs_on_postgres() {
    let Some(server) = share_server() else { return };
    let (report, code) = run("examples/backoffice", Some(&server.tcp));
    assert_eq!(code, 0, "{report}");
    assert!(report.contains("2 passed"), "{report}");
}

/// The progress bar of the guide `guides/progress`, on Postgres,
/// its channels intercepted: a page's stream is sent where the import
/// has got to and then each batch, an import is worked when it's posted
/// and by the sweep when nothing was said, a lost figure ends the
/// streams, and the page is served. Its five tests all run, and pass.
/// `skate-serve`'s `postgres_channels.rs` serves it.
#[test]
fn the_progress_bar_runs_on_postgres() {
    let Some(server) = share_server() else { return };
    let (report, code) = run("examples/progress", Some(&server.tcp));
    assert_eq!(code, 0, "{report}");
    assert!(report.contains("5 passed"), "{report}");
}

/// A query still running when the run's time is up: the run stops
/// promptly, and the query is cancelled on the server rather than left
/// to finish. `skate test` gives each test 30 seconds, so this runs the
/// tests itself, with a limit short enough to wait for.
#[test]
fn a_query_is_cancelled_when_the_run_runs_out_of_time() {
    // What the query sleeps for: far longer than the limit, so a run
    // that waited for it is told from one that didn't by any clock.
    const SLEEP: Duration = Duration::from_secs(60);
    // How long the server may take to act on the cancel: generous for a
    // busy machine, and far short of the sleep, which a query nobody
    // cancelled would still be in.
    const CANCELLED_WITHIN: Duration = Duration::from_secs(10);
    let Some(server) = share_server() else { return };
    let sleeps = run_one_test(
        server,
        &format!(
            "constant slept = db.fetchOne(string, sql`SELECT pg_sleep({})::text`) ?? panic('sleep');",
            SLEEP.as_secs()
        ),
        Duration::from_millis(300),
        None,
    );
    let started = Instant::now();
    let reports = skate_program::testing::run_tests(&sleeps.loaded, sleeps.limits);
    let took = started.elapsed();
    let slept = reports[0].tests[0]
        .failure
        .as_ref()
        .expect("the sleep is stopped");
    assert_eq!(slept.kind, skate_vm::TrapKind::Timeout, "{}", slept.message);
    // 300 ms for the sleep, the cancel sent from a thread of its own; a
    // run that waited for the query would take the whole sleep.
    assert!(
        took < SLEEP / 2,
        "the run took {took:?}, as if they waited for the {SLEEP:?} sleep"
    );
    // Then the server is asked, from a connection of its own, until the
    // sleep is gone: it acts on a cancel when it gets to it, which a
    // busy machine can put off past any one look.
    let looks = run_one_test(
        server,
        "constant running = db.fetchOne(
        integer,
        sql`SELECT count(*)::bigint FROM pg_stat_activity WHERE query LIKE 'SELECT pg_sleep%' AND state = 'active'`,
    ) ?? panic('count');
    assertEqual(running, 0);",
        CANCELLED_WITHIN,
        None,
    );
    let deadline = started + took + CANCELLED_WITHIN;
    loop {
        let reports = skate_program::testing::run_tests(&looks.loaded, looks.limits);
        let Some(failure) = &reports[0].tests[0].failure else {
            break;
        };
        assert!(
            Instant::now() < deadline,
            "the sleep was still running {CANCELLED_WITHIN:?} after the run stopped: {failure:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Rows that don't fit the run's memory stop the run as they arrive,
/// not once every row is in: 200,000 rows of 1,000 bytes are about 200MB,
/// which the driver once read whole before the run's count saw them.
/// The process's own peak is read ([`PEAK`]), and the connection whose
/// rows were left unread isn't given to the next run.
#[test]
fn rows_past_the_memory_limit_stop_as_they_arrive() {
    const LIMIT: usize = 16 << 20;
    let Some(server) = share_server() else { return };
    let many = run_one_test(
        server,
        "constant rows = db.fetchAll(
        string,
        sql`SELECT repeat('x', 1000) FROM generate_series(1, 200000)`,
    ) ?? panic('rows');
    assertEqual(rows.length, 200000);",
        Duration::from_secs(30),
        Some(LIMIT),
    );
    PEAK.reset_peak_usage();
    let before = PEAK.current_usage();
    let reports = skate_program::testing::run_tests(&many.loaded, many.limits);
    let peak = PEAK.peak_usage().saturating_sub(before);
    let stopped = reports[0].tests[0]
        .failure
        .as_ref()
        .expect("the rows don't fit");
    assert_eq!(
        stopped.kind,
        skate_vm::TrapKind::MemoryLimit,
        "{}",
        stopped.message
    );
    assert!(
        peak < 3 * LIMIT,
        "peaked at {}MB under a {}MB limit",
        peak >> 20,
        LIMIT >> 20
    );
    // The nearest wrong answer: rows that fit are all read, on the
    // same server after the stopped query.
    let few = run_one_test(
        server,
        "constant rows = db.fetchAll(
        string,
        sql`SELECT repeat('x', 1000) FROM generate_series(1, 1000)`,
    ) ?? panic('rows');
    assertEqual(rows.length, 1000);",
        Duration::from_secs(30),
        Some(LIMIT),
    );
    let reports = skate_program::testing::run_tests(&few.loaded, few.limits);
    assert_eq!(reports[0].tests[0].failure, None);
}

/// A project whose one test file has one test, `body`, with `db` a
/// handle on the server, loaded to run under a `time` limit and a
/// `memory` one.
struct OneTest {
    _dir: tempfile::TempDir,
    loaded: skate_program::Loaded,
    limits: skate_vm::Limits,
}

fn run_one_test(server: &Server, body: &str, time: Duration, memory: Option<usize>) -> OneTest {
    let dir = tempfile::tempdir().expect("a temporary project");
    std::fs::create_dir(dir.path().join("src")).expect("src/");
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n{}",
            skate_config::read_current_minor(),
            describe_grants(&server.tcp)
        ),
    )
    .expect("skate.toml");
    let source = format!(
        r#"import @skate.sql [sql, Database];
import @skate.test [test, assertEqual];

constant db = Database.configure('{url}') ?? panic('url');

test('runs', () => {{
    {body}
}});
"#,
        url = server.tcp,
    );
    std::fs::write(dir.path().join("src/index.test.sk8"), source).expect("the test file");
    let project =
        skate_semantics::Project::from_config(&dir.path().join("skate.toml")).expect("the project");
    skate_std::set_destinations(
        skate_program::development_destinations(&project).expect("its destinations"),
        true,
    );
    let limits = skate_vm::Limits {
        max_frames: 10_000,
        max_native_depth: 64,
        time: Some(time),
        memory,
        checked: true,
    };
    let loaded = skate_program::load_with(
        &project,
        skate_std::natives(),
        limits,
        &Default::default(),
        skate_program::Tests::Include,
    )
    .unwrap_or_else(|error| panic!("the project loads: {error}"));
    OneTest {
        _dir: dir,
        loaded,
        limits,
    }
}

/// A handler that configures its own `Database` in every request, with
/// the URL a top-level handle has too: each request's handle is new, but
/// the connection the last request gave back is the next one's, and the
/// top level's, so the server sees one backend however many requests
/// there were. A request's end closes nothing the top level's handle
/// pools. `programs`' `handles.rs` has the other services.
#[test]
fn a_database_configured_in_every_run_reuses_one_connection() {
    let Some(server) = share_server() else { return };
    // The pool is the process's, kept by URL, and the other tests here
    // run beside this one: a connection one of them gave back to a pool
    // this test shares would be the next request's, and a second
    // backend. A URL of its own gives it a pool of its own.
    let url = format!(
        "{}{}application_name=reuses_one_connection",
        server.tcp,
        if server.tcp.contains('?') { '&' } else { '?' }
    );
    let dir = tempfile::tempdir().expect("a temporary project");
    std::fs::create_dir(dir.path().join("src")).expect("src/");
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n{}",
            skate_config::read_current_minor(),
            describe_grants(&url)
        ),
    )
    .expect("skate.toml");
    let source = format!(
        r#"import @skate.sql [sql, Database];

constant kept = Database.configure('{url}') ?? panic('kept');

export constant backend = (): integer => {{
    constant db = Database.configure('{url}') ?? panic('url');
    return db.fetchOne(integer, sql`SELECT pg_backend_pid()::bigint`) ?? panic('pid');
}};

export constant keptBackend = (): integer =>
    kept.fetchOne(integer, sql`SELECT pg_backend_pid()::bigint`) ?? panic('kept pid');
"#
    );
    std::fs::write(dir.path().join("src/index.sk8"), source).expect("the source");
    let project =
        skate_semantics::Project::from_config(&dir.path().join("skate.toml")).expect("the project");
    skate_std::set_destinations(
        skate_program::development_destinations(&project).expect("its destinations"),
        true,
    );
    let limits = skate_vm::Limits {
        max_frames: 10_000,
        max_native_depth: 64,
        time: Some(Duration::from_secs(30)),
        memory: None,
        checked: true,
    };
    let loaded = skate_program::load_with(
        &project,
        skate_std::natives(),
        limits,
        &Default::default(),
        skate_program::Tests::LeaveOut,
    )
    .unwrap_or_else(|error| panic!("the project loads: {error}"));
    let call = |name: &str| {
        let function = loaded.entry_function(name).expect("the function");
        let value = loaded.run(limits).call(function, Vec::new());
        value
            .unwrap_or_else(|trap| panic!("`{name}` stopped: {trap}"))
            .as_int()
    };
    let first = call("backend");
    let backends: std::collections::HashSet<i64> = (1..100).map(|_| call("backend")).collect();
    assert_eq!(
        backends,
        [first].into(),
        "every request used the first's connection"
    );
    assert_eq!(call("keptBackend"), first);
    assert_eq!(
        skate_std::kept(&url),
        skate_std::Kept {
            handles: 0,
            idle: 1
        }
    );
}

/// A connection is reset as it goes back to the pool, and one whose
/// reset fails is closed rather than pooled. Here the run's connection
/// to `url` had its backend ended, from the run's other connection,
/// while the run still held it: nothing has read the server's goodbye
/// yet, so the reset is what finds it. The other connection, healthy,
/// is pooled.
#[test]
fn a_connection_whose_reset_fails_is_not_pooled() {
    let Some(server) = share_server() else { return };
    // URLs of their own, for pools of their own (see
    // `a_database_configured_in_every_run_reuses_one_connection`).
    let named = |name: &str| {
        format!(
            "{}{}application_name={name}",
            server.tcp,
            if server.tcp.contains('?') { '&' } else { '?' }
        )
    };
    let ended = named("reset_fails");
    let other = named("reset_fails_other");
    let source = format!(
        r#"import @skate.sql [sql, Database];

export constant main = (): string => {{
    constant ended = Database.configure('{ended}') ?? panic('ended');
    constant other = Database.configure('{other}') ?? panic('other');
    constant pid = ended.fetchOne(integer, sql`SELECT pg_backend_pid()::bigint`) ?? panic('pid');
    constant gone = other.fetchOne(boolean, sql`SELECT pg_terminate_backend({{pid}}::integer, 10000)`) ?? panic('terminate');
    return `{{gone}}`;
}};
"#
    );
    let gone = run_main(&describe_grants(&ended), &source, Duration::from_secs(30))
        .unwrap_or_else(|trap| panic!("the program stopped: {trap}"));
    assert_eq!(gone, "true", "the backend ended within the wait");
    assert_eq!(
        skate_std::kept(&ended),
        skate_std::Kept {
            handles: 0,
            idle: 0
        }
    );
    assert_eq!(
        skate_std::kept(&other),
        skate_std::Kept {
            handles: 0,
            idle: 1
        }
    );
}

/// A supervised server for one test, stopped when it's dropped.
struct Stops(Child);

impl Drop for Stops {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

/// `der` as PEM, for Postgres and `sslrootcert` to read.
fn encode_pem(label: &str, der: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in der.chunks(3) {
        let bits = chunk.iter().enumerate().fold(0u32, |bits, (at, byte)| {
            bits | u32::from(*byte) << (16 - 8 * at)
        });
        for at in 0..4 {
            if at <= chunk.len() {
                text.push(DIGITS[(bits >> (18 - 6 * at) & 63) as usize] as char);
            } else {
                text.push('=');
            }
        }
    }
    let lines: Vec<&str> = text
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).expect("base64"))
        .collect();
    format!(
        "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
        lines.join("\n")
    )
}

/// A throwaway certificate authority.
fn make_authority(name: &str) -> rcgen::CertifiedIssuer<'static, rcgen::KeyPair> {
    let key = rcgen::KeyPair::generate().expect("a key");
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).expect("parameters");
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, name);
    rcgen::CertifiedIssuer::self_signed(params, key).expect("an authority")
}

/// What a program connecting to `url` is told: `1` for a query that
/// ran, or the `ConnectError`'s message.
fn try_connecting(url: &str, grants: &str) -> String {
    let source = format!(
        r#"import @skate.errors [ConnectError, DecodeError];
import @skate.sql [sql, Database, DatabaseError, RowCountError];

constant db = Database.configure('{url}') ?? panic('configure');

constant asked = (): Result<string, DatabaseError | DecodeError | RowCountError> => {{
    constant one = try db.fetchOne(integer, sql`SELECT 1::bigint`);
    return ok(`{{one}}`);
}};

export constant main = (): string =>
    asked().catch((error) =>
        ok(
            match (error) {{
                e: ConnectError => `connect: {{e.message}}`,
                e: Error => `other: {{e.message}}`,
            }},
        ));
"#
    );
    run_main(grants, &source, Duration::from_secs(30))
        .unwrap_or_else(|trap| panic!("the program stopped: {trap}"))
}

/// Runs `source`'s `main`, which returns a string, on this thread under
/// a `time` limit, in a project whose `skate.toml` has `grants`: this
/// thread's, so a file `sslrootcert` names can be read.
fn run_main(grants: &str, source: &str, time: Duration) -> Result<String, skate_vm::Trap> {
    load_main(grants, source, time).run()
}

/// [`run_main`]'s program, loaded and not yet run: a test can time the
/// run without the compile, which a busy machine can make take as long
/// as the run itself.
struct Main {
    _dir: tempfile::TempDir,
    loaded: skate_program::Loaded,
    limits: skate_vm::Limits,
}

impl Main {
    /// Runs `main` on this thread, which [`load_main`] gave the
    /// project's grants.
    fn run(&self) -> Result<String, skate_vm::Trap> {
        let main = self.loaded.entry_function("main").expect("main");
        self.loaded
            .run(self.limits)
            .call(main, Vec::new())
            .map(|value| value.as_str().to_string())
    }
}

fn load_main(grants: &str, source: &str, time: Duration) -> Main {
    let dir = tempfile::tempdir().expect("a temporary project");
    std::fs::create_dir(dir.path().join("src")).expect("src/");
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n{grants}",
            skate_config::read_current_minor()
        ),
    )
    .expect("skate.toml");
    std::fs::write(dir.path().join("src/index.sk8"), source).expect("the source");
    let project =
        skate_semantics::Project::from_config(&dir.path().join("skate.toml")).expect("the project");
    skate_std::set_destinations(
        skate_program::development_destinations(&project).expect("its destinations"),
        true,
    );
    skate_std::set_files(
        skate_program::development_files(&project).expect("its files"),
        true,
    );
    let limits = skate_vm::Limits {
        max_frames: 10_000,
        max_native_depth: 64,
        time: Some(time),
        memory: None,
        checked: true,
    };
    let loaded = skate_program::load_with(
        &project,
        skate_std::natives(),
        limits,
        &Default::default(),
        skate_program::Tests::LeaveOut,
    )
    .unwrap_or_else(|error| panic!("the program loads: {error}"));
    Main {
        _dir: dir,
        loaded,
        limits,
    }
}

/// TLS to a Postgres of the test's own, whose certificate for
/// `localhost` a throwaway authority signed: verified against that
/// authority when `sslrootcert` names it, and each refusal saying why
/// in plain words, as Redis's do (the wording is `tls.rs`'s, shared):
/// an authority this machine doesn't trust, another authority named,
/// and a certificate for another name.
#[test]
fn a_refused_certificate_says_why() {
    let Some(tls) = start_tls_server() else {
        return;
    };
    let (port, ca, other) = (tls.port, &tls.ca, &tls.other);
    let grants = |host: &str| {
        format!(
            "[network]\ndestinations = ['postgres://{host}:{port}']\n[files]\nread = ['{ca}', '{other}']\n"
        )
    };
    let url = |host: &str, root: Option<&str>| {
        let root = root.map_or_else(String::new, |root| format!("&sslrootcert={root}"));
        format!("postgres://skate@{host}:{port}/postgres?sslmode=require{root}")
    };
    // The URL has no password, so it's shown as written.
    let refused = |url: &str, host: &str, reason: &str| {
        assert_eq!(
            try_connecting(url, &grants(host)),
            format!("connect: couldn't connect to {url}: {reason}")
        );
    };
    assert_eq!(
        try_connecting(&url("localhost", Some(ca)), &grants("localhost")),
        "1"
    );
    refused(
        &url("localhost", None),
        "localhost",
        "the server's certificate isn't signed by an authority this machine trusts: if your own authority signed it, name that authority's certificate with `sslrootcert`",
    );
    refused(
        &url("localhost", Some(other)),
        "localhost",
        &format!(
            "the server's certificate isn't signed by the authority in `sslrootcert` (`{other}`): name the certificate of the authority that signed the server's"
        ),
    );
    refused(
        &url("127.0.0.1", Some(ca)),
        "127.0.0.1",
        "the server's certificate is for `localhost`, not `127.0.0.1`: connect to it by a name the certificate holds, or give the server a certificate for `127.0.0.1`",
    );
}

/// A Postgres of a test's own with TLS on, on 127.0.0.1 at `port`, its
/// certificate for `localhost` signed by the authority in `ca`; `other`
/// is another authority's. Stopped when it's dropped.
struct TlsServer {
    port: u16,
    ca: String,
    other: String,
    _server: Stops,
    _dir: tempfile::TempDir,
}

fn start_tls_server() -> Option<TlsServer> {
    share_server()?;
    let Some(bin) = find_bin_dir() else {
        shout("postgres tests: no `initdb` of the tests' own; the TLS tests are skipped\n");
        return None;
    };
    let dir = tempfile::tempdir().expect("a folder for the server");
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
        .arg(dir.path().join("data"))
        .output()
        .expect("initdb runs");
    assert!(
        out.status.success(),
        "initdb: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let signer = make_authority("Skate test authority");
    let other = make_authority("Another authority");
    let key = rcgen::KeyPair::generate().expect("a key");
    let certified = rcgen::CertificateParams::new(vec!["localhost".to_string()])
        .expect("parameters")
        .signed_by(&key, &signer)
        .expect("a certificate");
    let write = |name: &str, text: String| {
        let path = dir.path().join(name);
        std::fs::write(&path, text).expect("a certificate file");
        path.display().to_string()
    };
    let ca = write("ca.pem", encode_pem("CERTIFICATE", signer.der()));
    let other = write("other.pem", encode_pem("CERTIFICATE", other.der()));
    let cert = write("server.pem", encode_pem("CERTIFICATE", certified.der()));
    let private = write(
        "server.key",
        encode_pem("PRIVATE KEY", &key.serialize_der()),
    );
    // Postgres won't read a key others may.
    std::fs::set_permissions(
        &private,
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )
    .expect("the key's permissions");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port();
    let script = r#"
"$1/postgres" -D "$2/data" -c listen_addresses=127.0.0.1 -c port="$3" -c unix_socket_directories="$2" -c fsync=off -c ssl=on -c ssl_cert_file="$4" -c ssl_key_file="$5" >"$2/log" 2>&1 &
pg=$!
trap '' INT TERM HUP
read _ || true
kill -QUIT "$pg" 2>/dev/null
wait "$pg" 2>/dev/null
"#;
    let server = Stops(
        Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .arg("sh")
            .arg(&bin)
            .arg(dir.path())
            .arg(port.to_string())
            .arg(&cert)
            .arg(&private)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the supervising shell starts"),
    );
    let log = dir.path().join("log");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !std::fs::read_to_string(&log)
        .is_ok_and(|text| text.contains("ready to accept connections"))
    {
        assert!(
            Instant::now() < deadline,
            "Postgres with TLS didn't start:\n{}",
            std::fs::read_to_string(&log).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    Some(TlsServer {
        port,
        ca,
        other,
        _server: server,
        _dir: dir,
    })
}

/// A cancel that takes a second to reach the server, as one to a
/// database far away can: it's sent from a thread of its own with time
/// to arrive, so the run stops at once and the query is still
/// cancelled. Over TLS, since a cancel without it is written and done
/// without waiting for the server, and one over TLS waits for the
/// server's answer to its `SSLRequest` first. The nearest wrong answer,
/// a cancel given up after 250 ms while the run waits, leaves the query
/// sleeping.
#[test]
fn a_slow_cancel_still_reaches_the_server() {
    const DELAY: Duration = Duration::from_secs(1);
    // How long the server may take to act on the cancel once it has it.
    const CANCELLED_WITHIN: Duration = Duration::from_secs(10);
    let Some(tls) = start_tls_server() else {
        return;
    };
    let ca = &tls.ca;
    let proxy = start_slow_proxy(tls.port, DELAY);
    let at = |port: u16| {
        (
            format!("postgres://skate@localhost:{port}/postgres?sslmode=require&sslrootcert={ca}"),
            format!(
                "[network]\ndestinations = ['postgres://localhost:{port}']\n[files]\nread = ['{ca}']\n"
            ),
        )
    };
    let program = |url: &str, query: &str| {
        format!(
            r#"import @skate.sql [sql, Database];

constant db = Database.configure('{url}') ?? panic('configure');

export constant main = (): string => match (db.fetchOne(string, sql`{query}`)) {{
    e: Error => `failed: {{e.message}}`,
    text: string => text,
}};
"#
        )
    };
    let (url, grants) = at(proxy);
    let sleeps = load_main(
        &grants,
        &program(&url, "SELECT pg_sleep(60)::text"),
        Duration::from_millis(300),
    );
    // The run alone is timed: compiling the program first can take most
    // of a second on a busy machine, and says nothing about the cancel.
    let started = Instant::now();
    let slept = sleeps.run();
    let took = started.elapsed();
    let trap = slept.expect_err("the sleep is stopped");
    assert_eq!(trap.kind, skate_vm::TrapKind::Timeout, "{}", trap.message);
    assert!(
        took < DELAY,
        "the run took {took:?}, as if it waited for the cancel"
    );
    // Then the server is asked directly until the sleep is gone.
    let (url, grants) = at(tls.port);
    let count = program(
        &url,
        "SELECT count(*)::text FROM pg_stat_activity WHERE query LIKE 'SELECT pg_sleep%' AND state = 'active'",
    );
    let deadline = started + DELAY + CANCELLED_WITHIN;
    loop {
        let running = run_main(&grants, &count, Duration::from_secs(10)).expect("counted");
        if running == "0" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the sleep was still running {CANCELLED_WITHIN:?} after its cancel was due: {running}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A proxy on 127.0.0.1 for the server on `port` there, passing the
/// first connection straight on and holding each later one (a
/// cancel's) for `delay` first: its port.
fn start_slow_proxy(port: u16, delay: Duration) -> u16 {
    use std::net::{Shutdown, TcpListener, TcpStream};
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let proxy = listener.local_addr().expect("its address").port();
    std::thread::spawn(move || {
        for (n, client) in listener.incoming().enumerate() {
            let Ok(client) = client else { continue };
            std::thread::spawn(move || {
                if n > 0 {
                    std::thread::sleep(delay);
                }
                let Ok(upstream) = TcpStream::connect(("127.0.0.1", port)) else {
                    return;
                };
                let (Ok(mut from_client), Ok(mut to_upstream)) =
                    (client.try_clone(), upstream.try_clone())
                else {
                    return;
                };
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut from_client, &mut to_upstream);
                    let _ = to_upstream.shutdown(Shutdown::Write);
                });
                let (mut from_upstream, mut to_client) = (upstream, client);
                let _ = std::io::copy(&mut from_upstream, &mut to_client);
                let _ = to_client.shutdown(Shutdown::Write);
            });
        }
    });
    proxy
}
