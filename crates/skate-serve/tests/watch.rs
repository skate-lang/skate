//! Watching a project under the development profile, the real program
//! against a project in a temporary directory, in the foreground and
//! with `-d` (decisions: *Serving: startup & reload*, its watch mode;
//! `tools/serve#development`). Reloading itself, by
//! signal, is in `reload.rs`. Every test holds a [`Cleanup`] before it
//! starts a server, which kills whatever is still running from the
//! project's directory when the test ends, however it ends.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod client;

use client::{address, socket_in};

/// Answers `/site.css` with the embedded `assets/site.css`, and every
/// other path with `answer`, an expression; `imports` go at the top.
fn make_index(imports: &str, answer: &str) -> String {
    make_embedding("assets/site.css", imports, answer)
}

/// [`make_index`], answering `/site.css` with the file at `css` instead.
fn make_embedding(css: &str, imports: &str, answer: &str) -> String {
    format!(
        "import @skate.embed [embedFile];
import @skate.http [Application, Request, Response, Routes];
{imports}
constant files = Routes.create(type {{}}).addFile('/site.css', embedFile('{css}')).finish();

constant respond = (request: Request, response: Response, context: {{}}): Response => {{
    if (request.url.path == '/site.css') {{
        return files.dispatch(request, response, {{}}).catch((error) => ok(response.answer(error)));
    }}
    return response.setText({answer});
}};

export constant app = Application.create(onRequest = respond, context = {{}});
"
    )
}

/// The stylesheet the project starts with, and its `ETag`: `shasum -a
/// 256`, its first 32 hex digits.
const STYLE: &str = "body { margin: 0; }\n";
const STYLE_TAG: &str = "\"eac0e790573fb6424e6008c9f3a1bdf2\"";

/// How a test's server runs.
#[derive(Clone, Copy, Debug)]
enum Mode {
    Foreground,
    Background,
}

/// A project in a new temporary directory, listening on a Unix socket
/// there, with `skate.toml`, `src/index.sk8` and `assets/site.css`.
struct Project {
    dir: tempfile::TempDir,
    socket: PathBuf,
}

impl Project {
    fn new() -> Project {
        let dir = tempfile::tempdir().unwrap();
        let project = Project {
            socket: socket_in(dir.path()),
            dir,
        };
        std::fs::create_dir_all(project.file("src")).unwrap();
        std::fs::create_dir_all(project.file("assets")).unwrap();
        project.configure("development", "workers = 2\n");
        project.write("src/index.sk8", &make_index("", "'one'"));
        project.write("assets/site.css", STYLE);
        project
    }

    /// Writes `skate.toml` again: `profile`'s server on the socket, with
    /// `server` after the address, and its `[daemon]` files.
    fn configure(&self, profile: &str, server: &str) {
        self.write(
            "skate.toml",
            &format!(
                "[project]\nskate = '{}'\n\n[http]\nhosts = ['test', 't', 'app.example.com', '127.0.0.1']\n\n[profiles.{profile}.server]\naddress = '{}'\n{server}\n[profiles.{profile}.daemon]\npidFile = 'app.pid'\nlogFile = 'app.log'\n",
                skate_config::read_current_minor(),
                address(&self.socket)
            ),
        );
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.file(name), text).unwrap();
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// `skate serve --profile <profile>` for the project, once it's
    /// listening.
    fn serve(&self, mode: Mode, profile: &str) -> Server {
        self.serve_target(mode, profile, self.path())
    }

    /// [`serve`](Project::serve) for `target`, the project or a `.sk8r`.
    fn serve_target(&self, mode: Mode, profile: &str, target: &Path) -> Server {
        let mut command = Command::new(env!("CARGO_BIN_EXE_skate-serve"));
        command.args(["--profile", profile]);
        if let Mode::Background = mode {
            command.arg("-d");
        }
        let mut child = command
            .arg(target)
            .current_dir(std::env::temp_dir())
            // Not the harness's own: a server that outlived its test
            // would hold it open.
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
        let mut server = Server {
            mode,
            child,
            log,
            reader: Some(reader),
            log_file: self.file("app.log"),
        };
        if let Mode::Background = mode {
            // It returns once the server is serving.
            let exit = server.child.wait().unwrap();
            assert!(exit.success(), "{}", server.terminal());
        }
        server.wait_for("listening on ", 1);
        server
    }

    /// A GET, answered: the status, the head and the body.
    fn get(&self, target: &str, accept: Option<&str>) -> Answer {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        let accept = accept
            .map(|accept| format!("Accept: {accept}\r\n"))
            .unwrap_or_default();
        write!(
            stream,
            "GET {target} HTTP/1.1\r\nHost: test\r\n{accept}Connection: close\r\n\r\n"
        )
        .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        Answer {
            status: response[9..12].parse().unwrap(),
            head: head.to_lowercase(),
            body: body.to_string(),
        }
    }

    /// The body of a GET of `/`.
    fn text(&self) -> String {
        let answer = self.get("/", None);
        assert_eq!(answer.status, 200, "{}", answer.body);
        answer.body
    }
}

struct Answer {
    status: u16,
    /// Lower-cased.
    head: String,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.head
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{name}: ")))
    }
}

/// A server, its log read as it's written: standard error in the
/// foreground, `app.log` in the background.
struct Server {
    mode: Mode,
    child: Child,
    log: Arc<Mutex<String>>,
    reader: Option<std::thread::JoinHandle<()>>,
    log_file: PathBuf,
}

impl Server {
    /// What the command wrote to the terminal.
    fn terminal(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    fn log(&self) -> String {
        match self.mode {
            Mode::Foreground => self.terminal(),
            Mode::Background => std::fs::read_to_string(&self.log_file).unwrap_or_default(),
        }
    }

    /// The log's messages that start with `start`.
    fn lines(&self, start: &str) -> Vec<String> {
        read_messages(&self.log())
            .into_iter()
            .filter(|message| message.starts_with(start))
            .collect()
    }

    /// Waits until `count` log lines start with `start`; the last.
    fn wait_for(&self, start: &str, count: usize) -> String {
        let started = Instant::now();
        loop {
            let found = self.lines(start);
            if found.len() >= count {
                return found[count - 1].clone();
            }
            assert!(
                started.elapsed() < WAIT,
                "timed out waiting for line {count} starting {start:?}:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Waits for a log line after the first `skip` that start with
    /// `start` and is `wanted`; that line. A count of lines alone can't
    /// tell which rebuild a line is from: one still to be logged when
    /// the lines were counted is taken for the next.
    fn wait_for_after(&self, start: &str, skip: usize, wanted: impl Fn(&str) -> bool) -> String {
        let started = Instant::now();
        loop {
            if let Some(line) = self
                .lines(start)
                .into_iter()
                .skip(skip)
                .find(|line| wanted(line))
            {
                return line;
            }
            assert!(
                started.elapsed() < WAIT,
                "timed out waiting for a line after {skip} starting {start:?}:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The process serving: the child in the foreground, the one the pid
    /// file names in the background.
    fn pid(&self, project: &Project) -> u32 {
        match self.mode {
            Mode::Foreground => self.child.id(),
            Mode::Background => std::fs::read_to_string(project.file("app.pid"))
                .unwrap()
                .trim()
                .parse()
                .unwrap(),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

/// Each line's message: everything from column 47, after the time, the
/// level and the reference, which have fixed widths.
fn read_messages(log: &str) -> Vec<String> {
    log.lines()
        .map(|line| line.get(46..).unwrap_or_default().to_string())
        .collect()
}

/// Kills every process started from the project's directory when it's
/// dropped. The directory is unique, and every `skate serve` here is
/// given it, so it's on the command line of each server and of nothing
/// else.
struct Cleanup(PathBuf);

impl Cleanup {
    fn of(project: &Project) -> Cleanup {
        Cleanup(project.path().to_path_buf())
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = Command::new("pkill")
            .args(["-KILL", "-f", &self.0.display().to_string()])
            .status();
    }
}

/// How long to wait for what a server does: a rebuild compiles the
/// project, which a debug build takes its time over.
const WAIT: Duration = Duration::from_secs(20);

/// Longer than the watcher waits for quiet and a debug build takes to
/// rebuild this project: what a rebuild that should not happen would
/// have needed. Only where nothing can rebuild to show that nothing
/// did: elsewhere, [`assert_rebuilt_for`] after a change that rebuilds.
const QUIET: Duration = Duration::from_millis(2500);

/// Asserts that `line`, the rebuild after a change that must rebuild,
/// is for that change alone, `file`, and serves `version`.
///
/// This is how a test shows that an earlier change rebuilt nothing,
/// without waiting for a rebuild that never comes: the watcher names
/// every file whose contents differ from what the last build read, so
/// a rebuild the earlier change made by mistake either comes first, and
/// this one serves a later version, or comes with this one, and this
/// line names that file too.
fn assert_rebuilt_for(line: &str, file: &str, version: u32) {
    assert!(
        line.contains(&format!(
            "ms after {file} changed: version {version} (code "
        )),
        "expected the rebuild after {file} alone changed to serve version {version}: {line}"
    );
}

/// The development profile watches `skate.toml`, the `.sk8` file and
/// the embedded stylesheet, and says so as it starts; editing the
/// handler changes the next response, a new file imported is picked up
/// and then watched itself, and an edited embedded file is served with
/// its new bytes and `ETag`. Each change logs one line, naming the file.
fn edits_take_effect(mode: Mode) {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    let server = project.serve(mode, "development");
    assert_eq!(
        server.lines("watching "),
        ["watching 3 files for changes"],
        "{mode:?}"
    );
    assert_eq!(project.text(), "one");
    let css = project.get("/site.css", None);
    assert_eq!(css.body, STYLE);
    assert_eq!(css.header("etag"), Some(STYLE_TAG));

    project.write("src/index.sk8", &make_index("", "'two'"));
    let line = server.wait_for("reloaded in ", 1);
    assert!(
        line.contains("ms after src/index.sk8 changed: version 2 (code "),
        "{line}"
    );
    assert_eq!(project.text(), "two");

    // A new file, and the entrypoint importing it.
    project.write("src/words.sk8", "export constant word = 'three';\n");
    project.write(
        "src/index.sk8",
        &make_index("import words [word];\n", "word"),
    );
    server.wait_for("reloaded in ", 2);
    // The two saves may be one rebuild or two; the last serves both.
    wait_until("the new import", || project.get("/", None).body == "three");
    // Each edit below waits for the line naming the file it saved, and
    // for what it serves: a line still to come from the rebuild before
    // may be logged after the count, so the next line isn't
    // necessarily this edit's.
    let before = server.lines("reloaded in ").len();
    project.write("src/words.sk8", "export constant word = 'four';\n");
    server.wait_for_after("reloaded in ", before, |line| {
        line.contains("after src/words.sk8 changed")
    });
    wait_until("the edited import", || {
        project.get("/", None).body == "four"
    });

    let before = server.lines("reloaded in ").len();
    project.write("assets/site.css", "body { margin: 1px; }\n");
    server.wait_for_after("reloaded in ", before, |line| {
        line.contains("after assets/site.css changed")
    });
    wait_until("the edited stylesheet", || {
        project.get("/site.css", None).body == "body { margin: 1px; }\n"
    });
    let css = project.get("/site.css", None);
    assert_eq!(css.body, "body { margin: 1px; }\n");
    assert_eq!(
        css.header("etag"),
        Some("\"8e696151015be7a24c1cd94888381092\"")
    );
    // No `version … has finished its last request` after each save.
    assert_eq!(server.lines("version "), Vec::<String>::new());
}

#[test]
fn edits_take_effect_in_the_foreground() {
    edits_take_effect(Mode::Foreground);
}

#[test]
fn edits_take_effect_in_the_background() {
    edits_take_effect(Mode::Background);
}

/// A save that breaks the build has every route answered with the
/// errors: a page for a browser showing the diagnostic and where it is,
/// JSON for anything else in `skate check`'s shape; saving a fix
/// serves again.
fn a_failing_build_is_shown_until_fixed(mode: Mode) {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    let server = project.serve(mode, "development");
    assert_eq!(project.text(), "one");

    // Line 3 of the file.
    project.write(
        "src/index.sk8",
        &make_index("constant count: integer = 'many';\n", "'two'"),
    );
    let line = server.wait_for("rebuild failed after ", 1);
    assert_eq!(
        line,
        "rebuild failed after src/index.sk8 changed, so every request gets the error page until a save fixes it: the project has errors"
    );
    for target in ["/", "/elsewhere", "/site.css"] {
        let page = project.get(target, Some("text/html,application/xhtml+xml"));
        assert_eq!(page.status, 500, "{target}");
        assert_eq!(
            page.header("content-type"),
            Some("text/html; charset=utf-8")
        );
        assert!(
            page.body.contains("<h1>The latest build failed</h1>"),
            "{}",
            page.body
        );
        // As `skate check` shows it, the source escaped.
        for shown in [
            "<pre><code>error[E0304]: expected `integer`, found `string`\n",
            "src/index.sk8:3:27\n",
            "3 │ constant count: integer = &#39;many&#39;;\n",
        ] {
            assert!(page.body.contains(shown), "{shown}: {}", page.body);
        }
        assert!(
            page.body
                .contains(&format!("<p class=\"request\">GET {target}</p>")),
            "{}",
            page.body
        );

        let json = project.get(target, None);
        assert_eq!(json.status, 500);
        assert_eq!(json.header("content-type"), Some("application/json"));
        let body: serde_json::Value = serde_json::from_str(&json.body).unwrap();
        assert_eq!(body["error"], "The latest build failed");
        assert_eq!(body["problem"], "the project has errors");
        assert_eq!(body["request"], format!("GET {target}"));
        assert_eq!(body["schemaVersion"], 1);
        let diagnostic = &body["diagnostics"][0];
        assert_eq!(diagnostic["level"], "error");
        assert_eq!(diagnostic["code"], "E0304");
        assert_eq!(diagnostic["message"], "expected `integer`, found `string`");
        let span = &diagnostic["labels"][0]["span"];
        assert_eq!(span["file"], "src/index.sk8");
        assert_eq!(
            (&span["startLine"], &span["startColumn"]),
            (&3.into(), &27.into())
        );
    }

    project.write("src/index.sk8", &make_index("", "'fixed'"));
    server.wait_for("reloaded in ", 1);
    assert_eq!(project.text(), "fixed");
    assert_eq!(project.get("/site.css", None).body, STYLE);
}

#[test]
fn a_failing_build_is_shown_until_fixed_in_the_foreground() {
    a_failing_build_is_shown_until_fixed(Mode::Foreground);
}

#[test]
fn a_failing_build_is_shown_until_fixed_in_the_background() {
    a_failing_build_is_shown_until_fixed(Mode::Background);
}

/// A build the checker passes whose top-level value stops shows what
/// stopped it and where, in the page and the JSON.
#[test]
fn a_top_level_value_that_stops_shows_its_trace() {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    let server = project.serve(Mode::Foreground, "development");
    assert_eq!(project.text(), "one");

    project.write(
        "src/index.sk8",
        &make_index(
            "constant lost: string = panic('the answer is lost');\n",
            "lost",
        ),
    );
    let line = server.wait_for("rebuild failed after ", 1);
    assert!(
        line.starts_with("rebuild failed after src/index.sk8 changed, so every request gets the error page until a save fixes it: computing the top-level values stopped: "),
        "{line}"
    );
    let page = project.get("/", Some("text/html"));
    assert_eq!(page.status, 500);
    assert!(
        page.body.contains("<h1>The latest build failed</h1>"),
        "{}",
        page.body
    );
    assert!(page.body.contains("the answer is lost"), "{}", page.body);
    assert!(page.body.contains("src/index.sk8:3:"), "{}", page.body);
    let json: serde_json::Value = serde_json::from_str(&project.get("/", None).body).unwrap();
    assert_eq!(json["diagnostics"], serde_json::json!([]));
    let problem = json["problem"].as_str().unwrap();
    assert!(problem.contains("the answer is lost"), "{problem}");
    let detail = json["detail"].to_string();
    assert!(detail.contains("src/index.sk8:3:"), "{detail}");
}

/// Editors that save by writing a temporary file and renaming it over
/// the old one, or by deleting the file and writing it again, are seen
/// as saves.
#[test]
fn a_save_by_rename_or_by_delete_and_create_is_seen() {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    let server = project.serve(Mode::Foreground, "development");
    assert_eq!(project.text(), "one");

    project.write("src/.index.sk8.tmp", &make_index("", "'renamed'"));
    std::fs::rename(
        project.file("src/.index.sk8.tmp"),
        project.file("src/index.sk8"),
    )
    .unwrap();
    let line = server.wait_for("reloaded in ", 1);
    assert!(line.contains("after src/index.sk8 changed"), "{line}");
    assert_eq!(project.text(), "renamed");

    std::fs::remove_file(project.file("src/index.sk8")).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    project.write("src/index.sk8", &make_index("", "'recreated'"));
    server.wait_for("reloaded in ", 2);
    assert_eq!(project.text(), "recreated");
}

/// Saves closer together than the watcher waits for quiet make one
/// rebuild, of the last; a save that changes nothing makes none.
#[test]
fn a_burst_of_saves_makes_one_rebuild() {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    let server = project.serve(Mode::Foreground, "development");
    assert_eq!(project.text(), "one");

    for answer in ["'a'", "'b'", "'c'", "'d'", "'e'"] {
        project.write("src/index.sk8", &make_index("", answer));
        std::thread::sleep(Duration::from_millis(20));
    }
    let line = server.wait_for("reloaded in ", 1);
    assert_rebuilt_for(&line, "src/index.sk8", 2);
    assert_eq!(project.text(), "e");

    // The same bytes again, then a change to another file: the rebuild
    // is for that file alone, version 3. A second rebuild of the burst,
    // or one for the same bytes, would have been version 3, or named
    // `src/index.sk8` beside it.
    project.write("src/index.sk8", &make_index("", "'e'"));
    project.write("assets/site.css", "p { margin: 1px; }\n");
    let line = server.wait_for("reloaded in ", 2);
    assert_rebuilt_for(&line, "assets/site.css", 3);
    assert_eq!(project.get("/site.css", None).body, "p { margin: 1px; }\n");
}

/// A `.sk8` file nothing imports isn't part of the program: saving one,
/// even with a type error, rebuilds nothing, and the server goes on
/// answering. Once the entrypoint imports it, it's built and watched.
#[test]
fn a_file_nothing_imports_rebuilds_nothing() {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    let server = project.serve(Mode::Foreground, "development");
    assert_eq!(project.text(), "one");

    // Each save of the file is followed by a change that rebuilds, which
    // is then the only change its rebuild names (`assert_rebuilt_for`).
    project.write("src/unused.sk8", "export constant word: integer = 'two';\n");
    project.write("assets/site.css", "p { margin: 1px; }\n");
    let line = server.wait_for("reloaded in ", 1);
    assert_rebuilt_for(&line, "assets/site.css", 2);
    assert_eq!(server.lines("rebuild "), Vec::<String>::new());
    assert_eq!(project.text(), "one");

    project.write("src/unused.sk8", "export constant word = 'two';\n");
    project.write("assets/site.css", "p { margin: 2px; }\n");
    let line = server.wait_for("reloaded in ", 2);
    assert_rebuilt_for(&line, "assets/site.css", 3);
    project.write(
        "src/index.sk8",
        &make_index("import unused [word];\n", "word"),
    );
    server.wait_for("reloaded in ", 3);
    assert_eq!(project.text(), "two");
}

/// A file written over and over beside `skate.toml` that the program
/// doesn't read (a server in the background's log, a database) doesn't
/// put a rebuild off.
#[test]
fn writes_to_other_files_do_not_put_a_rebuild_off() {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    let server = project.serve(Mode::Foreground, "development");
    assert_eq!(project.text(), "one");

    let stop = Arc::new(AtomicBool::new(false));
    let writing = Arc::clone(&stop);
    let notes = project.file("notes.txt");
    let writer = std::thread::spawn(move || {
        let mut count = 0;
        while !writing.load(Ordering::SeqCst) {
            count += 1;
            std::fs::write(&notes, format!("{count}\n")).unwrap();
            std::thread::sleep(Duration::from_millis(30));
        }
    });
    project.write("src/index.sk8", &make_index("", "'two'"));
    let waited = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        server.wait_for("reloaded in ", 1);
    }));
    stop.store(true, Ordering::SeqCst);
    writer.join().unwrap();
    waited.unwrap();
    assert_eq!(project.text(), "two");
}

/// A `skate.toml` that changes a setting read only as the server starts
/// has every request answered with a page saying to restart, naming the
/// setting; changing it back serves again.
#[test]
fn a_setting_that_needs_a_restart_says_so() {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    let server = project.serve(Mode::Foreground, "development");
    assert_eq!(project.text(), "one");

    project.configure("development", "workers = 3\n");
    let line = server.wait_for("rebuild refused after ", 1);
    assert!(
        line.starts_with("rebuild refused after skate.toml changed, so every request gets the error page until a save fixes it: "),
        "{line}"
    );
    let page = project.get("/", Some("text/html"));
    assert_eq!(page.status, 500);
    assert!(
        page.body.contains("<h1>Restart the server</h1>"),
        "{}",
        page.body
    );
    assert!(
        page.body
            .contains("<li><code>server.workers: 2 → 3</code></li>"),
        "{}",
        page.body
    );
    let json: serde_json::Value = serde_json::from_str(&project.get("/", None).body).unwrap();
    assert_eq!(json["error"], "Restart the server");
    assert_eq!(
        json["restart"],
        serde_json::json!(["server.workers: 2 → 3"])
    );

    project.configure("development", "workers = 2\n");
    server.wait_for("reloaded in ", 1);
    assert_eq!(project.text(), "one");
}

/// The production profile never watches: an edit leaves the response
/// as it was, until a SIGHUP reloads it, which shows the edit would
/// have been picked up.
#[test]
fn production_never_watches() {
    let project = Project::new();
    project.configure("production", "");
    let _cleanup = Cleanup::of(&project);
    let server = project.serve(Mode::Foreground, "production");
    assert_eq!(server.lines("watching "), Vec::<String>::new());
    assert_eq!(project.text(), "one");

    project.write("src/index.sk8", &make_index("", "'two'"));
    std::thread::sleep(QUIET);
    assert_eq!(project.text(), "one");
    assert_eq!(server.lines("reloaded"), Vec::<String>::new());

    let status = Command::new("kill")
        .args(["-HUP", &server.pid(&project).to_string()])
        .status()
        .unwrap();
    assert!(status.success());
    server.wait_for("reloaded: version 2 ", 1);
    assert_eq!(project.text(), "two");
}

/// The files watched follow the program: a file newly embedded is
/// watched from the build that embeds it, and one no longer embedded
/// isn't, while a `.sk8` file is part of the program as soon as it's
/// saved.
#[test]
fn the_files_watched_follow_the_program() {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    let server = project.serve(Mode::Foreground, "development");
    assert_eq!(project.text(), "one");

    // A file nothing embeds yet: the rebuild after the entrypoint's edit
    // names the entrypoint alone (`assert_rebuilt_for`).
    project.write("assets/other.css", "p { margin: 0; }\n");
    project.write(
        "src/index.sk8",
        &make_embedding("assets/other.css", "", "'two'"),
    );
    let line = server.wait_for("reloaded in ", 1);
    assert_rebuilt_for(&line, "src/index.sk8", 2);
    assert_eq!(project.get("/site.css", None).body, "p { margin: 0; }\n");

    project.write("assets/other.css", "p { margin: 2px; }\n");
    let line = server.wait_for("reloaded in ", 2);
    assert!(line.contains("after assets/other.css changed"), "{line}");
    assert_eq!(project.get("/site.css", None).body, "p { margin: 2px; }\n");

    // No longer embedded, so not watched.
    project.write("assets/site.css", "body { margin: 3px; }\n");
    project.write("assets/other.css", "p { margin: 4px; }\n");
    let line = server.wait_for("reloaded in ", 3);
    assert_rebuilt_for(&line, "assets/other.css", 4);
}

/// An embedded pattern is watched, not the file it last matched, as a
/// frontend build replaces `app.111aaa.css` with `app.222bbb.css`: the
/// new file beside the old makes the pattern match twice, which the
/// error page shows (E0767); removing the old one serves the new, and
/// the new one is watched from then on.
#[test]
fn a_new_hashed_file_in_place_of_the_old_is_picked_up() {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    std::fs::remove_file(project.file("assets/site.css")).unwrap();
    project.write("assets/app.111aaa.css", "a { color: red; }\n");
    project.write(
        "src/index.sk8",
        &make_embedding("assets/app.*.css", "", "'one'"),
    );
    let server = project.serve(Mode::Foreground, "development");
    assert_eq!(project.get("/site.css", None).body, "a { color: red; }\n");

    project.write("assets/app.222bbb.css", "b { color: blue; }\n");
    let line = server.wait_for("rebuild failed after ", 1);
    assert!(line.contains("assets/app.222bbb.css changed"), "{line}");
    let json = project.get("/site.css", None);
    assert_eq!(json.status, 500);
    let body: serde_json::Value = serde_json::from_str(&json.body).unwrap();
    assert_eq!(body["diagnostics"][0]["code"], "E0767", "{}", json.body);

    std::fs::remove_file(project.file("assets/app.111aaa.css")).unwrap();
    let line = server.wait_for("reloaded in ", 1);
    assert!(line.contains("assets/app.111aaa.css changed"), "{line}");
    assert_eq!(project.get("/site.css", None).body, "b { color: blue; }\n");

    project.write("assets/app.222bbb.css", "b { color: green; }\n");
    let line = server.wait_for("reloaded in ", 2);
    assert!(line.contains("assets/app.222bbb.css changed"), "{line}");
    assert_eq!(project.get("/site.css", None).body, "b { color: green; }\n");
    // A file the pattern doesn't match changes nothing: the rebuild
    // after the next change to the one it does names that one alone.
    project.write("assets/app.css", "c {}\n");
    project.write("assets/app.222bbb.css", "b { color: purple; }\n");
    let line = server.wait_for("reloaded in ", 3);
    assert_rebuilt_for(&line, "assets/app.222bbb.css", 4);
}

/// A message catalog added beside the others is picked up with no
/// restart: `addMessages('i18n/site')` is watched as the pattern
/// `i18n/site.*.mf2`. Before it, French is answered in English, the
/// default; after it, in French.
#[test]
fn a_new_message_catalog_is_picked_up() {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    std::fs::create_dir_all(project.file("i18n")).unwrap();
    project.write("i18n/site.en.mf2", "@locale en\n---\n\ntitle = Guestbook\n");
    let translator = "import @skate.i18n [Translator];\n\nconstant translator = Translator.create('en', ['en']).addMessages('i18n/site');\n";
    let answer = "`{translator.matchLocale(header = 'fr').locale} {translator.matchLocale(header = 'fr').title}`";
    project.write("src/index.sk8", &make_index(translator, answer));
    let server = project.serve(Mode::Foreground, "development");
    assert_eq!(project.text(), "en Guestbook");

    project.write(
        "i18n/site.fr.mf2",
        "@locale fr\n---\n\ntitle = Livre d’or\n",
    );
    let line = server.wait_for("reloaded in ", 1);
    assert!(line.contains("i18n/site.fr.mf2 changed"), "{line}");
    assert_eq!(project.text(), "fr Livre d’or");
}

/// A pattern with `**` is watched with every folder below the one
/// before it: a file it matches added two new folders down, a file
/// edited and one removed each rebuild. A name starting with `.`, a file
/// it doesn't match and a file beside the folder change nothing: the
/// rebuild after the next change names that change alone.
#[test]
fn a_double_star_pattern_is_watched_with_the_folders_below_it() {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    std::fs::create_dir_all(project.file("pages/a")).unwrap();
    project.write("pages/b.txt", "bb\n");
    project.write("pages/a/one.txt", "1\n");
    let pattern =
        "import @skate.embed [embedFiles];\n\nconstant pages = embedFiles('pages/**/*.txt');\n";
    let answer = "pages.map((file) => `{file.path}:{file.contents.length}`).join(' ')";
    project.write("src/index.sk8", &make_index(pattern, answer));
    let server = project.serve(Mode::Foreground, "development");
    assert_eq!(project.text(), "pages/a/one.txt:2 pages/b.txt:3");

    std::fs::create_dir_all(project.file("pages/new/deeper")).unwrap();
    project.write("pages/new/deeper/two.txt", "two\n");
    let line = server.wait_for("reloaded in ", 1);
    assert!(line.contains("pages/new/deeper/two.txt changed"), "{line}");
    assert_eq!(
        project.text(),
        "pages/a/one.txt:2 pages/b.txt:3 pages/new/deeper/two.txt:4"
    );

    project.write("pages/b.txt", "bbbbb\n");
    let line = server.wait_for("reloaded in ", 2);
    assert!(line.contains("pages/b.txt changed"), "{line}");
    assert_eq!(
        project.text(),
        "pages/a/one.txt:2 pages/b.txt:6 pages/new/deeper/two.txt:4"
    );

    std::fs::remove_file(project.file("pages/a/one.txt")).unwrap();
    let line = server.wait_for("reloaded in ", 3);
    assert!(line.contains("pages/a/one.txt changed"), "{line}");
    assert_eq!(project.text(), "pages/b.txt:6 pages/new/deeper/two.txt:4");

    // Neither a `.`-name, nor a file the pattern doesn't match, nor one
    // beside the folder.
    project.write("pages/a/.notes.txt", "mine\n");
    project.write("pages/a/notes.md", "mine\n");
    project.write("pages-draft.txt", "draft\n");
    project.write("pages/b.txt", "b\n");
    let line = server.wait_for("reloaded in ", 4);
    assert_rebuilt_for(&line, "pages/b.txt", 5);
    assert_eq!(project.text(), "pages/b.txt:2 pages/new/deeper/two.txt:4");
}

/// A trailing `**`, every file below a folder, is watched with every
/// folder below it too: a file added in a new folder, once the folder
/// is there, rebuilds.
#[test]
fn a_trailing_double_star_is_watched_with_the_folders_below_it() {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    std::fs::create_dir_all(project.file("pages")).unwrap();
    project.write("pages/b.txt", "bb\n");
    let pattern = "import @skate.embed [embedFiles];\n\nconstant pages = embedFiles('pages/**');\n";
    let answer = "pages.map((file) => file.path).join(' ')";
    project.write("src/index.sk8", &make_index(pattern, answer));
    let server = project.serve(Mode::Foreground, "development");
    assert_eq!(project.text(), "pages/b.txt");

    // The folder first, and the file once the watcher has looked and
    // found nothing new: only a watch on the folder below sees it.
    std::fs::create_dir_all(project.file("pages/new")).unwrap();
    std::thread::sleep(Duration::from_millis(600));
    project.write("pages/new/two.md", "two\n");
    let line = server.wait_for("reloaded in ", 1);
    assert_rebuilt_for(&line, "pages/new/two.md", 2);
    assert_eq!(project.text(), "pages/b.txt pages/new/two.md");
}

/// A library read in place, through a path dependency, is edited beside
/// the project, so the files it embeds are watched as the project's own
/// are: from the library's folder, where its `embedFile` paths start.
/// An edit to a file it names, a file it names by a pattern edited and
/// a new file the pattern matches each rebuild.
#[test]
fn a_path_dependency_s_embedded_files_are_watched() {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    let skate = skate_config::read_current_minor();
    std::fs::create_dir_all(project.file("shared/parts")).unwrap();
    project.write(
        "shared/skate.toml",
        &format!(
            "[project]\nskate = '{skate}'\nsource = '.'\n\n[package]\nname = '@local.shared'\nversion = '0.0.0'\nexports = ['index']\n"
        ),
    );
    project.write(
        "shared/index.sk8",
        "import @skate.embed [embedFile, embedFiles];\n\nexport constant grammar = embedFile('grammar.js');\nexport constant parts = embedFiles('parts/*.txt');\n",
    );
    project.write("shared/grammar.js", "one");
    project.write("shared/parts/a.txt", "a");
    let config = std::fs::read_to_string(project.file("skate.toml")).unwrap();
    project.write(
        "skate.toml",
        &format!("{config}\n[dependencies]\n'@local.shared' = {{ path = 'shared' }}\n"),
    );
    skate_lock::Lock {
        packages: vec![],
        paths: vec![skate_lock::LockedPath {
            name: "@local.shared".into(),
            path: "shared".into(),
        }],
    }
    .write(project.path())
    .unwrap();
    let answer = "`{string(grammar.contents) ?? panic('text')} {parts.map((file) => string(file.contents) ?? panic('text')).join(',')}`";
    project.write(
        "src/index.sk8",
        &make_index("import @local.shared [grammar, parts];\n", answer),
    );
    let server = project.serve(Mode::Foreground, "development");
    assert_eq!(project.text(), "one a");

    project.write("shared/grammar.js", "two");
    let line = server.wait_for("reloaded in ", 1);
    assert_rebuilt_for(&line, "shared/grammar.js", 2);
    assert_eq!(project.text(), "two a");

    project.write("shared/parts/a.txt", "aa");
    let line = server.wait_for("reloaded in ", 2);
    assert_rebuilt_for(&line, "shared/parts/a.txt", 3);
    assert_eq!(project.text(), "two aa");

    project.write("shared/parts/b.txt", "b");
    let line = server.wait_for("reloaded in ", 3);
    assert_rebuilt_for(&line, "shared/parts/b.txt", 4);
    assert_eq!(project.text(), "two aa,b");
}

/// A `.sk8r` has no source to watch: under the development profile the
/// server says so, and serves what was built.
#[test]
fn a_built_program_is_not_watched() {
    let project = Project::new();
    let _cleanup = Cleanup::of(&project);
    let built = skate_semantics::Project::from_config(&project.file("skate.toml")).unwrap();
    let file = project.file("app.sk8r");
    std::fs::write(
        &file,
        skate_program::compile(&built)
            .unwrap()
            .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
            .unwrap(),
    )
    .unwrap();
    let server = project.serve_target(Mode::Foreground, "development", &file);
    assert_eq!(server.lines("watching "), Vec::<String>::new());
    assert_eq!(
        server.lines("not watching "),
        [format!(
            "not watching for changes: {} is built, with no source to watch. Serve the project's `skate.toml` to have changes picked up",
            file.display()
        )]
    );
    assert_eq!(project.text(), "one");
}

/// Waits up to [`WAIT`] for `done`.
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < WAIT, "timed out waiting: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
