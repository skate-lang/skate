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
//! instead (TCP only). With neither, the tests are skipped *loudly*,
//! and `SKATE_TEST_POSTGRES=required` makes that a failure.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

struct Server {
    tcp: String,
    socket: Option<String>,
    _supervisor: Option<Mutex<Child>>,
}

fn bin_dir() -> Option<PathBuf> {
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

fn server() -> Option<&'static Server> {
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
    let Some(bin) = bin_dir() else {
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
    let dir = std::env::temp_dir().join(format!("skate-pg-{}", std::process::id()));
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
    let supervisor = Command::new("/bin/sh")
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
        .expect("the supervising shell starts");
    let log = dir.join("log");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !std::fs::read_to_string(&log)
        .is_ok_and(|text| text.contains("ready to accept connections"))
    {
        assert!(
            Instant::now() < deadline,
            "Postgres didn't start:\n{}",
            std::fs::read_to_string(&log).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    shout(&format!(
        "postgres tests: a throwaway server on 127.0.0.1:{port}, in {}\n",
        dir.display()
    ));
    let socket_dir = dir.display().to_string().replace('/', "%2F");
    Some(Server {
        tcp: format!("postgres://skate@127.0.0.1:{port}/postgres?sslmode=disable"),
        socket: Some(format!("postgres://skate@{socket_dir}:{port}/postgres")),
        _supervisor: Some(Mutex::new(supervisor)),
    })
}

/// What `skate.toml` must add for a program to reach the database at
/// `url`: its host and port in `[network] destinations`, or its socket's
/// file in `[files] write`. The throwaway server's port is only known
/// once it's running, so a corpus project can't list it itself.
fn grants(url: &str) -> String {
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

/// `skate test` on a project under `corpus/`, on this database (or
/// SQLite, for the portable project, with none), from a copy whose
/// `skate.toml` lets it reach the database.
fn run(project: &str, url: Option<&str>) -> (String, i32) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus")
        .join(project);
    let dir = tempfile::tempdir().expect("a copy of the project");
    copy(&from, dir.path());
    let config = dir.path().join("skate.toml");
    if let Some(url) = url {
        let mut text = std::fs::read_to_string(&config).expect("skate.toml");
        text.push_str(&grants(url));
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

fn portable(url: Option<&str>) -> (String, i32) {
    run("test/database_portable", url)
}

// One test for the three runs, which recreate the same tables. The
// projects share the database too, but not a table name.
#[test]
fn the_portable_project_reports_the_same_on_postgres() {
    let Some(server) = server() else { return };
    let sqlite = portable(None);
    assert_eq!(sqlite.1, 0, "on SQLite:\n{}", sqlite.0);
    // Without this, a project that ignored `DATABASE_URL` would pass
    // by running on SQLite three times.
    let nowhere = portable(Some(
        "postgres://skate@127.0.0.1:1/postgres?sslmode=disable",
    ));
    assert_ne!(nowhere.1, 0, "a server that isn't there:\n{}", nowhere.0);
    assert!(nowhere.0.contains("connect: "), "{}", nowhere.0);
    let tcp = portable(Some(&server.tcp));
    assert_eq!(tcp, sqlite, "over TCP ({}):\n{}", server.tcp, tcp.0);
    if let Some(socket) = &server.socket {
        let unix = portable(Some(socket));
        assert_eq!(unix, sqlite, "over a unix socket ({socket}):\n{}", unix.0);
    }
}

#[test]
fn what_only_postgres_has_works_on_postgres() {
    let Some(server) = server() else { return };
    let (report, code) = run("postgres/database", Some(&server.tcp));
    assert_eq!(code, 0, "{report}");
}

/// A query still running when the run's time is up: the run stops
/// promptly, and the query is cancelled on the server rather than left
/// to finish. `skate test` gives each test 30 seconds, so this runs the
/// tests itself, with a limit short enough to wait for.
#[test]
fn a_query_is_cancelled_when_the_run_runs_out_of_time() {
    let Some(server) = server() else { return };
    let dir = tempfile::tempdir().expect("a temporary project");
    std::fs::create_dir(dir.path().join("src")).expect("src/");
    std::fs::write(
        dir.path().join("skate.toml"),
        format!("[project]\nskate = '0.2'\n{}", grants(&server.tcp)),
    )
    .expect("skate.toml");
    // The second test asks the server whether the first one's sleep is
    // still running, from a connection of its own.
    let source = format!(
        r#"import @skate.sql [sql, Database];
import @skate.test [it, assertEqual];

constant db = Database.configure('{url}') ?? panic('url');

it('sleeps past the limit', () => {{
    constant slept = db.one(string, sql`SELECT pg_sleep(30)::text`) ?? panic('sleep');
}});

it('finds the sleep gone', () => {{
    constant running = db.one(
        integer,
        sql`SELECT count(*)::bigint FROM pg_stat_activity WHERE query LIKE 'SELECT pg_sleep%' AND state = 'active'`,
    ) ?? panic('count');
    assertEqual(running, 0);
}});
"#,
        url = server.tcp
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
        time: Some(Duration::from_millis(300)),
        memory: None,
    };
    let loaded = skate_program::load_with(
        &project,
        skate_std::natives(),
        limits,
        &Default::default(),
        skate_program::Tests::Include,
    )
    .unwrap_or_else(|error| panic!("the project loads: {error}"));
    let started = Instant::now();
    let reports = skate_program::testing::run_tests(&loaded, limits);
    let took = started.elapsed();
    let tests = &reports[0].tests;
    let slept = tests[0].failure.as_ref().expect("the sleep is stopped");
    assert_eq!(slept.kind, skate_vm::TrapKind::Timeout, "{}", slept.message);
    assert!(tests[1].failure.is_none(), "{:?}", tests[1].failure);
    // 300 ms for the sleep and its cancel (at most 250 ms more), then
    // the second test: far from the sleep's 30 seconds.
    assert!(took < Duration::from_secs(5), "the tests took {took:?}");
}
