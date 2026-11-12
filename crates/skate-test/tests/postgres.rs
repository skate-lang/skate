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

fn portable(url: Option<&str>) -> (String, i32) {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/test/database_portable/skate.toml");
    let mut command = Command::new(env!("CARGO_BIN_EXE_skate-test"));
    command
        .arg(project)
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

// One test, not two: the runs share one database, and each recreates
// the project's tables.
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
