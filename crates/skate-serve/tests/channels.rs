//! Channels in a real server, on a real Redis (decisions: *WebSockets
//! and pub/sub*, 22 to 26; *Application value*, 9 to 11;
//! `@skate.channel.sk8`): a message published by anyone
//! runs the handler in every subscribed process, in order, one queue per
//! channel. The tests also cover:
//!
//! - patterns, and subscribing and unsubscribing from a request;
//! - a server that's down at start or drops the connection, and
//!   `onMissed` after each;
//! - falling behind the buffer, and a failing handler;
//! - a reload's overlap and the release line, and shutdown;
//! - what is built on channels: `@skate.broadcast` across two processes,
//!   and the chat example (`examples/chat`) served twice on one Redis.
//!
//! The language side, under `interceptChannels`, is
//! `corpus/features/channels` and `corpus/features/broadcast`.
//!
//! Each test starts a throwaway `redis-server` of its own (one is
//! stopped and started mid-test, another has its clients killed), from
//! the directory `SKATE_TEST_REDIS_BIN` names or `PATH`. It and each
//! `skate serve` listen on Unix sockets of their own, so no test can
//! take another's port. Without one the tests are skipped with a
//! message, and `SKATE_TEST_REDIS=required` makes that a failure, as for
//! the Redis client's tests in `skate-test`.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use skate_resp::{Decoder, Frame, Progress};

mod client;

use client::{Client as Socket, address, socket_in};

// ---- a throwaway Redis ----

/// Straight to the terminal: the test harness captures `eprintln!`, and
/// a skip nobody sees is how a feature goes untested.
fn shout(text: &str) {
    let _ = std::io::stderr().write_all(text.as_bytes());
}

fn bin_dir() -> Option<PathBuf> {
    let has = |dir: &Path| dir.join("redis-server").is_file();
    if let Some(dir) = std::env::var_os("SKATE_TEST_REDIS_BIN").map(PathBuf::from) {
        return has(&dir).then_some(dir);
    }
    std::env::split_paths(&std::env::var_os("PATH")?).find(|dir| has(dir))
}

/// The directory holding `redis-server`, or `None` after a message saying
/// that the test is skipped.
fn redis_bin() -> Option<PathBuf> {
    let found = bin_dir();
    if found.is_none() {
        let required = std::env::var("SKATE_TEST_REDIS").is_ok_and(|v| v == "required");
        let banner = "\n\n==============================================================\n  \
             CHANNEL TESTS SKIPPED: no `redis-server` found.\n  \
             Looked in $SKATE_TEST_REDIS_BIN and $PATH. These tests start\n  \
             servers of their own, so $SKATE_TEST_REDIS_URL isn't enough.\n  \
             Channels are NOT being tested against Redis by this run.\n\
             ==============================================================\n\n";
        assert!(!required, "SKATE_TEST_REDIS=required:{banner}");
        shout(banner);
    }
    found
}

/// A `redis-server` on a Unix socket, with no TCP port, stopped (and its
/// directory removed) when this is dropped, or when the test process
/// ends however it ends: the shell that runs it waits on this process's
/// pipe.
struct Redis {
    socket: PathBuf,
    supervisor: Child,
    dir: PathBuf,
}

impl Redis {
    /// A server on a socket in a directory of its own.
    fn start(bin: &Path) -> Redis {
        Redis::on(bin, None)
    }

    /// A server on `socket`, or (`None`) on one in its directory.
    fn on(bin: &Path, socket: Option<&Path>) -> Redis {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("skate-channels-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = socket.map_or_else(|| dir.join("redis.sock"), Path::to_path_buf);
        let script = r#"
bin="$1"; dir="$2"; socket="$3"
"$bin/redis-server" --port 0 --unixsocket "$socket" --unixsocketperm 700 --save "" --appendonly no --dir "$dir" --logfile "$dir/log" 2>"$dir/err" &
redis=$!
trap '' INT TERM HUP
read _ || true
kill "$redis" 2>/dev/null
wait "$redis" 2>/dev/null
rm -rf "$dir"
"#;
        let supervisor = Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .arg("sh")
            .arg(bin)
            .arg(&dir)
            .arg(&socket)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let redis = Redis {
            socket,
            supervisor,
            dir,
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let log = std::fs::read_to_string(redis.dir.join("log")).unwrap_or_default();
            // Redis 7.0 writes "now ready" for a Unix socket, later ones
            // "Ready".
            if log.to_lowercase().contains("ready to accept connections") {
                return redis;
            }
            let err = std::fs::read_to_string(redis.dir.join("err")).unwrap_or_default();
            assert!(Instant::now() < deadline, "Redis didn't start:\n{log}{err}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn client(&self) -> Client {
        Client::to(&self.socket)
    }

    /// The URL a program reaches it by.
    fn url(&self) -> String {
        url(&self.socket)
    }
}

/// The URL of the Redis on `socket`.
fn url(socket: &Path) -> String {
    format!("unix://{}", socket.display())
}

impl Drop for Redis {
    fn drop(&mut self) {
        drop(self.supervisor.stdin.take());
        let _ = self.supervisor.wait();
    }
}

/// A plain Redis connection, for what the test does from outside the
/// program: publishing as another service would, and asking the server
/// what it holds.
struct Client {
    stream: UnixStream,
    decoder: Decoder,
    pending: Vec<u8>,
}

impl Client {
    fn to(socket: &Path) -> Client {
        let stream = UnixStream::connect(socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        Client {
            stream,
            decoder: Decoder::new(16 << 20),
            pending: Vec::new(),
        }
    }

    fn call(&mut self, arguments: &[&[u8]]) -> Frame {
        let mut out = Vec::new();
        skate_resp::encode(arguments, &mut out);
        self.stream.write_all(&out).unwrap();
        loop {
            if !self.pending.is_empty() {
                let input = std::mem::take(&mut self.pending);
                match self.decoder.decode(&input, |_| Ok::<(), ()>(())).unwrap() {
                    Progress::Frame { frame, consumed } => {
                        self.pending = input[consumed..].to_vec();
                        return frame;
                    }
                    Progress::NeedMore => {}
                }
            }
            let mut chunk = [0; 4096];
            let n = self.stream.read(&mut chunk).unwrap();
            assert!(n > 0, "Redis closed the test's connection");
            self.pending.extend_from_slice(&chunk[..n]);
        }
    }

    fn command(&mut self, words: &[&str]) -> Frame {
        let arguments: Vec<&[u8]> = words.iter().map(|w| w.as_bytes()).collect();
        self.call(&arguments)
    }

    fn publish(&mut self, channel: &str, text: &[u8]) {
        self.call(&[b"PUBLISH", channel.as_bytes(), text]);
    }

    /// `PUBSUB NUMSUB channel`: how many clients are subscribed to it.
    fn subscribers(&mut self, channel: &str) -> i64 {
        match self.command(&["PUBSUB", "NUMSUB", channel]) {
            Frame::Array(items) => match items.get(1) {
                Some(Frame::Integer(n)) => *n,
                other => panic!("{other:?}"),
            },
            Frame::Map(pairs) => match pairs.first() {
                Some((_, Frame::Integer(n))) => *n,
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }

    /// `PUBSUB NUMPAT`: how many patterns are subscribed to.
    fn patterns(&mut self) -> i64 {
        match self.command(&["PUBSUB", "NUMPAT"]) {
            Frame::Integer(n) => n,
            other => panic!("{other:?}"),
        }
    }
}

// ---- the app ----

/// The app the tests serve, on the Redis on `redis`: `label` names its
/// version, and `on_start` is Skate run in `onStart` (with `context` in
/// scope), usually subscriptions.
///
/// Its handler logs `heard TEXT on CHANNEL by LABEL`; a message `fail`
/// fails, `sleep:N` holds its queue N milliseconds first (logging
/// `holding CHANNEL by LABEL` as it starts, for a test to wait for), and
/// `quiet` logs nothing. Its
/// `onMissed` logs `missed CHANNEL by LABEL`.
///
/// - `/subscribe?name=n` (`&pattern=1` for a pattern), `/unsubscribe`,
///   `/subscribed` and `/publish?name=n&text=t` do as they say.
/// - `/slow?s=3` holds a worker on this version for three seconds.
fn app(label: &str, redis: &Path, on_start: &str) -> String {
    "import @skate.channel [Channel, ChannelMessage];
import @skate.errors [SimpleError];
import @skate.http [Application, Request, Response];
import @skate.log [log];
import @skate.redis [Redis];
import @skate.timestamp [Duration, Timestamp];

type Context = { label: string, cache: Redis };

constant cache = Redis.configure('URL') ?? panic('configured');

constant pause = (span: Duration): void => {
    constant until = Timestamp.now() + span;
    while (Timestamp.now() < until) {}
};

constant heard = (message: ChannelMessage, context: Context): Result<void, Error> => {
    if (message.text == 'quiet') {
        return ok();
    }
    if (message.text == 'fail') {
        fail SimpleError({ reason: 'the disk is full' });
    }
    if (message.text.startsWith('sleep:')) {
        log('info', `holding {message.channel} by {context.label}`);
        pause(Duration.fromMilliseconds(integer.parse(message.text.replace('sleep:', '')) ?? panic('a number')));
    }
    log('info', `heard {message.text} on {message.channel} by {context.label}`);
    return ok();
};

constant missed = (channel: string, context: Context): Result<void, Error> => {
    log('info', `missed {channel} by {context.label}`);
    return ok();
};

constant configured = (context: Context, name: string, pattern: boolean = false): Channel =>
    Channel.configure(context.cache, name, pattern = pattern) ?? panic('configured');

constant prepare = (context: Context): Result<void, Error> => {
ON_START
    return ok();
};

constant param = (request: Request, name: string): string => request.url.query.get(name) ?? '';

constant respond = (request: Request, response: Response, context: Context): Response => {
    if (request.url.path == '/slow') {
        pause(Duration.fromSeconds(integer.parse(param(request, 's')) ?? panic('a number')));
        return response.setText(context.label);
    }
    constant named = configured(context, param(request, 'name'), pattern = param(request, 'pattern') == '1');
    if (request.url.path == '/subscribe') {
        named.subscribe(context, heard, missed);
        return response.setText('subscribed');
    }
    if (request.url.path == '/unsubscribe') {
        named.unsubscribe();
        return response.setText('unsubscribed');
    }
    if (request.url.path == '/subscribed') {
        return response.setText(`{named.subscribed}`);
    }
    constant result = named.publish(param(request, 'text'));
    return match (result) {
        Error => response.setText(result.message),
        void => response.setText('published'),
    };
};

export constant app = Application.create(
    onRequest = respond,
    context = Context({ label: 'LABEL', cache }),
    onStart = prepare,
);
"
    .replace("URL", &url(redis))
    .replace("LABEL", label)
    .replace("ON_START", on_start)
}

/// `onStart`'s line subscribing to `name`.
fn subscribing(name: &str) -> String {
    format!("    configured(context, '{name}').subscribe(context, heard, missed);\n")
}

/// A project in a new temporary directory, listening on a Unix socket
/// there.
struct Project {
    dir: tempfile::TempDir,
    socket: PathBuf,
    /// `REDIS_URL`, for a project that reads it.
    redis_url: Option<String>,
}

impl Project {
    /// `config` is the rest of `skate.toml`, after the address and the
    /// grant of the Redis on `redis`: lines before any heading are the
    /// server's.
    fn new(redis: &Path, config: &str, index: &str) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let project = Project {
            socket: socket_in(dir.path()),
            dir,
            redis_url: None,
        };
        std::fs::create_dir_all(project.dir.path().join("src")).unwrap();
        std::fs::write(
            project.dir.path().join("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n\n[http]\nhosts = ['test', 't', 'app.example.com', '127.0.0.1']\n\n[files]\nwrite = ['{}']\n\n[profiles.production.server]\naddress = '{}'\n{config}",
                skate_config::read_current_minor(),
                redis.display(),
                address(&project.socket)
            ),
        )
        .unwrap();
        project.write(index);
        project
    }

    /// `examples/<name>`, on the Redis on `redis`, which `REDIS_URL`
    /// names.
    fn example(redis: &Path, name: &str) -> Project {
        let from = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(name)
            .join("src");
        let mut project = Project::new(redis, "", "");
        project.redis_url = Some(url(redis));
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(
                entry.path(),
                project.dir.path().join("src").join(entry.file_name()),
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
        if let Some(url) = &self.redis_url {
            command.env("REDIS_URL", url);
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

/// The level of the line whose message is `message`.
fn level_of(log: &str, message: &str) -> Option<String> {
    log.lines()
        .find(|line| line.get(46..).is_some_and(|m| m.starts_with(message)))
        .and_then(|line| line.get(25..32))
        .map(|level| level.trim_end().to_string())
}

fn get(socket: &Path, target: &str) -> (u16, String) {
    let mut stream = UnixStream::connect(socket).unwrap();
    write!(
        stream,
        "GET {target} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n"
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

/// Gives a queue time to run what it would have run, before asserting it
/// didn't.
fn settle() {
    std::thread::sleep(Duration::from_millis(300));
}

// ---- the tests ----

/// A `PUBLISH` from outside the program runs the handler subscribed in
/// `onStart`: the program reacts to a publisher it knows nothing of,
/// with the text exactly as sent.
#[test]
fn a_publish_from_outside_runs_the_handler() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let project = Project::new(
        &redis.socket,
        "",
        &app("one", &redis.socket, &subscribing("news")),
    );
    let server = project.serve();
    let mut client = redis.client();
    assert_eq!(client.subscribers("news"), 1);
    client.publish("news", "hello there".as_bytes());
    assert_eq!(
        server.wait_for("heard "),
        "heard hello there on news by one"
    );
    // Subscribed from the start, so nothing was missed.
    assert!(server.lines("missed ").is_empty(), "{}", server.log());
    server.stop();
}

/// A handler doesn't run before `onStart` has returned: a message
/// published from `onStart` itself, after subscribing, waits for it.
#[test]
fn a_handler_runs_only_after_on_start_returns() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let on_start = "    constant news = configured(context, 'news');
    news.subscribe(context, heard, missed);
    try news.publish('early');
    // Long enough for Redis to have delivered it to this process.
    pause(Duration.fromMilliseconds(300));
    log('info', 'onStart returning');
";
    let project = Project::new(&redis.socket, "", &app("one", &redis.socket, on_start));
    let server = project.serve();
    server.wait_for("heard early ");
    let said = server.messages();
    let returning = said.iter().position(|m| m == "onStart returning");
    let heard = said.iter().position(|m| m.starts_with("heard early "));
    assert!(returning.is_some() && returning < heard, "{}", server.log());
    server.stop();
}

/// Two processes on one Redis: a publish in A runs the handler in A and
/// in B, once each; and 100 numbered messages arrive as 1 to 100, in
/// order, in both (the nearest wrong answer is a pool running a
/// channel's messages side by side, out of order).
#[test]
fn two_processes_each_run_every_message_in_order() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let a = Project::new(
        &redis.socket,
        "workers = 4\n",
        &app("a", &redis.socket, &subscribing("news")),
    );
    let b = Project::new(
        &redis.socket,
        "workers = 4\n",
        &app("b", &redis.socket, &subscribing("news")),
    );
    let (a, b) = (a.serve(), b.serve());
    assert_eq!(
        a.get("/publish?name=news&text=hello"),
        (200, "published".into()),
        "{}",
        a.log()
    );
    a.wait_for("heard hello on news by a");
    b.wait_for("heard hello on news by b");
    settle();
    assert_eq!(a.lines("heard hello").len(), 1, "{}", a.log());
    assert_eq!(b.lines("heard hello").len(), 1, "{}", b.log());
    let mut client = redis.client();
    for n in 1..=100 {
        client.publish("news", n.to_string().as_bytes());
    }
    let expected: Vec<String> = (1..=100)
        .map(|n| format!("heard {n} on news by "))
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

/// One channel has one queue: a handler that takes 500 ms on the first
/// message holds up the second on its channel, but not a message on
/// another channel, which runs meanwhile.
#[test]
fn a_slow_handler_holds_up_its_own_channel_only() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let on_start = format!("{}{}", subscribing("a"), subscribing("b"));
    let project = Project::new(
        &redis.socket,
        "workers = 4\n",
        &app("one", &redis.socket, &on_start),
    );
    let server = project.serve();
    let mut client = redis.client();
    client.publish("a", b"sleep:500");
    client.publish("a", b"second");
    server.wait_for("holding a by one");
    client.publish("b", b"other");
    server.wait_for("heard second ");
    let said = server.messages();
    let at = |start: &str| said.iter().position(|m| m.starts_with(start)).unwrap();
    assert!(
        at("heard other on b") < at("heard sleep:500 on a"),
        "{}",
        server.log()
    );
    assert!(
        at("heard sleep:500 on a") < at("heard second on a"),
        "{}",
        server.log()
    );
    server.stop();
}

/// A pattern hears `orders.created` and `orders.shipped`, each named in
/// `message.channel`, and not `invoices.created`; it can't be published
/// to; Redis counts it as one pattern while it's subscribed and none
/// after `unsubscribe`. A keyspace event is a plain channel: a key set
/// to expire in 100 ms arrives on `__keyevent@0__:expired` with the key
/// as the text.
#[test]
fn a_pattern_hears_the_channels_it_matches() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let mut client = redis.client();
    client.command(&["CONFIG", "SET", "notify-keyspace-events", "Ex"]);
    let on_start =
        "    configured(context, 'orders.*', pattern = true).subscribe(context, heard, missed);
    configured(context, '__keyevent@0__:expired').subscribe(context, heard, missed);
";
    let project = Project::new(&redis.socket, "", &app("one", &redis.socket, on_start));
    let server = project.serve();
    assert_eq!(client.patterns(), 1);
    client.publish("orders.created", b"1");
    client.publish("invoices.created", b"2");
    client.publish("orders.shipped", b"3");
    let heard = server.wait_for_count("heard ", 2);
    settle();
    assert_eq!(
        server.lines("heard "),
        [
            "heard 1 on orders.created by one",
            "heard 3 on orders.shipped by one"
        ],
        "{heard:?}"
    );
    assert_eq!(
        server.get("/publish?name=orders.*&pattern=1&text=4"),
        (
            200,
            "publishing to the channel `orders.*` failed: `orders.*` is a pattern, which can be subscribed to but not published to: publish to one of the channels it matches, configured without `pattern`".into()
        )
    );
    client.command(&["SET", "cart:42", "x", "PX", "100"]);
    server.wait_for("heard cart:42 on __keyevent@0__:expired by one");
    assert_eq!(
        server.get("/unsubscribe?name=orders.*&pattern=1"),
        (200, "unsubscribed".into())
    );
    // Redis is told between reads of the connection.
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.patterns() != 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(client.patterns(), 0);
    server.stop();
}

/// A subscription made from a request is at Redis when the request
/// ends; a message published then is handled, and after the request that
/// unsubscribes, the channel is gone at Redis and a message published
/// to it isn't.
#[test]
fn subscribing_and_unsubscribing_from_a_request() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let project = Project::new(&redis.socket, "", &app("one", &redis.socket, ""));
    let server = project.serve();
    let mut client = redis.client();
    assert_eq!(client.subscribers("live"), 0);
    assert_eq!(server.get("/subscribed?name=live"), (200, "false".into()));
    assert_eq!(
        server.get("/subscribe?name=live"),
        (200, "subscribed".into())
    );
    assert_eq!(client.subscribers("live"), 1);
    assert_eq!(server.get("/subscribed?name=live"), (200, "true".into()));
    client.publish("live", b"between");
    server.wait_for("heard between on live by one");
    assert_eq!(
        server.get("/unsubscribe?name=live"),
        (200, "unsubscribed".into())
    );
    assert_eq!(server.get("/subscribed?name=live"), (200, "false".into()));
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.subscribers("live") != 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(client.subscribers("live"), 0);
    client.publish("live", b"after");
    settle();
    assert!(server.lines("heard after").is_empty(), "{}", server.log());
    // Subscribed when Redis answered at once, so nothing was missed.
    assert!(server.lines("missed ").is_empty(), "{}", server.log());
    server.stop();
}

/// Redis not running as `onStart` subscribes: the server starts anyway,
/// says once that it can't reach Redis, and when Redis is up the
/// subscription becomes live, `onMissed` runs, and a publish is handled.
#[test]
fn a_redis_that_is_down_at_start_is_waited_for() {
    let Some(bin) = redis_bin() else { return };
    let place = tempfile::tempdir().unwrap();
    let socket = place.path().join("redis.sock");
    let shown = url(&socket);
    let project = Project::new(&socket, "", &app("one", &socket, &subscribing("news")));
    let server = project.serve();
    let warning = server.wait_for(&format!(
        "the subscriber connection to {shown} couldn't be opened: "
    ));
    assert!(
        warning.ends_with("; trying again, and each channel's `onMissed` runs once it's open"),
        "{warning}"
    );
    assert_eq!(
        level_of(&server.log(), "the subscriber connection").as_deref(),
        Some("warning")
    );
    // A publish while it's down is the caller's failure, and nothing is
    // delivered in its place.
    assert_eq!(
        server.get("/publish?name=news&text=lost"),
        (
            200,
            format!(
                "publishing to the channel `news` failed: couldn't connect to {shown}: there's no socket at `{}`: check the path, and that the server is running",
                socket.display()
            )
        )
    );
    let redis = Redis::on(&bin, Some(&socket));
    server.wait_for("missed news by one");
    server.wait_for(&format!("the subscriber connection to {shown} is back"));
    let mut client = redis.client();
    assert_eq!(client.subscribers("news"), 1);
    client.publish("news", b"up");
    server.wait_for("heard up on news by one");
    // Said once for the outage, however many tries it took.
    assert_eq!(
        server.lines("the subscriber connection to").len(),
        2,
        "{}",
        server.log()
    );
    assert_eq!(server.lines("missed ").len(), 1, "{}", server.log());
    server.stop();
}

/// `CLIENT KILL` on the subscriber connection: a warning, a reconnect,
/// `onMissed` once for each of its channels, and a publish afterwards is
/// handled.
#[test]
fn a_killed_connection_reconnects_and_runs_on_missed() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let on_start = format!("{}{}", subscribing("news"), subscribing("prices"));
    let project = Project::new(&redis.socket, "", &app("one", &redis.socket, &on_start));
    let server = project.serve();
    let mut client = redis.client();
    assert!(matches!(
        client.command(&["CLIENT", "KILL", "TYPE", "pubsub"]),
        Frame::Integer(1)
    ));
    let lost = server.wait_for(&format!(
        "the subscriber connection to {} was lost: ",
        redis.url()
    ));
    assert!(
        lost.ends_with(
            "; reconnecting, and the `onMissed` of each of its 2 channels runs once it's back"
        ),
        "{lost}"
    );
    assert_eq!(
        level_of(&server.log(), "the subscriber connection").as_deref(),
        Some("warning")
    );
    server.wait_for("missed news by one");
    server.wait_for("missed prices by one");
    client.publish("news", b"again");
    server.wait_for("heard again on news by one");
    settle();
    let mut missed = server.lines("missed ");
    missed.sort();
    assert_eq!(missed, ["missed news by one", "missed prices by one"]);
    server.stop();
}

/// Falling behind: with `buffer = '1KB'`, eight messages of 128 bytes
/// waiting behind a slow one (1,024 bytes, exactly the buffer) are all
/// delivered; nine are dropped, the ninth with them, `onMissed` runs
/// once, after which the next message runs, and the log counts them. A
/// message over `message` and one that isn't UTF-8 aren't delivered, and
/// each runs `onMissed`.
#[test]
fn falling_behind_the_buffer_drops_what_waits_and_runs_on_missed() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let project = Project::new(
        &redis.socket,
        "\n[profiles.production.subscriptions]\nbuffer = '1KB'\nmessage = '1KB'\n",
        &app("one", &redis.socket, &subscribing("news")),
    );
    let server = project.serve();
    let mut client = redis.client();
    let text = |n: usize| format!("{n:x<128}");
    // Each burst waits until the slow one is running: until then it's
    // waiting too, and counts against the buffer.
    client.publish("news", b"sleep:500");
    server.wait_for("holding news by one");
    for n in 1..=8 {
        client.publish("news", text(n).as_bytes());
    }
    server.wait_for_count("heard ", 9);
    settle();
    assert!(server.lines("missed ").is_empty(), "{}", server.log());

    client.publish("news", b"sleep:500");
    server.wait_for_count("holding news by one", 2);
    for n in 11..=19 {
        client.publish("news", text(n).as_bytes());
    }
    client.publish("news", b"after");
    server.wait_for("heard after on news by one");
    let said = server.messages();
    let at = |start: &str| said.iter().position(|m| m.starts_with(start));
    assert_eq!(
        server.lines("the channel `news` fell behind"),
        [
            "the channel `news` fell behind: 9 messages waiting past `subscriptions.buffer` (1KB) were dropped, and its `onMissed` runs next"
        ]
    );
    assert!(
        at("heard 11").is_none() && at("heard 19").is_none(),
        "{}",
        server.log()
    );
    assert!(
        at("missed news by one") < at("heard after"),
        "{}",
        server.log()
    );
    assert_eq!(server.lines("missed ").len(), 1, "{}", server.log());

    client.publish("news", "y".repeat(1025).as_bytes());
    server.wait_for_count("missed ", 2);
    assert_eq!(
        server.lines("a message on the channel `news` wasn't delivered"),
        [
            "a message on the channel `news` wasn't delivered: it's 1025B, over `subscriptions.message` (1KB), so its `onMissed` runs"
        ]
    );
    client.publish("news", &[b'o', b'k', 0xff]);
    server.wait_for_count("missed ", 3);
    assert!(
        server.log().contains(
            "a message on the channel `news` wasn't delivered: it isn't UTF-8 text, so its `onMissed` runs"
        ),
        "{}",
        server.log()
    );
    // Exactly the limit is delivered.
    client.publish("news", "z".repeat(1024).as_bytes());
    server.wait_for("heard zzz");
    server.stop();
}

/// A handler that fails is logged at `error` with its channel under a
/// reference of its own, with where it failed, and the next message
/// still runs; the failed one isn't run again.
#[test]
fn a_failing_handler_is_logged_and_the_next_message_runs() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let project = Project::new(
        &redis.socket,
        "",
        &app("one", &redis.socket, &subscribing("news")),
    );
    let server = project.serve();
    let mut client = redis.client();
    client.publish("news", b"fail");
    client.publish("news", b"next");
    server.wait_for("heard next on news by one");
    settle();
    let log = server.log();
    let failed: Vec<&str> = log
        .lines()
        .filter(|line| {
            line.get(46..)
                .is_some_and(|m| m.starts_with("`onMessage` for"))
        })
        .collect();
    assert_eq!(failed.len(), 1, "{log}");
    assert_eq!(
        failed[0].get(46..),
        Some("`onMessage` for the channel `news` failed: the disk is full"),
        "{log}"
    );
    assert_eq!(failed[0].get(25..32).map(str::trim_end), Some("error"));
    let reference = failed[0].get(33..45).unwrap_or_default();
    assert!(
        reference.len() == 12 && reference.bytes().all(|b| b.is_ascii_hexdigit()),
        "{log}"
    );
    assert!(
        log.lines()
            .any(|l| l.contains(reference) && l.contains("failed at heard (src/index.sk8:")),
        "{log}"
    );
    server.stop();
}

/// A reload: a channel both versions subscribe to stays subscribed at
/// Redis throughout; while the old version is held by a request, each
/// version's handler runs for a message, on its own code; once it's
/// released, its subscription is named in the line after the release
/// line, and only the new version's runs.
#[test]
fn a_reload_runs_both_versions_until_the_old_one_is_released() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let project = Project::new(
        &redis.socket,
        "workers = 4\n",
        &app("one", &redis.socket, &subscribing("news")),
    );
    let server = project.serve();
    let mut client = redis.client();
    let socket = server.socket.clone();
    let slow = std::thread::spawn(move || get(&socket, "/slow?s=4"));
    std::thread::sleep(Duration::from_millis(200));
    project.write(&app("two", &redis.socket, &subscribing("news")));
    server.signal("HUP");
    server.wait_for("reloaded: version 2 ");
    assert_eq!(client.subscribers("news"), 1);
    client.publish("news", b"during");
    server.wait_for("heard during on news by one");
    server.wait_for("heard during on news by two");
    assert_eq!(slow.join().unwrap(), (200, "one".into()));
    server.wait_for("version 1 has finished its last request");
    server.wait_for("version 1: ");
    let said = server.messages();
    let released = said
        .iter()
        .position(|m| m.starts_with("version 1 has finished"))
        .unwrap();
    assert_eq!(
        said[released + 1],
        "version 1: 1 subscription was dropped (news)",
        "{}",
        server.log()
    );
    assert_eq!(client.subscribers("news"), 1);
    client.publish("news", b"after");
    server.wait_for("heard after on news by two");
    settle();
    assert!(
        server.lines("heard after on news by one").is_empty(),
        "{}",
        server.log()
    );
    // Never unsubscribed in between, so never missed anything.
    assert!(server.lines("missed ").is_empty(), "{}", server.log());
    server.stop();
}

/// A reload whose `onStart` subscribes and then fails leaves nothing:
/// the channel only it wanted is never left subscribed at Redis.
#[test]
fn a_failed_on_start_leaves_no_subscription() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let project = Project::new(
        &redis.socket,
        "",
        &app("one", &redis.socket, &subscribing("news")),
    );
    let server = project.serve();
    let failing = format!(
        "{}    if (context.label == 'two') {{\n        fail SimpleError({{ reason: 'not today' }});\n    }}\n",
        subscribing("only")
    );
    project.write(&app("two", &redis.socket, &failing));
    server.signal("HUP");
    server.wait_for("reload failed, so version 1 keeps serving: ");
    let mut client = redis.client();
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.subscribers("only") != 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(client.subscribers("only"), 0);
    client.publish("only", b"nobody");
    client.publish("news", b"still");
    server.wait_for("heard still on news by one");
    settle();
    assert!(server.lines("heard nobody").is_empty(), "{}", server.log());
    server.stop();
}

/// At shutdown the connection closes first and nothing more runs: the
/// message running finishes, the ones waiting are counted in one line,
/// and the process exits well inside `shutdown_timeout`.
#[test]
fn shutdown_drops_what_waits_and_says_how_many() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let project = Project::new(
        &redis.socket,
        "",
        &app("one", &redis.socket, &subscribing("news")),
    );
    let server = project.serve();
    let mut client = redis.client();
    client.publish("news", b"sleep:800");
    server.wait_for("holding news by one");
    for n in 1..=5 {
        client.publish("news", n.to_string().as_bytes());
    }
    // Time for the five to reach the server, which logs nothing then.
    std::thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    let log = server.stop();
    assert!(started.elapsed() < Duration::from_secs(10), "{log}");
    let said = messages(&log);
    let down = said.iter().position(|m| m == "shutting down").unwrap();
    let after: Vec<&String> = said[down..].iter().collect();
    assert!(
        after
            .iter()
            .any(|m| *m == "version 1: 1 subscription was dropped (news)"),
        "{log}"
    );
    assert!(
        after
            .iter()
            .any(|m| *m == "5 channel messages that were waiting were dropped"),
        "{log}"
    );
    assert!(!log.contains("heard 1 on news"), "{log}");
}

/// One channel more than `subscriptions.maximum` is a panic in the run
/// that subscribes, naming the setting; the ones before it stay.
#[test]
fn one_channel_over_the_maximum_panics_naming_the_setting() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let project = Project::new(
        &redis.socket,
        "\n[profiles.production.subscriptions]\nmaximum = 1\n",
        &app("one", &redis.socket, &subscribing("news")),
    );
    let server = project.serve();
    assert_eq!(server.get("/subscribe?name=more").0, 500);
    // The request's line is written as its run ends, after the response.
    let line = server.wait_for("GET /subscribe 500 ");
    assert!(
        line.contains(": this process can't subscribe to `more`: it already holds as many channels as `subscriptions.maximum` allows (1). "),
        "{}",
        server.log()
    );
    let mut client = redis.client();
    assert_eq!(client.subscribers("more"), 0);
    client.publish("news", b"kept");
    server.wait_for("heard kept on news by one");
    server.stop();
}

/// `unsubscribe` from a request while a message runs: what was waiting
/// behind it in the queue is dropped with the subscription, and runs no
/// handler, though it arrived before the request.
#[test]
fn unsubscribing_drops_what_waits_in_the_lane() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let project = Project::new(
        &redis.socket,
        "workers = 4\n",
        &app("one", &redis.socket, &subscribing("news")),
    );
    let server = project.serve();
    let mut client = redis.client();
    client.publish("news", b"sleep:600");
    client.publish("news", b"waiting");
    server.wait_for("holding news by one");
    // Time for `waiting` to reach the server, which logs nothing then.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        server.get("/unsubscribe?name=news"),
        (200, "unsubscribed".into())
    );
    server.wait_for("heard sleep:600 on news by one");
    settle();
    assert!(server.lines("heard waiting").is_empty(), "{}", server.log());
    server.stop();
}

/// Measures, rather than asserts, what a queue costs (the issue's
/// estimates, replaced by numbers from this machine): how many messages
/// a second one queue runs when its handler does nothing, so each is the
/// cost of a run that forwards nothing, and how long one message takes
/// from `PUBLISH` to its handler having run. Run it with `cargo test -p
/// skate-serve --test channels -- --ignored --nocapture measure`, in a
/// release build for numbers worth quoting.
#[test]
#[ignore]
fn measure_one_lane() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let project = Project::new(
        &redis.socket,
        "",
        &app("one", &redis.socket, &subscribing("news")),
    );
    let server = project.serve();
    let mut client = redis.client();
    const COUNT: usize = 5000;
    let started = Instant::now();
    for _ in 0..COUNT {
        client.publish("news", b"quiet");
    }
    client.publish("news", b"done");
    server.wait_for("heard done ");
    let elapsed = started.elapsed();
    shout(&format!(
        "one queue: {COUNT} messages in {elapsed:?}, {:.0} a second, {:?} a run\n",
        COUNT as f64 / elapsed.as_secs_f64(),
        elapsed / COUNT as u32
    ));
    let mut total = Duration::ZERO;
    const ROUNDS: usize = 50;
    for n in 0..ROUNDS {
        let sent = Instant::now();
        client.publish("news", format!("ping{n}").as_bytes());
        let line = format!("heard ping{n} ");
        while !server.messages().iter().any(|m| m.starts_with(&line)) {
            std::thread::sleep(Duration::from_micros(200));
        }
        total += sent.elapsed();
    }
    shout(&format!(
        "one message from PUBLISH to its handler's log line: {:?} on average over {ROUNDS}\n",
        total / ROUNDS as u32
    ));
    server.stop();
}

// ---- what is built on them ----

/// An app with one `Broadcast` on the channel `broadcast`: a WebSocket
/// on `/socket?group=g` joins `g` as it opens, and `/send?group=g&text=t`
/// sends `t` to `g`, answering `sent` or the publish's failure.
fn broadcasting(redis: &Path) -> String {
    "import @skate.broadcast [Broadcast];
import @skate.channel [Channel];
import @skate.http [Application, Request, Response];
import @skate.http.websocket [WebSocket, WebSocketHandler];
import @skate.redis [Redis];

type Context = { members: Broadcast };

constant cache = Redis.configure('URL') ?? panic('configured');

constant param = (request: Request, name: string): string => request.url.query.get(name) ?? '';

constant join = (socket: WebSocket, state: {}, context: Context): Result<{}, Error> => {
    context.members.add(socket, param(socket.request, 'group'));
    return ok(state);
};

constant member = WebSocketHandler.create(onOpen = join);

constant respond = (request: Request, response: Response, context: Context): Response => {
    if (request.url.path == '/socket') {
        constant upgraded = response.upgrade(request, member, context) ??
            return response.setText('refused');
        return upgraded;
    }
    constant sent = context.members.sendText(param(request, 'group'), param(request, 'text'));
    return match (sent) {
        Error => response.setText(sent.message),
        void => response.setText('sent'),
    };
};

export constant app = Application.create(
    context = Context({
        members: Broadcast.create(Channel.configure(cache, 'broadcast') ?? panic('configured')),
    }),
    onRequest = respond,
);
"
    .replace("URL", &url(redis))
}

/// Waits until `count` clients are subscribed to `channel`.
fn wait_for_subscribers(redis: &Redis, channel: &str, count: i64) {
    let mut client = redis.client();
    let started = Instant::now();
    while client.subscribers(channel) != count {
        assert!(
            started.elapsed() < WAIT,
            "{channel} never had {count} subscribers"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `@skate.broadcast` in two processes on one Redis (*WebSockets and
/// pub/sub*, decision 31). Neither listens until a connection joins it;
/// a send made in either reaches a member in both, once, and every
/// member sees the sends in the one order they were published, whichever
/// process made each; a member of another group hears none of it. When
/// the subscriber connections are killed, each process closes its
/// members with 1013, `missed messages`.
#[test]
fn a_broadcast_reaches_the_members_in_every_process() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let (a, b) = (
        Project::new(&redis.socket, "", &broadcasting(&redis.socket)),
        Project::new(&redis.socket, "", &broadcasting(&redis.socket)),
    );
    let (a, b) = (a.serve(), b.serve());
    assert_eq!(redis.client().subscribers("broadcast"), 0);
    let mut in_a = Socket::connect(&a.socket, "/socket?group=g", "");
    wait_for_subscribers(&redis, "broadcast", 1);
    let mut in_b = Socket::connect(&b.socket, "/socket?group=g", "");
    let mut elsewhere = Socket::connect(&b.socket, "/socket?group=h", "");
    wait_for_subscribers(&redis, "broadcast", 2);
    for (server, text) in [(&b, "1"), (&a, "2"), (&b, "3")] {
        assert_eq!(
            server.get(&format!("/send?group=g&text={text}")),
            (200, "sent".into()),
            "{}",
            server.log()
        );
    }
    for member in [&mut in_a, &mut in_b] {
        assert_eq!(
            [member.read(), member.read(), member.read()],
            ["1", "2", "3"]
        );
    }
    assert_eq!(elsewhere.frame_within(Duration::from_millis(300)), None);
    let mut client = redis.client();
    assert!(matches!(
        client.command(&["CLIENT", "KILL", "TYPE", "pubsub"]),
        Frame::Integer(2)
    ));
    for member in [&mut in_a, &mut in_b, &mut elsewhere] {
        assert_eq!(member.closed(), (1013, "missed messages".into()));
    }
    drop((in_a, in_b, elsewhere));
    a.stop();
    b.stop();
}

/// Sends `request` to the server on `socket` and reads the whole
/// response: its status, its head and its body.
fn exchange(socket: &Path, request: &str) -> (u16, String, String) {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    (head[9..12].parse().unwrap(), head.into(), body.into())
}

/// `POST target` with a JSON body and the cookie `cookie` (`""` for
/// none): the status, and the `name=value` of a cookie it sets.
fn post_as(socket: &Path, target: &str, cookie: &str, json: &str) -> (u16, String) {
    let cookie = if cookie.is_empty() {
        String::new()
    } else {
        format!("Cookie: {cookie}\r\n")
    };
    let (status, head, _) = exchange(
        socket,
        &format!(
            "POST {target} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n{cookie}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{json}",
            json.len()
        ),
    );
    let set = head
        .lines()
        .find_map(|line| line.strip_prefix("set-cookie: "))
        .and_then(|value| value.split(';').next())
        .unwrap_or_default()
        .to_string();
    (status, set)
}

/// The chat (`examples/chat`, in the guide `guides/chat`),
/// served by two processes on one Redis, which holds both its lines'
/// channel and its sessions. Ann in A and Bob in B are in one room: a
/// line said in either reaches both, in one order. Ann signs out on B,
/// and her connection on A closes with 3000, through the store's
/// announcement; Bob's stays open, and still hears the room.
#[test]
fn the_chat_runs_in_two_processes() {
    let Some(bin) = redis_bin() else { return };
    let redis = Redis::start(&bin);
    let (a, b) = (
        Project::example(&redis.socket, "chat"),
        Project::example(&redis.socket, "chat"),
    );
    let (a, b) = (a.serve(), b.serve());
    let (status, ann) = post_as(&a.socket, "/signin", "", r#"{"name":"Ann"}"#);
    assert_eq!(status, 200, "{}", a.log());
    assert!(ann.starts_with("__Host-session="), "{ann}");
    let (_, bob) = post_as(&b.socket, "/signin", "", r#"{"name":"Bob"}"#);
    let mut in_a = Socket::connect(&a.socket, "/chat/lobby", &format!("Cookie: {ann}\r\n"));
    let mut in_b = Socket::connect(&b.socket, "/chat/lobby", &format!("Cookie: {bob}\r\n"));
    // Both processes listen to the lines before anything is said.
    wait_for_subscribers(&redis, "chat-lines", 2);
    in_a.text("hello");
    let hello = r#"{"from":"Ann","text":"hello"}"#;
    assert_eq!(in_b.read(), hello);
    in_b.text("hi");
    let hi = r#"{"from":"Bob","text":"hi"}"#;
    assert_eq!(in_b.read(), hi);
    assert_eq!([in_a.read(), in_a.read()], [hello, hi]);
    assert_eq!(post_as(&b.socket, "/signout", &ann, "").0, 200);
    assert_eq!(in_a.closed(), (3000, "session ended".into()));
    in_b.text("still here");
    assert_eq!(in_b.read(), r#"{"from":"Bob","text":"still here"}"#);
    drop((in_a, in_b));
    a.stop();
    b.stop();
}
