//! Timers and `Shared` values in a real server, on the real clock
//! (decisions: *WebSockets and pub/sub*, 19, 27 and 28; *Application
//! value*, 9 to 11; `std/process#timers-and-shared-values`):
//! a timer runs on a worker at its time, on the version that set it,
//! until that version is released; the release line names what was
//! dropped; shutdown runs nothing; a `Shared` value set in one request
//! is what the next reads on every worker, and a reload starts from
//! `initial`. The language side, under a test's clock, is
//! `corpus/features/timers` and `corpus/features/shared`.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod client;

use client::{address, socket_in};

/// The app the tests serve: `label` names its version.
///
/// - `/set?key=k&ms=200` sets a timer `ms` on, which logs `fired k on
///   label after Nms`, N measured from when it was set.
/// - `/fail?key=k&ms=200` sets one whose function fails.
/// - `/cancel?key=k` cancels one.
/// - `/note` reads the `Shared` note, holding the worker for `hold`
///   milliseconds first, and `/note?to=v` sets it.
/// - `/started` is what `onStart` put in its own `Shared`.
/// - `/hold?key=k&ms=200` holds a worker on this version, logging
///   `holding on label` as it starts, until the file `reloaded` is in
///   the project; then sets the timer `k` `ms` on, as `/set` does, and
///   holds on until the file `released` is there too. The test makes
///   each file when it's ready, rather than guess how long a reload
///   takes.
///
/// `onStart` sets `start`, 300 ms on.
fn app(label: &str) -> String {
    format!(
        "import @skate.errors [SimpleError];
import @skate.http [Application, Request, Response];
import @skate.io [FileReader];
import @skate.log [log];
import @skate.process [Shared, Timers];
import @skate.timestamp [Duration, Timestamp];

type Context = {{ label: string }};
type Ring = {{ label: string, key: string, set: Timestamp }};

constant timers = Timers.create();
constant note = Shared.create('initial');
constant started = Shared.create('not yet');

constant ring = (rung: Ring): Result<void, Error> => {{
    constant late = (Timestamp.now() - rung.set).toMilliseconds();
    log('info', `fired {{rung.key}} on {{rung.label}} after {{late}}ms`);
    return ok();
}};

constant failing = (rung: Ring): Result<void, Error> => {{
    fail SimpleError({{ reason: 'the disk is full' }});
}};

constant setTimer = (context: Context, key: string, ms: integer): void => {{
    constant now = Timestamp.now();
    timers.set(key, now + Duration.fromMilliseconds(ms), Ring({{ label: context.label, key, set: now }}), ring);
}};

constant pause = (span: Duration): void => {{
    constant until = Timestamp.now() + span;
    while (Timestamp.now() < until) {{}}
}};

// Returns once the file at `path` opens, when the test has made it.
// A request's time limit (30 s) ends a test that never does.
constant waitForFile = (path: string): void => {{
    while (true) {{
        constant file = FileReader.open(path) ?? continue;
        file.close();
        return;
    }}
}};

constant number = (request: Request, name: string): integer =>
    integer.parse(request.url.query.get(name) ?? '0') ?? panic('a number');

constant prepare = (context: Context): Result<void, Error> => {{
    setTimer(context, 'start', 300);
    started.set(context.label);
    if (context.label == 'failing') {{
        fail SimpleError({{ reason: 'not today' }});
    }}
    return ok();
}};

constant respond = (request: Request, response: Response, context: Context): Response => {{
    constant key = request.url.query.get('key') ?? '';
    if (request.url.path == '/set') {{
        setTimer(context, key, number(request, 'ms'));
        return response.setText('set');
    }}
    if (request.url.path == '/fail') {{
        constant now = Timestamp.now();
        timers.set(key, now + Duration.fromMilliseconds(number(request, 'ms')), Ring({{ label: context.label, key, set: now }}), failing);
        return response.setText('set');
    }}
    if (request.url.path == '/cancel') {{
        timers.cancel(key);
        return response.setText('cancelled');
    }}
    if (request.url.path == '/note') {{
        constant to = request.url.query.get('to');
        if (to != null) {{
            note.set(to);
            return response.setText('noted');
        }}
        constant read = note.get();
        pause(Duration.fromMilliseconds(number(request, 'hold')));
        return response.setText(read);
    }}
    if (request.url.path == '/started') {{
        return response.setText(started.get());
    }}
    if (request.url.path == '/hold') {{
        log('info', `holding on {{context.label}}`);
        waitForFile('reloaded');
        setTimer(context, key, number(request, 'ms'));
        waitForFile('released');
    }}
    return response.setText(context.label);
}};

export constant app = Application.create(onRequest = respond, context = Context({{ label: '{label}' }}), onStart = prepare);
"
    )
}

/// A project in a new temporary directory, listening on a Unix socket
/// there.
struct Project {
    dir: tempfile::TempDir,
    socket: PathBuf,
}

impl Project {
    /// `config` is the rest of `skate.toml`, after the address: lines
    /// before any heading are the server's (`workers = 4`).
    fn new(config: &str, index: &str) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let project = Project {
            socket: socket_in(dir.path()),
            dir,
        };
        std::fs::create_dir_all(project.file("src")).unwrap();
        project.configure(config);
        project.write(index);
        project
    }

    fn configure(&self, config: &str) {
        std::fs::write(
            self.file("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n\n[http]\nhosts = ['test', 't', 'app.example.com', '127.0.0.1']\n\n[profiles.production.server]\naddress = '{}'\n{config}",
                skate_config::read_current_minor(),
                address(&self.socket)
            ),
        )
        .unwrap();
    }

    fn write(&self, index: &str) {
        std::fs::write(self.file("src/index.sk8"), index).unwrap();
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// `skate serve` in the foreground, once it's listening.
    fn serve(&self) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg(self.path())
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

    /// The log's messages, at every level.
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
/// level and the reference, which have fixed widths.
fn messages(log: &str) -> Vec<String> {
    log.lines()
        .map(|line| line.get(46..).unwrap_or_default().to_string())
        .collect()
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

/// How late `fired {key} on {label} after Nms (src/index.sk8:15)` says
/// it was.
fn late(line: &str) -> u64 {
    line.rsplit_once(" after ")
        .and_then(|(_, rest)| rest.split_once("ms "))
        .and_then(|(ms, _)| ms.parse().ok())
        .unwrap_or_else(|| panic!("no time in {line:?}"))
}

/// A timer set from a request for 200 ms on runs once, on a worker, at
/// its time: between 200 and 300 ms after it was set (the nearest wrong
/// answers: at once, or on the next of some coarse tick).
#[test]
fn a_timer_set_from_a_request_runs_at_its_time() {
    let project = Project::new("", &app("one"));
    let server = project.serve();
    assert_eq!(server.get("/set?key=soon&ms=200"), (200, "set".into()));
    let line = server.wait_for("fired soon ");
    assert!(line.starts_with("fired soon on one after "), "{line}");
    let late = late(&line);
    assert!((200..300).contains(&late), "{line}");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(server.lines("fired soon ").len(), 1, "{}", server.log());
    server.stop();
}

/// A timer whose function fails is logged at `error` with its key, under
/// a reference of its own, with where it failed; it isn't run again.
#[test]
fn a_timer_that_fails_is_logged_with_its_key() {
    let project = Project::new("", &app("one"));
    let server = project.serve();
    server.get("/fail?key=boom&ms=100");
    server.wait_for("the timer `boom` failed: ");
    // Its trace follows, a line at a time.
    server.wait_for("  failed at failing (src/index.sk8:");
    std::thread::sleep(Duration::from_millis(300));
    let log = server.log();
    let failed: Vec<&str> = log
        .lines()
        .filter(|line| {
            line.get(46..)
                .is_some_and(|m| m.starts_with("the timer `boom`"))
        })
        .collect();
    assert_eq!(failed.len(), 1, "{log}");
    let line = failed[0];
    assert_eq!(line.get(25..32).map(str::trim_end), Some("error"), "{line}");
    let reference = line.get(33..45).unwrap_or_default();
    assert!(
        reference.len() == 12 && reference.bytes().all(|b| b.is_ascii_hexdigit()),
        "{line}"
    );
    assert_eq!(
        line.get(46..),
        Some("the timer `boom` failed: the disk is full"),
        "{line}"
    );
    // Its trace, under the same reference.
    assert!(
        log.lines()
            .any(|l| l.contains(reference) && l.contains("failed at failing (src/index.sk8:")),
        "{log}"
    );
    server.stop();
}

/// `onStart`'s timer runs once the version serves; setting a key again
/// replaces its timer (one run, at the second time); a cancelled timer
/// doesn't run, and cancelling a key that isn't set does nothing.
#[test]
fn on_start_s_timer_runs_and_set_replaces_and_cancel_forgets() {
    let project = Project::new("", &app("one"));
    let server = project.serve();
    let start = server.wait_for("fired start ");
    assert!(start.starts_with("fired start on one after "), "{start}");
    assert!(late(&start) >= 300, "{start}");

    server.get("/set?key=moved&ms=200");
    server.get("/set?key=moved&ms=600");
    server.get("/set?key=gone&ms=200");
    server.get("/cancel?key=gone");
    server.get("/cancel?key=never");
    let moved = server.wait_for("fired moved ");
    assert!(late(&moved) >= 600, "{moved}");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(server.lines("fired moved ").len(), 1, "{}", server.log());
    assert!(server.lines("fired gone ").is_empty(), "{}", server.log());
    server.stop();
}

/// After a reload, the old version's timers still run on it while it's
/// kept (a request is still running there), each on the old code; once
/// it's released those that hadn't fired are dropped, named in one line
/// after the release line, and never run. The new version's `onStart`
/// sets its own `start`, which runs once, on the new code. A version
/// that dropped nothing logs no second line.
///
/// Version 1 is kept by a request that holds on until the test makes a
/// file, and it's that request that moves `during` to fire after the
/// reload, so nothing here depends on how long a reload takes.
#[test]
fn a_reload_drops_the_old_version_s_timers_once_it_is_released() {
    let project = Project::new(
        "workers = 4\n\n[profiles.production.files]\nread = ['reloaded', 'released']\n",
        &app("one"),
    );
    let server = project.serve();
    server.wait_for("fired start on one");
    let socket = server.socket.clone();
    // Keeps version 1 until there's a `released` file.
    let held = std::thread::spawn(move || get(&socket, "/hold?key=during&ms=200"));
    server.wait_for("holding on one");
    // `during` is set before the reload, and due long after it until
    // the held request moves it.
    server.get("/set?key=during&ms=60000");
    server.get("/set?key=reminder:17&ms=60000");
    server.get("/set?key=reminder:18&ms=61000");
    project.write(&app("two"));
    server.signal("HUP");
    server.wait_for("reloaded: version 2 ");
    std::fs::write(project.file("reloaded"), "").unwrap();
    // Version 1's timer runs on version 1 while it's kept, after the
    // reload.
    let during = server.wait_for("fired during ");
    assert!(during.starts_with("fired during on one "), "{during}");
    let said = server.messages();
    let at = |start: &str| said.iter().position(|m| m.starts_with(start));
    assert!(
        at("reloaded: version 2 ") < at("fired during "),
        "{}",
        server.log()
    );
    assert!(
        !server.log().contains("version 1 has finished"),
        "{}",
        server.log()
    );
    std::fs::write(project.file("released"), "").unwrap();
    assert_eq!(held.join().unwrap(), (200, "one".into()));
    server.wait_for("version 1 has finished its last request");
    // The log is read a line at a time: the line after the release
    // line may not be in it yet, and the one wanted is waited for.
    server.wait_for("version 1: ");
    server.wait_for("fired start on two");
    let log = server.log();
    assert_eq!(
        after_release(&log, 1).as_deref(),
        Some("version 1: 2 timers that hadn't fired were dropped (reminder:17, reminder:18)"),
        "{log}"
    );
    // Version 2's `onStart` set its own, which ran once, on version 2.
    assert_eq!(
        server
            .lines("fired start on ")
            .iter()
            .map(|line| line.split(" after ").next().unwrap().to_string())
            .collect::<Vec<_>>(),
        ["fired start on one", "fired start on two"],
        "{log}"
    );

    // A version with nothing waiting logs no second line; one with a
    // single timer says it in the singular.
    server.get("/set?key=last&ms=60000");
    signal_and_release(&server, &project, "three", 2);
    server.wait_for("version 2: ");
    let log = server.log();
    assert_eq!(
        after_release(&log, 2).as_deref(),
        Some("version 2: 1 timer that hadn't fired was dropped (last)"),
        "{log}"
    );
    signal_and_release(&server, &project, "four", 3);
    // No second line is looked for in the whole log, once the server
    // has written everything.
    let log = server.stop();
    assert!(
        after_release(&log, 3).is_none_or(|next| !next.starts_with("version 3:")),
        "{log}"
    );
    assert!(!log.contains("fired reminder:"), "{log}");
}

/// The line after version `version`'s release line, if there is one.
fn after_release(log: &str, version: u64) -> Option<String> {
    let said = messages(log);
    let start = format!("version {version} has finished its last request");
    let released = said.iter().position(|m| m.starts_with(&start))?;
    said.get(released + 1).cloned()
}

/// Reloads with the app labelled `label`, and waits for version
/// `version` to be released.
fn signal_and_release(server: &Server, project: &Project, label: &str, version: u64) {
    // Version `version`'s `start` has run, so it isn't what's dropped.
    server.wait_for(&format!("fired start on {}", label_of(version)));
    project.write(&app(label));
    server.signal("HUP");
    server.wait_for(&format!("version {version} has finished its last request"));
}

fn label_of(version: u64) -> &'static str {
    ["one", "two", "three", "four"][version as usize - 1]
}

/// At shutdown nothing more runs: a timer due during the drain doesn't
/// fire, and the line says what was dropped.
#[test]
fn shutdown_runs_no_timer() {
    let project = Project::new("", &app("one"));
    let server = project.serve();
    server.wait_for("fired start ");
    server.get("/set?key=after&ms=500");
    let log = server.stop();
    std::thread::sleep(Duration::from_millis(600));
    assert!(!log.contains("fired after"), "{log}");
    let said = messages(&log);
    let down = said
        .iter()
        .position(|m| m == "shutting down")
        .unwrap_or_else(|| panic!("{log}"));
    assert_eq!(
        said[down + 1],
        "version 1: 1 timer that hadn't fired was dropped (after)",
        "{log}"
    );
}

/// A `Shared` value set in one request is what the next request reads
/// on every worker: four requests held at once, one per worker, first
/// read the initial value (so every worker keeps a copy of it), then
/// after a `set` four more read the new one, each on its own worker. The
/// nearest wrong answer is a worker still holding its old copy.
#[test]
fn a_shared_value_set_in_one_request_is_read_on_every_worker() {
    let project = Project::new("workers = 4\n", &app("one"));
    let server = project.serve();
    let read_on_four = || {
        let reads: Vec<_> = (0..4)
            .map(|_| {
                let socket = server.socket.clone();
                std::thread::spawn(move || get(&socket, "/note?hold=400"))
            })
            .collect();
        reads
            .into_iter()
            .map(|read| read.join().unwrap().1)
            .collect::<Vec<_>>()
    };
    assert_eq!(read_on_four(), ["initial"; 4]);
    assert_eq!(server.get("/note?to=changed"), (200, "noted".into()));
    assert_eq!(read_on_four(), ["changed"; 4]);
    server.stop();
}

/// What an `onStart` registers takes effect only when it returns `ok`:
/// a reload whose `onStart` sets its timer and then fails leaves nothing
/// behind, so only the serving version's timers run.
#[test]
fn a_failed_on_start_leaves_no_timer_behind() {
    let project = Project::new("", &app("one"));
    let server = project.serve();
    server.wait_for("fired start on one");
    project.write(&app("failing"));
    server.signal("HUP");
    server.wait_for("reload failed, so version 1 keeps serving: ");
    server.get("/set?key=after&ms=500");
    server.wait_for("fired after on one");
    let log = server.stop();
    assert!(!log.contains("fired start on failing"), "{log}");
    assert_eq!(
        messages(&log)
            .iter()
            .filter(|m| m.starts_with("fired start"))
            .count(),
        1,
        "{log}"
    );
}

/// A reload starts the new version's `Shared` values from `initial`,
/// not from the old version's last value, and its `onStart` fills its
/// own.
#[test]
fn a_reload_starts_shared_values_from_initial() {
    let project = Project::new("", &app("one"));
    let server = project.serve();
    assert_eq!(server.get("/started"), (200, "one".into()));
    server.get("/note?to=changed");
    assert_eq!(server.get("/note"), (200, "changed".into()));
    project.write(&app("two"));
    server.signal("HUP");
    server.wait_for("version 1 has finished its last request");
    assert_eq!(server.get("/note"), (200, "initial".into()));
    assert_eq!(server.get("/started"), (200, "two".into()));
    server.stop();
}

/// `timers.maximum` is read as the server starts: a reload that changes
/// it is refused, naming it, and the old version goes on.
#[test]
fn a_reload_that_changes_the_timer_maximum_is_refused() {
    let project = Project::new("", &app("one"));
    let server = project.serve();
    project.configure("[profiles.production.timers]\nmaximum = 5\n");
    server.signal("HUP");
    let refused = server.wait_for("reload refused");
    assert!(
        refused.starts_with("reload refused, so version 1 keeps serving: "),
        "{refused}"
    );
    // The setting is named on a line of the entry's own, which may
    // arrive after the first.
    let named = server.wait_for("  timers.maximum: ");
    assert_eq!(named.trim(), "timers.maximum: 100000 → 5");
    assert_eq!(server.get("/"), (200, "one".into()));
    server.stop();
}

/// A POST of a JSON `body` to the server on `socket`, answered: the
/// status.
fn post_json(socket: &Path, target: &str, body: &str) -> u16 {
    let mut stream = UnixStream::connect(socket).unwrap();
    write!(
        stream,
        "POST {target} HTTP/1.1\r\nHost: test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response[9..12].parse().unwrap()
}

/// `guides/reminders`'s worked example of a timer made from a request,
/// `examples/reminders`, across a restart: a reminder due already is
/// sent once, as soon as it's added; one due after the server stops
/// isn't lost with the timers, since its row is the truth, and the next
/// process's `onStart` sweeps and sends it; neither is sent twice. The
/// shutdown line names the one timer the program keeps.
#[test]
fn the_reminders_example_sends_what_was_written_before_a_restart() {
    let example =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/reminders/src/index.sk8");
    let project = Project::new(
        "[files]\nwrite = ['reminders.sqlite']\n",
        &std::fs::read_to_string(example).unwrap(),
    );
    let server = project.serve();
    let at = |from_now: jiff::SignedDuration| {
        jiff::Timestamp::now()
            .checked_add(from_now)
            .unwrap()
            .to_string()
    };
    let later = at(jiff::SignedDuration::from_millis(1500));
    assert_eq!(
        post_json(
            &server.socket,
            "/reminders",
            &format!(r#"{{"message": "after the restart", "due": "{later}"}}"#)
        ),
        201
    );
    let now = at(jiff::SignedDuration::from_secs(-1));
    post_json(
        &server.socket,
        "/reminders",
        &format!(r#"{{"message": "at once", "due": "{now}"}}"#),
    );
    server.wait_for("reminder: at once");
    let first = server.stop();
    assert!(
        messages(&first)
            .contains(&"version 1: 1 timer that hadn't fired was dropped (sweep)".to_string()),
        "{first}"
    );
    // Past its time while nothing runs.
    std::thread::sleep(Duration::from_millis(1600));
    let server = project.serve();
    server.wait_for("reminder: after the restart");
    std::thread::sleep(Duration::from_millis(200));
    let second = server.stop();
    let sent = |log: &str| -> Vec<String> {
        messages(log)
            .into_iter()
            .filter(|m| m.starts_with("reminder: "))
            .map(|m| m.split(" (src/").next().unwrap().to_string())
            .collect()
    };
    assert_eq!(sent(&first), ["reminder: at once"], "{first}");
    assert_eq!(sent(&second), ["reminder: after the restart"], "{second}");
}

/// A rate limiter's counts in a real server (decisions: *Rate limits and
/// blocked addresses*): kept once for the process, so requests on four
/// workers at once share one count, and a reload, which makes the
/// limiter again, keeps it. Each request holds its worker a moment after
/// counting, so the eight are spread over the workers. The rules
/// themselves, under a test's clock, are `corpus/features/rate_limits`.
// describes: "@skate.ratelimit.sk8"
#[test]
fn a_rate_limit_is_counted_once_across_workers_and_a_reload() {
    let index = "import @skate.http [Application, Request, Response];
import @skate.ratelimit [RateLimiter];
import @skate.timestamp [Duration, Timestamp];

constant searches = RateLimiter.create('search', 3, Duration.fromMinutes(1));

constant pause = (span: Duration): void => {
    constant until = Timestamp.now() + span;
    while (Timestamp.now() < until) {}
};

constant counted = (response: Response): Result<Response, Error> => {
    try searches.count('one client');
    pause(Duration.fromMilliseconds(200));
    return ok(response.setText('counted'));
};

constant respond = (request: Request, response: Response, context: {}): Response =>
    counted(response).catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond, context = {});
";
    let project = Project::new("workers = 4\n", index);
    let server = project.serve();
    let socket = server.socket.clone();
    let asked: Vec<_> = (0..8)
        .map(|_| {
            let socket = socket.clone();
            std::thread::spawn(move || get(&socket, "/").0)
        })
        .collect();
    let mut statuses: Vec<u16> = asked.into_iter().map(|t| t.join().unwrap()).collect();
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 200, 200, 429, 429, 429, 429, 429]);
    server.signal("HUP");
    server.wait_for("reloaded: version 2 ");
    assert_eq!(server.get("/").0, 429);
    server.stop();
}
