//! `@skate.redis` against servers: `corpus/redis/client` on a real
//! Redis, and what needs more than one program can see from inside a
//! run: the pool across runs, a unix socket and its grant, TLS, the
//! run's memory and time limits, the replies no honest server sends,
//! from a scripted listener, a lock given back when its run ends, two
//! processes sharing one session, and the session cases of
//! `corpus/features` run again on Redis.
//!
//! The real server is a throwaway, as `postgres.rs`'s is: `redis-server`
//! on a free loopback port and a socket in a temporary directory, run by
//! a shell that stops it and removes the directory when this process
//! ends, however it ends. `SKATE_TEST_REDIS_BIN` names the directory
//! holding `redis-server` (otherwise `PATH`); `SKATE_TEST_REDIS_URL`
//! uses a server you already run instead (`redis://host:port`, TCP
//! only, with `DEBUG` enabled for local connections and no password on
//! the default user). With neither, the tests that need a server are
//! skipped *loudly*, and `SKATE_TEST_REDIS=required` makes that a
//! failure. The scripted listener's tests always run.
//!
//! The command template's own cases are in `corpus/features/
//! redis_commands`, and the call's shape at every stage in
//! `corpus/features/redis_call`.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex, OnceLock};
use std::time::{Duration, Instant};

use skate_resp::{Decoder, Frame, Progress};
use skate_vm::{Limits, Trap, TrapKind, Value};

struct Server {
    /// `127.0.0.1:6379`.
    host: String,
    /// The throwaway server's socket; `None` for one you run.
    socket: Option<PathBuf>,
    _supervisor: Option<Mutex<Stops>>,
}

/// Straight to the terminal: the test harness captures `eprintln!`, and
/// a skip nobody sees is how a client goes untested for months.
fn shout(text: &str) {
    let _ = std::io::stderr().write_all(text.as_bytes());
}

fn find_bin_dir() -> Option<PathBuf> {
    let has = |dir: &Path| dir.join("redis-server").is_file();
    if let Some(dir) = std::env::var_os("SKATE_TEST_REDIS_BIN").map(PathBuf::from) {
        return has(&dir).then_some(dir);
    }
    std::env::split_paths(&std::env::var_os("PATH")?).find(|dir| has(dir))
}

fn share_server() -> Option<&'static Server> {
    static SERVER: OnceLock<Option<Server>> = OnceLock::new();
    SERVER.get_or_init(start).as_ref()
}

fn start() -> Option<Server> {
    if let Ok(url) = std::env::var("SKATE_TEST_REDIS_URL") {
        let rest = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
        let host = rest
            .split(['/', '?'])
            .next()
            .unwrap_or_default()
            .to_string();
        return Some(Server {
            host,
            socket: None,
            _supervisor: None,
        });
    }
    let Some(bin) = find_bin_dir() else {
        let required = std::env::var("SKATE_TEST_REDIS").is_ok_and(|v| v == "required");
        let banner = "\n\n==============================================================\n  \
             REDIS TESTS SKIPPED: no `redis-server` found.\n  \
             Looked in $SKATE_TEST_REDIS_BIN and $PATH,\n  \
             or set $SKATE_TEST_REDIS_URL to a server you run.\n  \
             The Redis client is NOT being tested against a server by this run.\n\
             ==============================================================\n\n";
        assert!(!required, "SKATE_TEST_REDIS=required:{banner}");
        shout(banner);
        return None;
    };
    // A port free when it's picked can be taken before Redis binds it,
    // by a server another test starts, and then Redis stops at once:
    // stopping its shell removes its directory, so each try has a
    // directory of its own, on another port.
    let mut taken = Vec::new();
    for attempt in 0..5 {
        let dir =
            std::env::temp_dir().join(format!("skate-redis-{}-{attempt}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        let port = pick_free_port();
        let socket = dir.join("redis.sock").display().to_string();
        let supervisor = Stops(start_supervised(
            &bin,
            &dir,
            &[
                "--port",
                &port.to_string(),
                "--bind",
                "127.0.0.1",
                "--unixsocket",
                &socket,
                "--unixsocketperm",
                "700",
                "--enable-debug-command",
                "local",
            ],
        ));
        match wait_for_start(&dir, "Redis") {
            Started::Ready => {
                shout(&format!(
                    "redis tests: a throwaway server on 127.0.0.1:{port}, in {}\n",
                    dir.display()
                ));
                return Some(Server {
                    host: format!("127.0.0.1:{port}"),
                    socket: Some(dir.join("redis.sock")),
                    _supervisor: Some(Mutex::new(supervisor)),
                });
            }
            Started::UnknownSetting => panic!(
                "Redis didn't know a setting it was given:\n{}",
                std::fs::read_to_string(dir.join("log")).unwrap_or_default()
            ),
            Started::PortTaken(log) => taken.push(log),
        }
    }
    panic!(
        "Redis found each port it was given taken:\n{}",
        taken.join("\n")
    );
}

/// `redis-server` from `bin` with `arguments`, keeping nothing on disk
/// but its log in `dir` (and what it prints before it opens the log), run by a shell whose stdin is this process's
/// pipe: when this process ends, or the `Child` is dropped, `read`
/// returns, and the server is stopped and `dir` removed.
fn start_supervised(bin: &Path, dir: &Path, arguments: &[&str]) -> Child {
    let script = r#"
bin="$1"; dir="$2"; shift 2
"$bin/redis-server" "$@" --save "" --appendonly no --dir "$dir" --logfile "$dir/log" 2>"$dir/err" &
redis=$!
trap '' INT TERM HUP
read _ || true
kill "$redis" 2>/dev/null
wait "$redis" 2>/dev/null
rm -rf "$dir"
"#;
    Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .arg("sh")
        .arg(bin)
        .arg(dir)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the supervising shell starts")
}

/// A supervised server for one test, stopped when it's dropped.
struct Stops(Child);

impl Drop for Stops {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

fn pick_free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port()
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

/// `skate test` on `corpus/redis/client`, with `REDIS_HOST` naming
/// `host`, from a copy whose `skate.toml` lists it.
fn run_client_project(host: &str) -> (String, i32) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/redis/client");
    let dir = tempfile::tempdir().expect("a copy of the project");
    copy(&from, dir.path());
    let config = dir.path().join("skate.toml");
    let mut text = std::fs::read_to_string(&config).expect("skate.toml");
    text.push_str(&format!("\n[network]\ndestinations = ['redis://{host}']\n"));
    std::fs::write(&config, text).expect("skate.toml");
    let output = Command::new(env!("CARGO_BIN_EXE_skate-test"))
        .arg(&config)
        .env_remove("CI")
        .env("REDIS_HOST", host)
        .output()
        .expect("skate-test runs");
    (
        String::from_utf8(output.stdout).expect("UTF-8"),
        output.status.code().unwrap_or(-1),
    )
}

#[test]
fn the_client_project_passes_on_a_real_server() {
    let Some(server) = share_server() else { return };
    // Without this, a project that ignored `REDIS_HOST` would pass by
    // reaching some other server.
    let (nowhere, code) = run_client_project("127.0.0.1:1");
    assert_ne!(code, 0, "a server that isn't there:\n{nowhere}");
    assert!(
        nowhere.contains("nothing is listening at 127.0.0.1:1"),
        "{nowhere}"
    );
    let (report, code) = run_client_project(&server.host);
    assert_eq!(code, 0, "{report}");
    assert!(report.contains(" 0 failed"), "{report}");
}

/// `skate test` on `examples/<name>`, with `REDIS_URL` naming the
/// server at `host`, from a copy whose `skate.toml` lists it.
fn run_example(name: &str, host: &str) -> (String, i32) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name);
    let dir = tempfile::tempdir().expect("a copy of the project");
    copy(&from, dir.path());
    let config = dir.path().join("skate.toml");
    let mut text = std::fs::read_to_string(&config).expect("skate.toml");
    text.push_str(&format!("\n[network]\ndestinations = ['redis://{host}']\n"));
    std::fs::write(&config, text).expect("skate.toml");
    let output = Command::new(env!("CARGO_BIN_EXE_skate-test"))
        .arg(&config)
        .env_remove("CI")
        .env("REDIS_URL", format!("redis://{host}"))
        .output()
        .expect("skate-test runs");
    (
        String::from_utf8(output.stdout).expect("UTF-8"),
        output.status.code().unwrap_or(-1),
    )
}

/// The chat of the guide `guides/chat`, on a real Redis, which
/// keeps its sessions, its channels intercepted: a line reaches the room
/// and nobody else, a visitor with no session is refused, a sign-out
/// closes that visitor's connections and an open one keeps its session
/// until its lifetime, and the thousandth line is the last. Its four
/// tests all run, and pass. `skate-serve`'s `channels.rs` serves it.
#[test]
fn the_chat_runs_on_a_real_server() {
    let Some(server) = share_server() else { return };
    let (report, code) = run_example("chat", &server.host);
    assert_eq!(code, 0, "{report}");
    assert!(report.contains("4 passed"), "{report}");
}

/// The inbox of `@skate.broadcast.sk8`'s page, the same primitives
/// arranged nothing like `@skate.broadcast`, on a real Redis, which
/// keeps who is online: a notification reaches its user's connections
/// only, a user's channel is listened to only while they have one, the
/// heartbeat renews the online key every 30 seconds until the
/// connection closes, and a gap closes the user's connections. Its four
/// tests all run, and pass.
#[test]
fn the_inbox_runs_on_a_real_server() {
    let Some(server) = share_server() else { return };
    let (report, code) = run_example("inbox", &server.host);
    assert_eq!(code, 0, "{report}");
    assert!(report.contains("4 passed"), "{report}");
}

/// A run's limits for these programs: generous, but bounded.
const LIMITS: Limits = Limits {
    max_frames: 10_000,
    max_native_depth: 64,
    time: Some(Duration::from_secs(30)),
    memory: None,
    checked: true,
};

/// A project in a temporary folder: `src/index.sk8` holding `source`
/// and `skate.toml` with `config` after its `[project]` table, loaded
/// with what its `skate.toml` grants set for this thread.
struct Program {
    _dir: tempfile::TempDir,
    project: skate_semantics::Project,
    loaded: skate_program::Loaded,
}

impl Program {
    fn new(source: &str, config: &str) -> Program {
        let dir = tempfile::tempdir().expect("a temporary project");
        std::fs::create_dir(dir.path().join("src")).expect("src/");
        std::fs::write(
            dir.path().join("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n{config}",
                skate_config::read_current_minor()
            ),
        )
        .expect("skate.toml");
        std::fs::write(dir.path().join("src/index.sk8"), source).expect("the source");
        let project = skate_semantics::Project::from_config(&dir.path().join("skate.toml"))
            .expect("the project");
        grant(&project);
        let loaded = skate_program::load_with(
            &project,
            skate_std::natives(),
            LIMITS,
            &Default::default(),
            skate_program::Tests::LeaveOut,
        )
        .unwrap_or_else(|error| panic!("the program loads: {error}\n{source}"));
        Program {
            _dir: dir,
            project,
            loaded,
        }
    }

    /// The function `name` called in a run of its own, under `limits`.
    fn run(&self, name: &str, limits: Limits) -> Result<Value, Trap> {
        let function = self.loaded.entry_function(name).expect("the function");
        self.loaded.run(limits).call(function, Vec::new())
    }

    /// The text `name` gives, in a run of its own.
    fn text(&self, name: &str) -> String {
        match self.run(name, LIMITS) {
            Ok(value) => value.as_str().to_string(),
            Err(trap) => panic!("`{name}` stopped: {trap}"),
        }
    }

    fn integer(&self, name: &str) -> i64 {
        match self.run(name, LIMITS) {
            Ok(value) => value.as_int(),
            Err(trap) => panic!("`{name}` stopped: {trap}"),
        }
    }
}

/// What `project`'s `skate.toml` lets it reach, for this thread.
fn grant(project: &skate_semantics::Project) {
    skate_std::set_destinations(
        skate_program::development_destinations(project).expect("its destinations"),
        true,
    );
    skate_std::set_files(
        skate_program::development_files(project).expect("its files"),
        true,
    );
}

/// A program with one server, `cache` at `url` (with `options` after
/// it in `configure`), and functions that each run one command: `get`
/// and `count` say what `GET k` gave as text and as an integer, or how
/// it failed; `ping` and `id` must succeed; `block` waits on a list
/// nothing pushes to.
fn load_client_program(url: &str, options: &str, config: &str) -> Program {
    let source = format!(
        r#"import @skate.errors [ConnectError, DecodeError];
import @skate.redis [redis, CommandError, Redis, RedisCommand, RedisError];
import @skate.timestamp [Duration];

constant cache = Redis.configure('{url}'{options}) ?? panic('configure');

constant said = (result: Result<string, RedisError | DecodeError>): string =>
    result.catch((error) =>
        ok(
            match (error) {{
                e: ConnectError => `connect: {{e.message}}`,
                e: CommandError => `{{e.code ?? 'null'}}: {{e.message}}`,
                e: DecodeError => `decode: {{e.message}}`,
            }},
        ));

constant text = (): Result<string, RedisError | DecodeError> => {{
    constant reply = try cache.call(string, redis`GET k`);
    return ok(reply);
}};

constant number = (): Result<string, RedisError | DecodeError> => {{
    constant reply = try cache.call(integer, redis`GET k`);
    return ok(`{{reply}}`);
}};

constant popped = (): Result<string, RedisError | DecodeError> => {{
    try cache.call(string[] | null, redis`BLPOP skate-test:never 0`);
    return ok('popped');
}};

export constant get = (): string => said(text());
export constant count = (): string => said(number());
export constant block = (): string => said(popped());
export constant ping = (): string => cache.call(string, redis`PING`) ?? panic('ping');
export constant id = (): integer => cache.call(integer, redis`CLIENT ID`) ?? panic('id');
export constant length = (): integer => (cache.call(bytes, redis`GET k`) ?? panic('get')).length;
export constant info = (): string => cache.call(string, redis`CLIENT INFO`) ?? panic('info');

constant three = (): Result<string, RedisError | DecodeError> => {{
    constant replies = try cache.sendPipeline(integer[], [redis`GET a`, redis`GET b`, redis`GET c`]);
    return ok(replies.map((n) => `{{n}}`).join(','));
}};

export constant pipe = (): string => said(three());
export constant lengths = (): integer => {{
    constant replies = cache.sendPipeline(bytes[], [redis`GET a`, redis`GET b`]) ?? panic('get');
    return (replies[0]?.length ?? 0) + (replies[1]?.length ?? 0);
}};
constant commands: RedisCommand[] = [];
export constant empty = (): string => {{
    cache.sendPipeline(integer[], commands) ?? panic('nothing');
    return 'sent';
}};
"#
    );
    Program::new(&source, config)
}

/// What a scripted listener answers a command with.
#[derive(Clone)]
enum Answer {
    Send(Vec<u8>),
    /// One byte at a time, with this long between them.
    Drip(Vec<u8>, Duration),
    /// These bytes, and then the connection closed.
    CutOff(Vec<u8>),
    /// Nothing, ever.
    Silence,
}

/// `HELLO 3`'s answer from Redis 8, cut to what the client reads.
const HELLO: &[u8] =
    b"%3\r\n$6\r\nserver\r\n$5\r\nredis\r\n$5\r\nproto\r\n:3\r\n$4\r\nmode\r\n$10\r\nstandalone\r\n";

/// A loopback listener speaking just enough Redis: it answers `HELLO`
/// with `hello`, `CLIENT` and `PING` as Redis does, and every other
/// command with `answer`; `accepted` counts its connections, and
/// `heard` each command's name, with the read of its connection that
/// brought it (1 for the first).
struct Scripted {
    port: u16,
    accepted: Arc<AtomicUsize>,
    heard: Arc<Mutex<Vec<(String, usize)>>>,
}

fn start_scripted(hello: &[u8], answer: Answer) -> Scripted {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let port = listener.local_addr().expect("its address").port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let heard = Arc::new(Mutex::new(Vec::new()));
    let (counted, hearing) = (Arc::clone(&accepted), Arc::clone(&heard));
    let hello = hello.to_vec();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            counted.fetch_add(1, Ordering::SeqCst);
            let (hello, answer, hearing) = (hello.clone(), answer.clone(), Arc::clone(&hearing));
            std::thread::spawn(move || serve(stream, &hello, &answer, &hearing));
        }
    });
    Scripted {
        port,
        accepted,
        heard,
    }
}

fn serve(
    mut stream: TcpStream,
    hello: &[u8],
    answer: &Answer,
    heard: &Mutex<Vec<(String, usize)>>,
) {
    let mut decoder = Decoder::new(1 << 20);
    let mut pending: Vec<u8> = Vec::new();
    let mut chunk = [0; 4096];
    let mut reads = 0;
    loop {
        let command = loop {
            if !pending.is_empty() {
                let input = std::mem::take(&mut pending);
                match decoder.decode::<()>(&input, |_| Ok(())) {
                    Ok(Progress::Frame { frame, consumed }) => {
                        pending = input[consumed..].to_vec();
                        break frame;
                    }
                    Ok(Progress::NeedMore) => {}
                    Err(_) => return,
                }
            }
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    reads += 1;
                    pending.extend_from_slice(&chunk[..n]);
                }
            }
        };
        let Frame::Array(words) = command else { return };
        let Some(Frame::Bulk(name)) = words.first() else {
            return;
        };
        heard
            .lock()
            .unwrap()
            .push((String::from_utf8_lossy(name).into_owned(), reads));
        let reply = match name.to_ascii_uppercase().as_slice() {
            b"HELLO" => Answer::Send(hello.to_vec()),
            b"CLIENT" | b"SELECT" => Answer::Send(b"+OK\r\n".to_vec()),
            b"PING" => Answer::Send(b"+PONG\r\n".to_vec()),
            _ => answer.clone(),
        };
        match reply {
            Answer::Send(bytes) => {
                if stream.write_all(&bytes).is_err() {
                    return;
                }
            }
            Answer::Drip(bytes, every) => {
                for byte in bytes {
                    if stream.write_all(&[byte]).is_err() {
                        return;
                    }
                    std::thread::sleep(every);
                }
            }
            Answer::CutOff(bytes) => {
                let _ = stream.write_all(&bytes);
                return;
            }
            Answer::Silence => {}
        }
    }
}

/// A program on a scripted listener answering `GET` with `answer`.
fn serve_hostile(answer: Answer, options: &str) -> (Scripted, Program) {
    let listener = start_scripted(HELLO, answer);
    let host = format!("127.0.0.1:{}", listener.port);
    let program = load_client_program(
        &format!("redis://{host}"),
        options,
        &format!("[network]\ndestinations = ['redis://{host}']\n"),
    );
    (listener, program)
}

/// Each reply no honest server sends ends the call with the error it
/// should, and the connection isn't used again: the next command gets
/// a new one.
#[test]
fn a_reply_announcing_two_billion_bytes_is_refused_before_any_is_read() {
    for announced in [&b"$2000000000\r\n"[..], b"*2147483647\r\n"] {
        let (listener, program) = serve_hostile(Answer::Send(announced.to_vec()), "");
        let started = Instant::now();
        assert_eq!(
            program.text("get"),
            "null: `GET k` failed: the reply is longer than `maxReplyBytes`, 8388608 bytes, so the command ran"
        );
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(program.text("ping"), "PONG");
        assert_eq!(listener.accepted.load(Ordering::SeqCst), 2);
    }
}

#[test]
fn a_reply_nested_past_the_limit_is_refused() {
    let mut nested = b"*1\r\n".repeat(65);
    nested.extend_from_slice(b":1\r\n");
    let (listener, program) = serve_hostile(Answer::Send(nested), "");
    // The 65th array starts 64 headers of four bytes in.
    assert_eq!(
        program.text("count"),
        "null: `GET k` failed: the reply isn't RESP3 that Skate can read: the reply nests more than 64 arrays, maps or sets inside each other (byte 256), so the command may have run"
    );
    assert_eq!(program.text("ping"), "PONG");
    assert_eq!(listener.accepted.load(Ordering::SeqCst), 2);
}

#[test]
fn a_reply_cut_off_is_a_failed_call() {
    let (listener, program) = serve_hostile(Answer::CutOff(b"$10\r\nabc".to_vec()), "");
    assert_eq!(
        program.text("get"),
        "null: `GET k` failed: the server closed the connection partway through its reply, so the command ran"
    );
    assert_eq!(program.text("ping"), "PONG");
    assert_eq!(listener.accepted.load(Ordering::SeqCst), 2);
}

/// Each byte arrives well within the timeout, so a timeout that only
/// bounded each read would wait for all twenty-seven: the call's
/// deadline is for the whole reply.
#[test]
fn a_reply_dripping_past_the_timeout_ends_at_the_timeout() {
    let dripped = Answer::Drip(
        b"$20\r\n01234567890123456789\r\n".to_vec(),
        Duration::from_millis(100),
    );
    let (listener, program) = serve_hostile(dripped, ", timeout = Duration.fromMilliseconds(500)");
    let started = Instant::now();
    assert_eq!(
        program.text("get"),
        "null: `GET k` failed: there was no reply within the `timeout` of 500ms, so the command may have run"
    );
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(500) && took < Duration::from_millis(1500),
        "{took:?}"
    );
    assert_eq!(program.text("ping"), "PONG");
    assert_eq!(listener.accepted.load(Ordering::SeqCst), 2);
}

#[test]
fn a_push_before_a_reply_is_skipped() {
    let mut pushed = b">2\r\n$10\r\ninvalidate\r\n*1\r\n$1\r\nk\r\n".to_vec();
    pushed.extend_from_slice(b":42\r\n");
    let (listener, program) = serve_hostile(Answer::Send(pushed), "");
    assert_eq!(program.text("count"), "42");
    assert_eq!(program.text("ping"), "PONG");
    // Nothing broke, so the second run had the first one's connection.
    assert_eq!(listener.accepted.load(Ordering::SeqCst), 1);
}

/// A server that can't be used says which way, and is tried afresh by
/// the next command.
#[test]
fn a_refused_handshake_says_why() {
    let map = |mode: &str| {
        format!(
            "%2\r\n$5\r\nproto\r\n:3\r\n$4\r\nmode\r\n${}\r\n{mode}\r\n",
            mode.len()
        )
        .into_bytes()
    };
    for (hello, says) in [
        (
            b"-ERR unknown command 'HELLO', with args beginning with: '3' 'SETNAME' 'skate' \r\n"
                .to_vec(),
            "the server doesn't know `HELLO`, so it's older than Redis 6: Skate speaks RESP3, which needs Redis 6 or later",
        ),
        (
            b"-NOPROTO unsupported protocol version\r\n".to_vec(),
            "the server doesn't offer RESP3 (it answered `HELLO 3` with `NOPROTO`): Skate speaks only RESP3, which needs Redis 6 or later",
        ),
        (
            b"-NOAUTH HELLO must be called with the client already authenticated\r\n".to_vec(),
            "the server needs a password (`NOAUTH`): give it as `Redis.configure`'s `password`",
        ),
        (
            map("cluster"),
            "this is a Redis Cluster node, which Skate can't use yet: a command for a key another node holds would fail. Point the URL at a server that isn't part of a cluster",
        ),
        (
            map("sentinel"),
            "this is a Redis Sentinel, which watches servers rather than holding data: point the URL at the primary server it names",
        ),
        (
            b"+OK\r\n".to_vec(),
            "the server's answer to `HELLO` isn't the map a Redis server sends: check that it's a Redis server listening there",
        ),
    ] {
        let listener = start_scripted(&hello, Answer::Send(b"$1\r\nv\r\n".to_vec()));
        let host = format!("127.0.0.1:{}", listener.port);
        let program = load_client_program(
            &format!("redis://{host}"),
            "",
            &format!("[network]\ndestinations = ['redis://{host}']\n"),
        );
        let expected = format!("connect: couldn't connect to redis://{host}: {says}");
        assert_eq!(program.text("get"), expected);
        assert_eq!(program.text("get"), expected);
        assert_eq!(listener.accepted.load(Ordering::SeqCst), 2);
    }
    // And one that answers as Redis does is used, as a control.
    let listener = start_scripted(&map("standalone"), Answer::Send(b"$1\r\nv\r\n".to_vec()));
    let host = format!("127.0.0.1:{}", listener.port);
    let program = load_client_program(
        &format!("redis://{host}"),
        "",
        &format!("[network]\ndestinations = ['redis://{host}']\n"),
    );
    assert_eq!(program.text("get"), "v");
}

/// The run's deadline comes before the `timeout`, and wins: the run
/// stops with its own timeout, promptly.
#[test]
fn the_runs_deadline_cuts_a_call_short() {
    let (_listener, program) = serve_hostile(Answer::Silence, "");
    let limits = Limits {
        time: Some(Duration::from_millis(300)),
        ..LIMITS
    };
    let started = Instant::now();
    let Err(trap) = program.run("get", limits) else {
        panic!("a call with no reply finished");
    };
    assert_eq!(trap.kind, TrapKind::Timeout, "{}", trap.message);
    assert_eq!(
        trap.message,
        "the request ran out of time during a Redis command"
    );
    assert!(started.elapsed() < Duration::from_secs(2));
}

/// A reply larger than the run may hold is refused as it arrives: the
/// decoder asks the run before each allocation. The same reply under a
/// larger limit is read whole.
#[test]
fn a_reply_past_the_memory_limit_is_refused() {
    let mut big = b"$4000000\r\n".to_vec();
    big.resize(big.len() + 4_000_000, b'a');
    big.extend_from_slice(b"\r\n");
    let (_listener, program) = serve_hostile(Answer::Send(big), "");
    let tight = Limits {
        memory: Some(1_000_000),
        ..LIMITS
    };
    let Err(trap) = program.run("length", tight) else {
        panic!("a reply four times the limit was read");
    };
    assert_eq!(trap.kind, TrapKind::MemoryLimit, "{}", trap.message);
    let roomy = Limits {
        memory: Some(64_000_000),
        ..LIMITS
    };
    match program.run("length", roomy) {
        Ok(value) => assert_eq!(value.as_int(), 4_000_000),
        Err(trap) => panic!("{trap}"),
    }
}

/// A pipeline is one round trip: its three commands arrive in the
/// listener's same read, which they couldn't if the client waited for
/// each reply before sending the next. The replies come back in order.
#[test]
fn a_pipeline_sends_its_commands_in_one_write() {
    let (listener, program) = serve_hostile(Answer::Send(b":7\r\n".to_vec()), "");
    assert_eq!(program.text("pipe"), "7,7,7");
    let heard = listener.heard.lock().unwrap().clone();
    let gets: Vec<usize> = heard
        .iter()
        .filter(|(name, _)| name == "GET")
        .map(|(_, read)| *read)
        .collect();
    assert_eq!(gets.len(), 3, "{heard:?}");
    assert!(gets.iter().all(|read| *read == gets[0]), "{heard:?}");
    // And after the handshake's own read: the pipeline is a write of
    // its own.
    let hello = heard
        .iter()
        .find(|(name, _)| name == "HELLO")
        .expect("HELLO");
    assert!(gets[0] > hello.1, "{heard:?}");
}

/// Nothing to send is a bug in the program, not a failure to handle:
/// the run stops, before connecting.
#[test]
fn a_pipeline_of_no_commands_panics() {
    let (listener, program) = serve_hostile(Answer::Send(b":7\r\n".to_vec()), "");
    let Err(trap) = program.run("empty", LIMITS) else {
        panic!("a pipeline of nothing was sent");
    };
    assert_eq!(trap.kind, TrapKind::Panic, "{}", trap.message);
    assert_eq!(
        trap.message,
        "`sendPipeline` was given no commands, so there's nothing to send: check that `commands` has at least one before calling it"
    );
    assert_eq!(listener.accepted.load(Ordering::SeqCst), 0);
}

/// A pipeline's `timeout` is for all its replies: the first arrives, the
/// second is cut off partway, and the connection isn't used again.
#[test]
fn a_pipeline_timing_out_partway_drops_its_connection() {
    let dripped = Answer::Drip(b":7\r\n".to_vec(), Duration::from_millis(100));
    let (listener, program) = serve_hostile(dripped, ", timeout = Duration.fromMilliseconds(600)");
    let started = Instant::now();
    assert_eq!(
        program.text("pipe"),
        "null: `GET a; GET b; GET c` failed: not every reply arrived within the `timeout` of 600ms, so the commands may have run"
    );
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(600) && took < Duration::from_millis(1500),
        "{took:?}"
    );
    assert_eq!(program.text("ping"), "PONG");
    assert_eq!(listener.accepted.load(Ordering::SeqCst), 2);
}

/// A pipeline's replies count against the run's memory limit together:
/// one reply of 1.5 MB fits in a run of 2.5 MB, and two don't.
#[test]
fn a_pipelines_replies_count_against_the_memory_limit_together() {
    let mut big = b"$1500000\r\n".to_vec();
    big.resize(big.len() + 1_500_000, b'a');
    big.extend_from_slice(b"\r\n");
    let (_listener, program) = serve_hostile(Answer::Send(big), "");
    let limit = Limits {
        memory: Some(2_500_000),
        ..LIMITS
    };
    match program.run("length", limit) {
        Ok(value) => assert_eq!(value.as_int(), 1_500_000),
        Err(trap) => panic!("one reply: {trap}"),
    }
    let Err(trap) = program.run("lengths", limit) else {
        panic!("two replies over the limit were read");
    };
    assert_eq!(trap.kind, TrapKind::MemoryLimit, "{}", trap.message);
    let roomy = Limits {
        memory: Some(64_000_000),
        ..LIMITS
    };
    match program.run("lengths", roomy) {
        Ok(value) => assert_eq!(value.as_int(), 3_000_000),
        Err(trap) => panic!("{trap}"),
    }
}

/// The program `client_program` makes for the real server, at `path`
/// after its address.
fn load_on_server(server: &Server, path: &str, options: &str) -> Program {
    let host = &server.host;
    load_client_program(
        &format!("redis://{host}{path}"),
        options,
        &format!("[network]\ndestinations = ['redis://{host}']\n"),
    )
}

/// A connection goes back to the pool when its run ends and is the next
/// run's; one that timed out is closed, and never handed out again.
#[test]
fn a_connection_is_reused_by_the_next_run_and_a_timed_out_one_is_not() {
    let Some(server) = share_server() else { return };
    let program = load_on_server(server, "/6", ", timeout = Duration.fromMilliseconds(300)");
    let first = program.integer("id");
    assert_eq!(program.integer("id"), first);
    let function = program.loaded.entry_function("block").expect("block");
    let id = program.loaded.entry_function("id").expect("id");
    {
        let mut run = program.loaded.run(LIMITS);
        assert_eq!(run.call(id, Vec::new()).expect("id").as_int(), first);
        let blocked = run.call(function, Vec::new()).expect("block");
        assert_eq!(
            blocked.as_str(),
            "null: `BLPOP skate-test:never 0` failed: there was no reply within the `timeout` of 300ms, so the command may have run"
        );
        let after = run.call(id, Vec::new()).expect("id").as_int();
        assert_ne!(after, first);
    }
    let next = program.integer("id");
    assert_ne!(next, first);
    assert_eq!(program.integer("id"), next);
}

/// A program on the real server's database 8 whose `atomicGap` and
/// `looseGap` run `INCR`, a `SET` of 64 KB, and `INCR` again as one
/// pipeline, atomic or not, and give how far apart the two counts are;
/// `bump` is one `INCR` of the same key, from another connection.
fn load_isolation_program(server: &Server) -> Program {
    let host = &server.host;
    let source = format!(
        r#"import @skate.redis [redis, Redis, RedisCommand];

constant cache = Redis.configure('redis://{host}/8') ?? panic('configure');

// Larger than Redis reads from a connection at once, so a pipeline
// that isn't atomic arrives, and runs, in pieces.
constant pad = ''.padStart(65_536, 'x');

type Gap = {{ first: integer, padded: 'OK', second: integer }};

constant gap = (atomic: boolean): integer => {{
    constant read = cache.sendPipeline(
        Gap,
        {{
            first: redis`INCR isolation`,
            padded: redis`SET isolation:pad {{pad}}`,
            second: redis`INCR isolation`,
        }},
        atomic = atomic,
    ) ?? panic('pipeline');
    return read.second - read.first;
}};

export constant atomicGap = (): integer => gap(true);
export constant looseGap = (): integer => gap(false);
export constant bump = (): integer => cache.call(integer, redis`INCR isolation`) ?? panic('incr');
export constant total = (): integer => cache.call(integer, redis`GET isolation`) ?? panic('get');
export constant reset = (): integer => cache.call(integer, redis`DEL isolation`) ?? panic('del');
"#
    );
    Program::new(
        &source,
        &format!("[network]\ndestinations = ['redis://{host}']\n"),
    )
}

/// Runs `pairs` of `name` on four threads and as many `bump`s on four
/// more, all at once: the gaps each pair saw, and the count at the end.
fn run_concurrently(program: &Program, name: &str, pairs: usize) -> (Vec<i64>, i64) {
    program.integer("reset");
    let gaps = std::thread::scope(|scope| {
        let bumping: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    grant(&program.project);
                    for _ in 0..pairs {
                        program.integer("bump");
                    }
                })
            })
            .collect();
        let pairing: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    grant(&program.project);
                    (0..pairs)
                        .map(|_| program.integer(name))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for run in bumping {
            run.join().expect("bumps");
        }
        pairing
            .into_iter()
            .flat_map(|run| run.join().expect("pairs"))
            .collect::<Vec<_>>()
    });
    (gaps, program.integer("total"))
}

/// An atomic pipeline's two `INCR`s are always one apart, however many
/// other clients' `INCR`s run at the same time, and nothing is lost:
/// the count ends at exactly two per pipeline and one per `bump`. The
/// same pipeline, not atomic, is run first, until another client's
/// `INCR` lands inside it: without that, the test couldn't tell
/// isolation from a server too quiet to show its absence.
#[test]
fn no_other_command_runs_inside_an_atomic_pipeline() {
    let Some(server) = share_server() else { return };
    let program = load_isolation_program(server);
    let pairs = 50;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (gaps, total) = run_concurrently(&program, "looseGap", pairs);
        assert_eq!(total, 4 * pairs as i64 * 3);
        if gaps.iter().any(|gap| *gap > 1) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no `INCR` landed inside a pipeline that isn't atomic, so this test can't show that an atomic one keeps them out"
        );
    }
    let (gaps, total) = run_concurrently(&program, "atomicGap", pairs);
    assert_eq!(gaps.len(), 4 * pairs);
    assert!(gaps.iter().all(|gap| *gap == 1), "{gaps:?}");
    assert_eq!(total, 4 * pairs as i64 * 3);
}

/// The server's own list of connections for database `database` that
/// Skate opened (each names itself `skate`), from a connection of the
/// test's own.
fn count_connections(server: &Server, database: u32) -> usize {
    let mut stream = TcpStream::connect(&server.host).expect("the server");
    stream
        .write_all(b"*2\r\n$6\r\nCLIENT\r\n$4\r\nLIST\r\n")
        .expect("CLIENT LIST");
    let mut decoder = Decoder::new(16 << 20);
    let mut chunk = [0; 16384];
    loop {
        let n = stream.read(&mut chunk).expect("its reply");
        assert_ne!(n, 0, "the server closed the connection");
        match decoder.decode::<()>(&chunk[..n], |_| Ok(())).expect("RESP") {
            Progress::NeedMore => {}
            Progress::Frame {
                frame: Frame::Bulk(list),
                ..
            } => {
                let list = String::from_utf8(list).expect("text");
                let wanted = format!(" db={database} ");
                return list
                    .lines()
                    .filter(|line| line.contains(" name=skate ") && line.contains(&wanted))
                    .count();
            }
            Progress::Frame { frame, .. } => panic!("not a list: {frame:?}"),
        }
    }
}

/// Seventeen runs at once each hold a connection; when they end, sixteen
/// wait in the pool and the seventeenth is closed.
#[test]
fn seventeen_runs_at_once_leave_sixteen_connections_idle() {
    let Some(server) = share_server() else { return };
    let program = load_on_server(server, "/7", "");
    let together = Barrier::new(18);
    let id = program.loaded.entry_function("id").expect("id");
    let ids = std::thread::scope(|scope| {
        let runs: Vec<_> = (0..17)
            .map(|_| {
                scope.spawn(|| {
                    grant(&program.project);
                    let mut run = program.loaded.run(LIMITS);
                    let mine = run.call(id, Vec::new()).expect("id").as_int();
                    // Every run holds its connection here at once...
                    together.wait();
                    // ...until the count below has been taken.
                    together.wait();
                    mine
                })
            })
            .collect();
        together.wait();
        assert_eq!(count_connections(server, 7), 17);
        together.wait();
        runs.into_iter()
            .map(|run| run.join().expect("a run"))
            .collect::<std::collections::HashSet<_>>()
    });
    assert_eq!(ids.len(), 17, "each run had a connection of its own");
    let deadline = Instant::now() + Duration::from_secs(3);
    while count_connections(server, 7) != 16 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(count_connections(server, 7), 16);
}

/// A handler that configures its own `Redis` in every request, rather
/// than at the top level: each request's handle is new, but its
/// settings are the last one's, so the connection the last request gave
/// back is the next one's, and the server sees one connection however
/// many requests there were. Nothing is kept for the handles once their
/// runs have ended, while the top level's handle keeps its settings and
/// its own connection. `programs`' `handles.rs` has the other services.
#[test]
fn a_redis_configured_in_every_run_reuses_one_connection_and_leaves_nothing() {
    let Some(server) = share_server() else { return };
    let host = &server.host;
    let source = format!(
        r#"import @skate.redis [redis, Redis];

constant kept = Redis.configure('redis://{host}/15') ?? panic('kept');

export constant id = (): integer => {{
    constant cache = Redis.configure('redis://{host}/14') ?? panic('configure');
    return cache.call(integer, redis`CLIENT ID`) ?? panic('id');
}};

export constant keptId = (): integer => kept.call(integer, redis`CLIENT ID`) ?? panic('kept id');
"#
    );
    let program = Program::new(
        &source,
        &format!("[network]\ndestinations = ['redis://{host}']\n"),
    );
    let first = program.integer("id");
    let ids: std::collections::HashSet<i64> = (1..100).map(|_| program.integer("id")).collect();
    assert_eq!(
        ids,
        [first].into(),
        "every request used the first's connection"
    );
    assert_eq!(count_connections(server, 14), 1);
    assert_eq!(
        skate_std::kept(&format!("redis://{host}/14")),
        skate_std::Kept {
            handles: 0,
            idle: 1
        }
    );
    let kept = program.integer("keptId");
    assert_ne!(kept, first);
    assert_eq!(program.integer("keptId"), kept);
    assert_eq!(count_connections(server, 15), 1);
    assert_eq!(
        skate_std::kept(&format!("redis://{host}/15")),
        skate_std::Kept {
            handles: 1,
            idle: 1
        }
    );
}

/// A socket on this machine connects, through `[files] write`, with its
/// database from `?db=`; a link to it from a folder the grant covers is
/// refused, since it leads out of the grant.
#[test]
fn a_unix_socket_connects_and_a_link_out_of_its_grant_is_refused() {
    let Some(server) = share_server() else { return };
    let Some(socket) = &server.socket else {
        shout("redis tests: no socket for a server you run; the socket test is skipped\n");
        return;
    };
    let socket = socket.display().to_string();
    let program = load_client_program(
        &format!("unix://{socket}?db=2"),
        "",
        &format!("[files]\nwrite = ['{socket}']\n"),
    );
    assert_eq!(program.text("ping"), "PONG");
    assert!(program.text("info").contains(" db=2 "));
    let granted = tempfile::tempdir().expect("a folder");
    let link = granted.path().join("redis.sock");
    std::os::unix::fs::symlink(&socket, &link).expect("a link");
    let link = link.display().to_string();
    let program = load_client_program(
        &format!("unix://{link}"),
        "",
        &format!("[files]\nwrite = ['{}/']\n", granted.path().display()),
    );
    let refused = program.text("get");
    assert!(
        refused.starts_with(&format!("connect: couldn't connect to unix://{link}: ")),
        "{refused}"
    );
    assert!(
        refused.contains("but a symbolic link leads out of it"),
        "{refused}"
    );
}

/// `der` as PEM, for `redis-server` and `rootCertificate` to read.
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

/// A throwaway certificate authority: what signs, and its certificate.
fn make_authority(name: &str) -> rcgen::CertifiedIssuer<'static, rcgen::KeyPair> {
    let key = rcgen::KeyPair::generate().expect("a key");
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).expect("parameters");
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, name);
    rcgen::CertifiedIssuer::self_signed(params, key).expect("an authority")
}

/// A `redis-server` of its own speaking only TLS, with a certificate
/// for `localhost` that `ca.pem`'s authority signed, and `other.pem`, an
/// authority that signed nothing here; `None`, said loudly, when this
/// `redis-server` was built without TLS.
struct Tls {
    port: String,
    ca: String,
    other: String,
    _certs: tempfile::TempDir,
    _dir: tempfile::TempDir,
    _server: Stops,
}

fn start_tls_server() -> Option<Tls> {
    let bin = find_bin_dir()?;
    let certs = tempfile::tempdir().expect("a folder for the certificates");
    let signer = make_authority("Skate test authority");
    let other = make_authority("Another authority");
    let server_key = rcgen::KeyPair::generate().expect("a key");
    let certified = rcgen::CertificateParams::new(vec!["localhost".to_string()])
        .expect("parameters")
        .signed_by(&server_key, &signer)
        .expect("a certificate");
    let write = |name: &str, text: String| {
        let path = certs.path().join(name);
        std::fs::write(&path, text).expect("a certificate file");
        path.display().to_string()
    };
    let ca = write("ca.pem", encode_pem("CERTIFICATE", signer.der()));
    let other = write("other.pem", encode_pem("CERTIFICATE", other.der()));
    let cert = write("server.pem", encode_pem("CERTIFICATE", certified.der()));
    let private = write(
        "server.key",
        encode_pem("PRIVATE KEY", &server_key.serialize_der()),
    );
    // A port found taken is tried again on another, as `start` does;
    // the shell removes the server's folder when it stops, so each try
    // has a folder of its own.
    let mut taken = Vec::new();
    let (dir, port, server) = loop {
        assert!(
            taken.len() < 5,
            "Redis with TLS found each port it was given taken:\n{}",
            taken.join("\n")
        );
        let dir = tempfile::tempdir().expect("a folder for the server");
        let port = pick_free_port().to_string();
        let server = Stops(start_supervised(
            &bin,
            dir.path(),
            &[
                "--port",
                "0",
                "--bind",
                "127.0.0.1",
                "--tls-port",
                &port,
                "--tls-cert-file",
                &cert,
                "--tls-key-file",
                &private,
                "--tls-ca-cert-file",
                &ca,
                "--tls-auth-clients",
                "no",
            ],
        ));
        match wait_for_start(dir.path(), "Redis with TLS") {
            Started::PortTaken(log) => taken.push(log),
            started => break (dir, port, (started, server)),
        }
    };
    let (started, server) = server;
    if started != Started::Ready {
        let required = std::env::var("SKATE_TEST_REDIS").is_ok_and(|v| v == "required");
        let banner = "\n\n==============================================================\n  \
             REDIS TLS TESTS SKIPPED: this `redis-server` was built without TLS.\n  \
             `rediss://` is NOT being tested against a server by this run.\n\
             ==============================================================\n\n";
        assert!(!required, "SKATE_TEST_REDIS=required:{banner}");
        shout(banner);
        return None;
    }
    Some(Tls {
        port,
        ca,
        other,
        _certs: certs,
        _dir: dir,
        _server: server,
    })
}

/// How a server started.
#[derive(Debug, PartialEq)]
enum Started {
    /// It accepts connections.
    Ready,
    /// It doesn't know a setting it was given, as a build without TLS
    /// says of `--tls-port`.
    UnknownSetting,
    /// Its port was taken between picking it and binding it, and it
    /// stopped: the log, to report if every try finds the same.
    PortTaken(String),
}

/// Waits for the server in `dir` to accept connections, to say it
/// doesn't know a setting it was given, or to stop for a taken port.
fn wait_for_start(dir: &Path, what: &str) -> Started {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let log = std::fs::read_to_string(dir.join("log")).unwrap_or_default();
        let err = std::fs::read_to_string(dir.join("err")).unwrap_or_default();
        if log.contains("Ready to accept connections") {
            return Started::Ready;
        }
        // Redis 8 logs the settings it didn't know; older servers print
        // `Bad directive` and stop before opening the log.
        if log.contains("Unresolved Configuration") || err.contains("Bad directive") {
            return Started::UnknownSetting;
        }
        if log.contains("Address already in use") {
            return Started::PortTaken(log);
        }
        assert!(
            Instant::now() < deadline,
            "{what} didn't start:\n{log}{err}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `rediss://` to a local server whose certificate a throwaway
/// authority signed: verified against that authority when
/// `rootCertificate` names it, and each refusal saying why in plain
/// words: an authority this machine doesn't trust, another authority
/// named, a certificate for another name, and a port that doesn't speak
/// TLS at all.
#[test]
fn rediss_is_verified_and_a_refusal_says_why() {
    let Some(server) = share_server() else { return };
    if server.socket.is_none() {
        shout("redis tests: no `redis-server` of the tests' own; the TLS test is skipped\n");
        return;
    }
    let Some(tls) = start_tls_server() else {
        return;
    };
    let (port, ca, other) = (&tls.port, &tls.ca, &tls.other);
    let at = |url: &str, root: Option<&str>| {
        let (option, files) = match root {
            Some(root) => (
                format!(", rootCertificate = '{root}'"),
                format!("[files]\nread = ['{ca}', '{other}']\n"),
            ),
            None => (String::new(), String::new()),
        };
        let program = load_client_program(
            url,
            &option,
            &format!("[network]\ndestinations = ['{url}']\n{files}"),
        );
        let said = program.text("get");
        (program, said)
    };
    let url = format!("rediss://localhost:{port}");
    let (trusted, _) = at(&url, Some(ca));
    assert_eq!(trusted.text("ping"), "PONG");
    assert_eq!(
        at(&url, None).1,
        format!(
            "connect: couldn't connect to {url}: the server's certificate isn't signed by an authority this machine trusts: if your own authority signed it, name that authority's certificate with `rootCertificate`"
        )
    );
    assert_eq!(
        at(&url, Some(other)).1,
        format!(
            "connect: couldn't connect to {url}: the server's certificate isn't signed by the authority in `rootCertificate` (`{other}`): name the certificate of the authority that signed the server's"
        )
    );
    // The certificate is for `localhost`; the address is another name.
    let by_address = format!("rediss://127.0.0.1:{port}");
    assert_eq!(
        at(&by_address, Some(ca)).1,
        format!(
            "connect: couldn't connect to {by_address}: the server's certificate is for `localhost`, not `127.0.0.1`: connect to it by a name the certificate holds, or give the server a certificate for `127.0.0.1`"
        )
    );
    // The tests' plain server, on `rediss://`: it reads the handshake's
    // first bytes as the start of a command, and waits for the rest.
    let plain = format!("rediss://{}", server.host);
    let waiting = load_client_program(
        &plain,
        &format!(", rootCertificate = '{ca}', timeout = Duration.fromMilliseconds(300)"),
        &format!("[network]\ndestinations = ['{plain}']\n[files]\nread = ['{ca}']\n"),
    );
    assert_eq!(
        waiting.text("get"),
        format!(
            "connect: couldn't connect to {plain}: the server didn't answer the TLS handshake within the `timeout` of 300ms: check that the port is one where it speaks TLS"
        )
    );
}

/// `words` sent to database `database` on a connection of the test's
/// own, and the reply.
fn send_command(server: &Server, database: u32, words: &[&str]) -> Frame {
    let mut stream = TcpStream::connect(&server.host).expect("the server");
    let mut out = Vec::new();
    skate_resp::encode(&["SELECT", &database.to_string()], &mut out);
    skate_resp::encode(words, &mut out);
    stream.write_all(&out).expect("the command");
    let mut decoder = Decoder::new(16 << 20);
    let mut pending: Vec<u8> = Vec::new();
    let mut replies = Vec::new();
    let mut chunk = [0; 16384];
    while replies.len() < 2 {
        if !pending.is_empty() {
            let input = std::mem::take(&mut pending);
            match decoder.decode::<()>(&input, |_| Ok(())).expect("RESP") {
                Progress::Frame { frame, consumed } => {
                    pending = input[consumed..].to_vec();
                    replies.push(frame);
                    continue;
                }
                Progress::NeedMore => {}
            }
        }
        let n = stream.read(&mut chunk).expect("a reply");
        assert_ne!(n, 0, "the server closed the connection");
        pending.extend_from_slice(&chunk[..n]);
    }
    replies.pop().expect("the command's reply")
}

/// Whether `key` is in database `database`.
fn check_exists(server: &Server, database: u32, key: &str) -> bool {
    match send_command(server, database, &["EXISTS", key]) {
        Frame::Integer(n) => n == 1,
        other => panic!("`EXISTS` answered {other:?}"),
    }
}

/// A run that ends without giving its lock back, however it ends (its
/// function returned, or panicked), leaves no key behind: the key is
/// there while the run lasts, and gone once it has ended, and the next
/// run takes the lock at once.
#[test]
fn a_lock_is_given_back_when_its_run_ends_however_it_ends() {
    let Some(server) = share_server() else { return };
    let host = &server.host;
    let source = format!(
        r#"import @skate.redis [Redis];
import @skate.timestamp [Duration];

constant cache = Redis.configure('redis://{host}/5') ?? panic('configure');

export constant keep = (): string => {{
    cache.lock('lock:kept', Duration.fromSeconds(0)) ?? panic('the lock was busy');
    return 'kept';
}};

export constant crash = (): string => {{
    cache.lock('lock:crashed', Duration.fromSeconds(0)) ?? panic('the lock was busy');
    panic('the handler failed');
}};
"#
    );
    let program = Program::new(
        &source,
        &format!("[network]\ndestinations = ['redis://{host}']\n"),
    );
    for (name, key) in [("keep", "lock:kept"), ("crash", "lock:crashed")] {
        send_command(server, 5, &["DEL", key]);
        let function = program.loaded.entry_function(name).expect("the function");
        {
            let mut run = program.loaded.run(LIMITS);
            let result = run.call(function, Vec::new());
            if name == "keep" {
                assert_eq!(result.expect("kept").as_str(), "kept");
            } else {
                let trap = result.expect_err("it panics");
                assert_eq!(trap.kind, TrapKind::Panic, "{trap}");
                assert_eq!(trap.message, "the handler failed");
            }
            assert!(
                check_exists(server, 5, key),
                "{name}: held while the run lasts"
            );
        }
        assert!(
            !check_exists(server, 5, key),
            "{name}: given back at its end"
        );
    }
    // Given back in this process too: taken again, at once.
    assert_eq!(program.text("keep"), "kept");
    assert!(!check_exists(server, 5, "lock:kept"));
}

/// The program two processes share one session through, on database
/// `database`: `bumpShared` reads the count, pauses, and saves it one
/// higher, under the backend's own lock (the server's), and `bumpLocal`
/// the same with `RedisBackend`'s lock swapped for this process's own.
/// `start` begins the session and gives its identifier; `total` reads
/// the count.
fn load_counter_program(server: &Server, database: u32) -> Program {
    let host = &server.host;
    let source = format!(
        r#"import @skate.http [Headers, Request, Response];
import @skate.lock [Lock];
import @skate.redis [Redis];
import @skate.session [RedisBackend, SessionBackend, SessionStore];
import @skate.test [createResponse];
import @skate.timestamp [Duration, Timestamp];

constant cache = Redis.configure('redis://{host}/{database}') ?? panic('configure');

type Count = {{ n: integer }};

// `RedisBackend` with this process's lock in place of the server's.
type ProcessOnly extends SessionBackend = {{ inner: RedisBackend }};

constant load = (self: ProcessOnly, key: string): Result<string | null, Error> =>
    self.inner.load(key);

constant save = (
    self: ProcessOnly,
    key: string,
    text: string,
    expires: Timestamp,
): Result<void, Error> => self.inner.save(key, text, expires);

constant remove = (self: ProcessOnly, key: string): Result<void, Error> => self.inner.remove(key);

constant removeExpired = (self: ProcessOnly, at: Timestamp): Result<void, Error> =>
    self.inner.removeExpired(at);

constant lock = (self: ProcessOnly, key: string, wait: Duration): Result<Lock, Error> => {{
    constant held = try Lock.acquire(`session/{{key}}`, wait);
    return ok(held);
}};

constant shared = SessionStore.create(Count, cache, secure = true) ?? panic('create');
constant local = SessionStore.create(
    Count,
    ProcessOnly({{ inner: RedisBackend({{ redis: cache }}) }}),
    secure = true,
) ??
    panic('create');

constant pause = (span: Duration): void => {{
    constant until = Timestamp.now() + span;
    while (Timestamp.now() < until) {{}}
}};

constant carrying = (id: string): Request =>
    Request.create('GET', '/', headers = Headers({{ cookie: `__Host-session={{id}}` }}));

export constant start = (): string => {{
    constant made = shared.update(Request.create('GET', '/'), createResponse(), (current) =>
        Count({{ n: 0 }})) ?? panic('start');
    constant line = made.headers.get('set-cookie') ?? panic('a cookie');
    return ((line.split(';'))[0] ?? '').replace('__Host-session=', '');
}};

constant bump = (sessions: SessionStore<Count>, id: string): string => {{
    constant changed = sessions.update(carrying(id), createResponse(), (current) => {{
        constant n = current?.n ?? panic('no session');
        // Long enough between reading and saving for the other
        // process's save to land in between, if nothing keeps it out.
        pause(Duration.fromMilliseconds(5));
        return Count({{ n: n + 1 }});
    }});
    if (changed is failed: Error) {{
        return failed.message;
    }}
    return 'bumped';
}};

export constant bumpShared = (id: string): string => bump(shared, id);
export constant bumpLocal = (id: string): string => bump(local, id);
export constant total = (id: string): integer =>
    (shared.read(carrying(id)) ?? panic('read'))?.n ?? panic('no session');
"#
    );
    Program::new(
        &source,
        &format!("[network]\ndestinations = ['redis://{host}']\n"),
    )
}

impl Program {
    /// The function `name` called with the text `argument`, in a run of
    /// its own.
    fn with(&self, name: &str, argument: &str) -> Value {
        let function = self.loaded.entry_function(name).expect("the function");
        self.loaded
            .run(LIMITS)
            .call(function, vec![Value::str(argument)])
            .unwrap_or_else(|trap| panic!("`{name}` stopped: {trap}"))
    }
}

/// Set in a child process of the test below: what it's to run.
const WORKER: &str = "SKATE_TEST_REDIS_SESSION_WORKER";
/// How many changes each process makes.
const UPDATES: usize = 50;

/// One of the two processes: loads the program, says it's ready, waits
/// for the word to go, then runs `function` on the session `UPDATES`
/// times, a run each, as a request each would be, and says how many
/// failed and why.
fn run_worker(job: &str) {
    let mut parts = job.split(' ');
    let (Some(host), Some(function), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        panic!("a job of a host, a function and a session: {job}");
    };
    let server = Server {
        host: host.to_string(),
        socket: None,
        _supervisor: None,
    };
    let program = load_counter_program(&server, 10);
    println!("worker: ready");
    let mut go = String::new();
    std::io::stdin().read_line(&mut go).expect("the word to go");
    let failures: Vec<String> = (0..UPDATES)
        .map(|_| program.with(function, id).as_str().to_string())
        .filter(|said| said != "bumped")
        .collect();
    println!("worker: done, {} failed {failures:?}", failures.len());
}

/// Two OS processes each read, increment and save one new session
/// `UPDATES` times, at once: the count the session ends with.
fn run_two_processes(server: &Server, program: &Program, function: &str) -> i64 {
    use std::io::BufRead;
    let id = program.text("start");
    let mut children: Vec<_> = (0..2)
        .map(|_| {
            let mut child = Command::new(std::env::current_exe().expect("this test"))
                .args([
                    "two_processes_sharing_a_session_never_lose_an_update",
                    "--exact",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(WORKER, format!("{} {function} {id}", server.host))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("a worker");
            let output = child.stdout.take().expect("its output");
            let mut lines = std::io::BufReader::new(output).lines();
            // After the test harness's own words, on the same line.
            lines
                .by_ref()
                .map(|line| line.expect("a line"))
                .find(|line| line.ends_with("worker: ready"))
                .expect("the worker is ready");
            (child, lines)
        })
        .collect();
    for (child, _) in &mut children {
        let input = child.stdin.as_mut().expect("its input");
        input.write_all(b"go\n").expect("go");
    }
    for (mut child, mut lines) in children {
        let done = lines
            .by_ref()
            .map(|line| line.expect("a line"))
            .find_map(|line| line.find("worker: done").map(|at| line[at..].to_string()))
            .expect("the worker finishes");
        assert_eq!(done, "worker: done, 0 failed []");
        assert!(child.wait().expect("it ends").success());
    }
    match program.with("total", &id) {
        Value::Int(n) => n,
        other => panic!("not a count: {other:?}"),
    }
}

/// Two processes, each changing one session fifty times, lose none of
/// the hundred changes: the server's lock keeps one out while the other
/// reads and saves. The same backend with only this process's lock, as
/// `RedisBackend` would be without one of its own, loses some, since
/// each process's lock keeps out only its own requests: without that
/// second half, the test couldn't tell the lock from its absence.
#[test]
fn two_processes_sharing_a_session_never_lose_an_update() {
    if let Ok(job) = std::env::var(WORKER) {
        return run_worker(&job);
    }
    let Some(server) = share_server() else { return };
    let program = load_counter_program(server, 10);
    let shared = run_two_processes(server, &program, "bumpShared");
    let local = run_two_processes(server, &program, "bumpLocal");
    shout(&format!(
        "redis tests: two processes, {UPDATES} changes each to one session: {shared} kept with the server's lock, {local} with each process's own\n"
    ));
    assert_eq!(shared, 2 * UPDATES as i64);
    assert!(
        local < 2 * UPDATES as i64,
        "each process's own lock lost no change ({local}), so this test can't show that the server's lock is what keeps them"
    );
}

/// The corpus's session cases, run with `RedisBackend` in place of a
/// database (each on a database of its own, emptied first), give the
/// results the cases declare, and keep their sessions in Redis.
#[test]
fn the_session_cases_give_their_results_on_redis() {
    let Some(server) = share_server() else { return };
    let host = &server.host;
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/features");
    for (case, database) in [
        ("sessions", 11),
        ("session_release", 12),
        ("session_update", 13),
    ] {
        let mut source =
            std::fs::read_to_string(corpus.join(case).join("src/index.sk8")).expect("the case");
        let expect = source
            .lines()
            .find_map(|line| line.strip_prefix("// expect: "))
            .expect("an `expect:` line")
            .to_string();
        let mut swap = |from: &str, to: &str| {
            assert!(source.contains(from), "{case}: no `{from}` to swap");
            source = source.replace(from, to);
        };
        swap(
            "Database.configure('sqlite::memory:')",
            &format!("Redis.configure('redis://{host}/{database}')"),
        );
        swap(
            "import @skate.sql [Database];",
            "import @skate.redis [Redis];",
        );
        if case == "sessions" {
            swap("[DatabaseBackend, ", "[RedisBackend, ");
            swap("DatabaseBackend({ db })", "RedisBackend({ redis: db })");
        }
        assert!(!source.contains("Database"), "{case}: a database is left");
        send_command(server, database, &["FLUSHDB"]);
        let program = Program::new(
            &source,
            &format!("[network]\ndestinations = ['redis://{host}']\n"),
        );
        skate_std::set_profile("development", true);
        let main = program.loaded.entry_function("main").expect("a `main`");
        let mut run = program.loaded.run(LIMITS);
        // Kept, as the corpus keeps them: `sessions` logs a warning.
        run.vm_mut()
            .set_logging(skate_vm::Logging::Capture(Vec::new()));
        let value = run
            .call(main, Vec::new())
            .unwrap_or_else(|trap| panic!("{case} stopped: {trap}"));
        assert_eq!(run.render(&value), expect, "{case}");
        match send_command(server, database, &["DBSIZE"]) {
            Frame::Integer(n) => assert!(n > 0, "{case}: nothing was kept in Redis"),
            other => panic!("`DBSIZE` answered {other:?}"),
        }
    }
}
