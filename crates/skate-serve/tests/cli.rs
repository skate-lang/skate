//! `skate serve` as a program: it starts, serves concurrent requests on
//! TCP and on a Unix socket, stops on SIGTERM, and refuses to start when
//! the project or its settings have errors.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A project in `dir`. `config` is the rest of `skate.toml`, after the
/// `[project] skate` line every project has.
fn project(dir: &Path, config: &str, index: &str) {
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("skate.toml"), with_version(config)).unwrap();
    std::fs::write(dir.join("src/index.sk8"), index).unwrap();
}

/// The host names the tests' requests name, listed by every project
/// they serve (`[http] hosts`, without which production won't start).
const HOSTS: &str = "hosts = ['test', 't', '127.0.0.1']\n";

/// `config` with this Skate's version under `[project]`, adding the
/// heading when it has none, and [`HOSTS`] under `[http]` unless it
/// lists its own.
fn with_version(config: &str) -> String {
    let config = &if config.contains("hosts = ") {
        config.to_string()
    } else if let Some(at) = config.find("[http]\n") {
        let after = at + "[http]\n".len();
        format!("{}{HOSTS}{}", &config[..after], &config[after..])
    } else {
        format!("{config}\n[http]\n{HOSTS}")
    };
    if config.contains("skate = ") {
        return config.to_string();
    }
    match config.find("[project]\n") {
        Some(at) => {
            let after = at + "[project]\n".len();
            format!(
                "{}skate = '{}'\n{}",
                &config[..after],
                skate_config::read_current_minor(),
                &config[after..]
            )
        }
        None => format!(
            "[project]\nskate = '{}'\n\n{config}",
            skate_config::read_current_minor()
        ),
    }
}

/// Answers with the request's path.
const INDEX: &str = "import @skate.http [Application, Request, Response];

constant respond = (
    request: Request,
    response: Response,
    context: {},
): Response => response.setJson(string, request.url.path);

export constant app = Application.create(onRequest = respond, context = {});
";

struct Server {
    child: Child,
    /// What follows `listening on `: `http://…` or `unix:…`.
    address: String,
    log: Arc<Mutex<String>>,
    /// Reads the server's stderr into `log`, a line at a time, until the
    /// server exits.
    reader: Option<std::thread::JoinHandle<()>>,
}

/// How long to wait for a line the server writes: a debug build under a
/// full test run can be slow, and the deadline is only for what never
/// comes.
const WAIT: Duration = Duration::from_secs(20);

/// Starts `skate serve` on the project and waits until it listens.
fn start(dir: &Path) -> Server {
    start_with(dir, &[])
}

fn start_with(dir: &Path, flags: &[&str]) -> Server {
    start_from(dir, flags, &std::env::current_dir().unwrap())
}

/// [`start_with`], the server started in `cwd`, so a test can show it
/// doesn't matter where that is.
fn start_from(dir: &Path, flags: &[&str], cwd: &Path) -> Server {
    let mut child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .args(flags)
        .arg(dir)
        .current_dir(cwd)
        // Not the harness's own standard output. A server that outlives
        // its test inherits that pipe and holds it open, and then
        // `cargo test` looks hung long after it has finished. The
        // server logs to stderr, so nothing is lost by closing it.
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let log = Arc::new(Mutex::new(String::new()));
    // Owned by a `Server` from here on, because dropping a bare `Child`
    // doesn't kill it: a panic while waiting for the first line would
    // leave the server behind.
    let mut server = Server {
        child,
        address: String::new(),
        log: Arc::clone(&log),
        reader: None,
    };
    let mut address = None;
    for line in lines.by_ref() {
        let line = line.unwrap();
        log.lock().unwrap().push_str(&format!("{line}\n"));
        if let Some(rest) = message(&line).strip_prefix("listening on ") {
            address = Some(rest.split(' ').next().unwrap().to_string());
            break;
        }
    }
    server.address = address.unwrap_or_else(|| panic!("didn't start:\n{}", log.lock().unwrap()));
    let rest = Arc::clone(&log);
    server.reader = Some(std::thread::spawn(move || {
        for line in lines.map_while(Result::ok) {
            rest.lock().unwrap().push_str(&format!("{line}\n"));
        }
    }));
    server
}

/// A log line's message: everything from column 47, after the time, the
/// level and the reference, which have fixed widths.
fn message(line: &str) -> &str {
    line.get(46..).unwrap_or_default()
}

/// One log line, read by its columns.
#[derive(Debug, PartialEq)]
struct Line {
    level: String,
    reference: String,
    message: String,
}

/// Every line of the log, each checked against the format: an RFC 3339
/// time in UTC to the millisecond, the level padded to 7, the reference
/// (12 hex digits, or `-` outside a request) padded to 12.
fn lines(log: &str) -> Vec<Line> {
    log.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let time = &line[..24];
            assert!(
                time.as_bytes()[10] == b'T' && time.ends_with('Z') && time.as_bytes()[19] == b'.',
                "not a log line: {line:?}"
            );
            assert_eq!(&line[24..25], " ", "{line:?}");
            let level = line[25..32].trim_end().to_string();
            assert!(
                ["debug", "info", "warning", "error"].contains(&level.as_str()),
                "{line:?}"
            );
            let reference = line[33..45].trim_end().to_string();
            assert!(
                reference == "-"
                    || (reference.len() == 12 && reference.bytes().all(|b| b.is_ascii_hexdigit())),
                "{line:?}"
            );
            Line {
                level,
                reference,
                message: message(line).to_string(),
            }
        })
        .collect()
}

/// The lines of one request, in order.
fn request_lines(log: &str, reference: &str) -> Vec<Line> {
    lines(log)
        .into_iter()
        .filter(|line| line.reference == reference)
        .collect()
}

/// `GET /x 500 41ms: …` with the duration, which varies, taken out:
/// `GET /x 500 _ms: …`.
fn without_duration(message: &str) -> String {
    let Some((head, rest)) = message.split_once("ms") else {
        return message.to_string();
    };
    match head.rsplit_once(' ') {
        Some((before, digits))
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) =>
        {
            format!("{before} _ms{rest}")
        }
        _ => message.to_string(),
    }
}

impl Server {
    /// The log, once it holds each of `texts`. A request's own line is
    /// written as its run ends, after the response, and a thread copies
    /// each line from the server's stderr some time after that, so a
    /// test waits for what it reads; what must not be there is checked
    /// in the whole log `stop` gives.
    fn log_with(&self, texts: &[&str]) -> String {
        let started = Instant::now();
        loop {
            let log = self.log.lock().unwrap().clone();
            if texts.iter().all(|text| log.contains(text)) {
                return log;
            }
            assert!(
                started.elapsed() < WAIT,
                "timed out waiting for {texts:?} in the log:\n{log}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn get(&self, target: &str) -> (u16, String) {
        self.get_with(target, "")
    }

    /// A GET with extra header lines (each ending in `\r\n`).
    fn get_with(&self, target: &str, headers: &str) -> (u16, String) {
        self.request("GET", target, headers)
    }

    fn request(&self, method: &str, target: &str, headers: &str) -> (u16, String) {
        let response = self.exchange(method, target, headers);
        let status = response[9..12].parse().unwrap();
        let body = response.split_once("\r\n\r\n").unwrap().1.to_string();
        (status, body)
    }

    /// The whole response as it arrived: status line, headers and body.
    fn exchange(&self, method: &str, target: &str, headers: &str) -> String {
        let request = format!(
            "{method} {target} HTTP/1.1\r\nHost: test\r\n{headers}Connection: close\r\n\r\n"
        );
        let mut response = String::new();
        if let Some(address) = self.address.strip_prefix("http://") {
            let mut stream = std::net::TcpStream::connect(address).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            stream.read_to_string(&mut response).unwrap();
        } else {
            let path = self.address.strip_prefix("unix:").unwrap();
            let mut stream = std::os::unix::net::UnixStream::connect(path).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            stream.read_to_string(&mut response).unwrap();
        }
        response
    }

    /// Sends SIGTERM and waits for a clean exit; returns the whole log,
    /// once every line the server wrote has been read.
    fn stop(mut self) -> String {
        let status = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(status.success());
        let exit = self.child.wait().unwrap();
        if let Some(reader) = self.reader.take() {
            reader.join().unwrap();
        }
        let log = self.log.lock().unwrap().clone();
        assert!(exit.success(), "{log}");
        log
    }
}

/// A test that fails before `stop()` used to leave its server running:
/// a `Child` isn't killed when it's dropped, so this kills it. An
/// orphan holds a port and a temporary directory for as long as the
/// machine is up, and until `start_with` closed its standard output it
/// also held the pipe the run's output went through, which made a
/// finished `cargo test` look hung.
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn serves_concurrent_requests_on_tcp() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\nworkers = 4\n",
        INDEX,
    );
    let server = Arc::new(start(dir.path()));
    assert!(server.address.starts_with("http://127.0.0.1:"));
    let requests: Vec<_> = (0..16)
        .map(|i| {
            let server = Arc::clone(&server);
            std::thread::spawn(move || server.get(&format!("/page/{i}")))
        })
        .collect();
    for (i, request) in requests.into_iter().enumerate() {
        let (status, body) = request.join().unwrap();
        assert_eq!(status, 200);
        assert_eq!(body, format!("\"/page/{i}\""));
    }
    let server = Arc::into_inner(server).unwrap();
    let log = server.stop();
    assert!(
        log.contains("(4 workers, production; version 1, code "),
        "{log}"
    );
    assert!(
        log.contains("shutting down") && log.contains("stopped"),
        "{log}"
    );
}

#[test]
fn serves_on_a_unix_socket() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("app.sock");
    project(
        dir.path(),
        &format!(
            "[profiles.production.server]\naddress = 'unix:{}'\n",
            socket.display()
        ),
        INDEX,
    );
    let server = start(dir.path());
    assert_eq!(server.address, format!("unix:{}", socket.display()));
    assert_eq!(server.get("/").0, 200);
    server.stop();
    assert!(!socket.exists());
}

/// Runs `skate serve` with `flags`, expecting it to refuse to start;
/// returns stderr.
fn refused_with(flags: &[&str], config: &str, index: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path(), config, index);
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .args(flags)
        .arg(dir.path())
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("not starting"), "{stderr}");
    stderr
}

/// Runs `skate serve` expecting it to refuse to start; returns stderr.
fn refused(config: &str, index: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path(), config, index);
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg(dir.path())
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("not starting"), "{stderr}");
    stderr
}

#[test]
fn refuses_to_start_with_errors_in_the_code() {
    let stderr = refused(
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        "export constant count: integer = 'three';\n",
    );
    assert!(stderr.contains("error[E0304]"), "{stderr}");
}

/// The server compiles only what the entrypoint reaches: a type error in
/// a file nothing imports doesn't stop it (`skate check` reports it), and
/// a file reached through another file's import is served.
#[test]
fn a_file_nothing_imports_doesnt_stop_the_server() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        "import @skate.http [Application];\nimport lib.first [greeting];\n\nexport constant app = Application.create(\n    context = {},\n    onRequest = (request, response, context) => response.setJson(string, greeting),\n);\n",
    );
    std::fs::create_dir_all(dir.path().join("src/lib")).unwrap();
    std::fs::write(
        dir.path().join("src/lib/first.sk8"),
        "import lib.second [name];\n\nexport constant greeting = `hello, {name}`;\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("src/lib/second.sk8"),
        "export constant name = 'world';\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("src/unused.sk8"),
        "export constant count: integer = 'three';\n",
    )
    .unwrap();
    let server = start(dir.path());
    assert_eq!(server.get("/"), (200, "\"hello, world\"".to_string()));
    let log = server.stop();
    assert!(!log.contains("E0304"), "{log}");
}

/// With an `app` to serve: one that's missing is found first, before
/// any code runs.
#[test]
fn refuses_to_start_when_a_top_level_value_fails() {
    let stderr = refused(
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        &format!("export constant port: integer = panic('no port configured');\n{INDEX}"),
    );
    assert!(stderr.contains("no port configured"), "{stderr}");
    assert!(
        stderr.contains("computing the top-level constants stopped"),
        "{stderr}"
    );
}

#[test]
fn refuses_to_start_with_errors_in_the_settings() {
    let stderr = refused(
        "[profiles.production.server]\nadress = '127.0.0.1:0'\n",
        INDEX,
    );
    assert!(stderr.contains("error[E0701]"), "{stderr}");
    assert!(stderr.contains("did you mean `address`?"), "{stderr}");
}

const ROUTES: &str = "import @skate.http [Application, Request, Response];
import @skate.http.status [Status];
import @skate.html [html];

type User = { id: integer, name: string, balance: decimal };

constant respond = (request: Request, response: Response, context: {}): Response => {
    match (request.url.path) {
        '/' => {
            return response.setHtml(html`<h1>Hello {request.url.query.get('name') ?? 'you'}</h1>`);
        },
        '/user' => {
            return response.setJson(User, User({ id: 1, name: 'Ada', balance: 12.50 }));
        },
        '/created' => {
            return response.setStatus(201);
        },
        '/broken' => {
            panic('the handler broke');
        },
        else => {
            return response.setStatus(Status.notFound);
        },
    }
};

export constant app = Application.create(onRequest = respond, context = {});
";

#[test]
fn the_app_answers_each_request() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        ROUTES,
    );
    let server = start(dir.path());
    assert_eq!(
        server.get("/?name=%3Cb%3E+x"),
        (200, "<h1>Hello &lt;b&gt; x</h1>".to_string())
    );
    assert_eq!(
        server.get("/user"),
        (200, r#"{"id":1,"name":"Ada","balance":12.50}"#.to_string())
    );
    assert_eq!(server.get("/created"), (201, String::new()));
    assert_eq!(server.get("/missing"), (404, String::new()));
    // A method `Method` doesn't name never reaches `onRequest`.
    assert_eq!(
        server.request("TRACE", "/", ""),
        (501, "Not Implemented\n".to_string())
    );
    assert_eq!(server.request("QUERY", "/created", "").0, 201);

    // A panic: 500, and one entry says what it said, its trace on lines
    // of their own that carry the same prefix.
    assert_eq!(server.get("/broken").0, 500);
    let log = server.log_with(&["TRACE / 501 ", "  at respond (src/index.sk8:"]);
    let failed: Vec<Line> = lines(&log)
        .into_iter()
        .filter(|line| line.level == "error" && line.reference != "-")
        .collect();
    let messages: Vec<String> = failed
        .iter()
        .map(|l| without_duration(&l.message))
        .collect();
    // The 501 is an `error` too: every status of 500 or above is
    // written, even in production, where requests below 500 aren't.
    assert_eq!(messages[0], "TRACE / 501 _ms", "{log}");
    assert_eq!(
        messages[1], "GET /broken 500 _ms: the handler broke",
        "{log}"
    );
    assert!(
        messages[2].starts_with("  at respond (src/index.sk8:"),
        "{log}"
    );
    assert_eq!(failed[1].reference, failed[2].reference, "{log}");
    let log = server.stop();
    assert!(
        !lines(&log)
            .iter()
            .any(|l| l.message.starts_with("GET /user 200")),
        "production writes no entry for a request below 500:\n{log}"
    );
}

/// An entrypoint that exports no `app` has nothing to serve (E0727),
/// and the line to add is built from what it has: here, a function of
/// the request's shape (decisions: *Application value*).
#[test]
fn refuses_to_start_without_an_app_to_serve() {
    let stderr = refused(
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        "import @skate.http [Request, Response];

export constant respond = (request: Request, response: Response): Response =>
    response.setText('hello');
",
    );
    assert!(
        stderr.contains("error[E0727]: src/index.sk8 has nothing to serve"),
        "{stderr}"
    );
    assert!(
        stderr.contains("add `export constant app = Application.create(onRequest = respond);` to src/index.sk8, importing `Application` from `@skate.http`"),
        "{stderr}"
    );
    assert!(
        stderr.contains("not starting: there's nothing to serve"),
        "{stderr}"
    );
    // An `app` that isn't an `Application` is caught by the checker,
    // before the server looks at it: E0710 rather than a refusal at load.
    let stderr = refused(
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        "export constant app = (path: string): string => path;\n",
    );
    assert!(
        stderr.contains("error[E0710]: `app` has to be an `Application`"),
        "{stderr}"
    );
    assert!(
        stderr.contains("not starting: the project has errors"),
        "{stderr}"
    );
}

/// A library has no `app` by design, so the advice to add one would be
/// wrong: it says what the project is and what to run instead.
#[test]
fn refuses_to_serve_a_library_saying_what_it_is() {
    let stderr = refused(
        "[package]\nname = '@acme.billing'\nversion = '0.1.0'\nexports = ['index']\n",
        "export constant greeting = 'hello';\n",
    );
    assert!(
        stderr.contains("not starting: this project is a library, `@acme.billing`, so there's no `app` to serve. Run its tests with `skate test`; a web app uses it after `skate package add @acme.billing <git url>`\n"),
        "{stderr}"
    );
    assert!(!stderr.contains("E0727"), "{stderr}");
}

/// The server no longer calls `main`: one of the old shape is refused
/// before the server starts (E0725), with the line that serves it.
#[test]
fn refuses_an_old_main() {
    let stderr = refused(
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        "import @skate.http [Request, Response];

export constant main = (request: Request, response: Response): Response => response;
",
    );
    assert!(
        stderr.contains("error[E0725]: the server no longer calls `main`: it reads `app`"),
        "{stderr}"
    );
}

/// `onRequest` returns a `Response`, so a `Result` is refused before the
/// server starts rather than being answered with an automatic 500.
#[test]
fn refuses_an_on_request_that_returns_a_result() {
    let stderr = refused(
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        "import @skate.http [Application, Request, Response];
import @skate.errors [SimpleError];

constant respond = (
    request: Request,
    response: Response,
    context: {},
): Result<Response, SimpleError> => ok(response);

export constant app = Application.create(onRequest = respond, context = {});
",
    );
    assert!(stderr.contains("E0710"), "{stderr}");
    assert!(
        stderr.contains("an application's `onRequest` has to return a `Response`, not a `Result`"),
        "{stderr}"
    );
}

const ERRORS: &str = "import @skate.http [Application, Request, Response];
import @skate.http.status [Status];
import @skate.html [html];
import @skate.errors [SimpleError];

constant find = (id: string): Result<string, SimpleError> =>
    failure(SimpleError({ reason: `no user <{id}>` }));
constant load = (id: string): Result<string, SimpleError> => {
    constant user = try find(id);
    return ok(user);
};

constant respond = (request: Request, response: Response, context: {}): Response => {
    match (request.url.path) {
        '/panic' => {
            panic('the handler broke');
        },
        '/failure' => {
            constant user = load('7') ?? panic('no user to show');
            return response.setJson(string, user);
        },
        '/empty' => {
            return response.setStatus(204);
        },
        '/png' => {
            constant data = bytes.fromHex('89504e470d0a1a0a00ff') ?? panic('valid hex');
            return response.setBody(data, 'image/png');
        },
        '/read' => {
            constant user = request.decodeJson(Named) ?? return response.setStatus(415);
            return response.setText(user.name);
        },
        '/link' => {
            return response.setHtml(html`<a href=\"{request.url.query.get('to') ?? ''}\">go</a>`);
        },
        '/page' => {
            return response.setBody(bytes('<p>hi</p>'), 'Text/HTML; charset=utf-8');
        },
        else => {
            return response.setStatus(Status.notFound);
        },
    }
};

type Named = { name: string };

export constant app = Application.create(onRequest = respond, context = {});
";

/// The `(ref …)` in a response body: twelve hex digits.
fn reference(text: &str) -> &str {
    let start = text.find("(ref ").expect("a reference") + 5;
    let reference = &text[start..start + 12];
    assert_eq!(&text[start + 12..start + 13], ")", "{text}");
    reference
}

#[test]
fn production_errors_show_only_a_reference() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        ERRORS,
    );
    let server = start(dir.path());
    let (status, body) = server.get_with("/failure", "Accept: text/html\r\n");
    assert_eq!(status, 500);
    assert!(body.starts_with("Internal Server Error (ref "), "{body}");
    assert!(!body.contains("no user"), "{body}");
    // The whole story is in the log under the page's reference: the
    // panic, its cause and the trace, each line an `error` of its own.
    let log = server.log_with(&[
        "GET /failure 500 ",
        "  failed at find (src/index.sk8:7:5)",
        "  passed on at load (src/index.sk8:9:21)",
    ]);
    let story = request_lines(&log, reference(&body));
    assert!(story.iter().all(|line| line.level == "error"), "{log}");
    let messages: Vec<String> = story.iter().map(|l| without_duration(&l.message)).collect();
    assert_eq!(
        messages[0], "GET /failure 500 _ms: no user to show",
        "{log}"
    );
    assert!(
        messages.contains(&"  failed at find (src/index.sk8:7:5)".to_string()),
        "{log}"
    );
    assert!(
        messages.contains(&"  passed on at load (src/index.sk8:9:21)".to_string()),
        "{log}"
    );

    // Nothing can fail after the response went out: the server sends
    // what `onRequest` returned, so there is no "after" to fail in. What
    // used to be the `/late` route can't be written any more.
    assert_eq!(server.get("/empty").0, 204);

    // A binary body arrives byte for byte, with the type it was given:
    // a NUL and 0xFF, which no text body could carry.
    let reply = server.raw_bytes(b"GET /png HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n");
    let split = reply
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("a header block");
    let head = String::from_utf8_lossy(&reply[..split]).to_lowercase();
    assert!(head.starts_with("http/1.1 200"), "{head}");
    assert!(head.contains("content-type: image/png"), "{head}");
    assert_eq!(
        &reply[split + 4..],
        &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0xff]
    );

    // A body turned down for its content type says nothing here (see
    // the whole log, below): in production that line is one any
    // stranger could ask for.
    assert_eq!(server.get("/read").0, 415);

    // A blocked URL is a warning in the log; the page has the inert URL.
    let (status, body) = server.get("/link?to=javascript:alert(1)");
    assert_eq!(
        (status, body.as_str()),
        (200, "<a href=\"about:invalid#blocked\">go</a>")
    );
    let log = server.log_with(&["blocked a URL in `href`"]);
    let warning = lines(&log)
        .into_iter()
        .find(|line| line.level == "warning")
        .unwrap_or_else(|| panic!("no warning:\n{log}"));
    assert_eq!(
        warning.message,
        "blocked a URL in `href` at src/index.sk8:34:52 (in `respond`): \"javascript:alert(1)\""
    );
    assert_ne!(warning.reference, "-", "{log}");
    assert_eq!(server.get("/page").0, 200);
    // What isn't written is looked for once the server has written
    // everything.
    let log = server.stop();
    assert!(!log.contains("after its response was sent"), "{log}");
    assert!(!log.contains("the body wasn't read as"), "{log}");
    // Production doesn't suggest `setHtml`.
    assert!(!log.contains("`setBody` sent"), "{log}");
}

#[test]
fn development_errors_show_the_details() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.development.server]\naddress = '127.0.0.1:0'\n",
        ERRORS,
    );
    let server = start_with(dir.path(), &["--profile", "development"]);

    // A body turned down for its content type is a `debug` entry, so
    // the operator sees why a client's request didn't work -- a missing
    // `content-type` being the commonest reason a `curl` doesn't -- and
    // development writes an entry for every request, under the same
    // reference.
    assert_eq!(server.get("/read").0, 415);
    let log = server.log_with(&["GET /read 415 "]);
    let note = lines(&log)
        .into_iter()
        .find(|line| line.level == "debug")
        .unwrap_or_else(|| panic!("no debug entry:\n{log}"));
    assert!(
        note.message.starts_with(
            "the body wasn't read as `application/json` because it said nothing, at src/index.sk8:"
        ),
        "{log}"
    );
    let story: Vec<(String, String)> = request_lines(&log, &note.reference)
        .into_iter()
        .map(|line| (line.level, without_duration(&line.message)))
        .collect();
    assert_eq!(story.len(), 2, "{log}");
    assert_eq!(
        story[1],
        ("info".to_string(), "GET /read 415 _ms".to_string())
    );

    // A browser gets a page: the message, the code, the traces.
    let (status, page) = server.get_with("/failure", "Accept: text/html,*/*\r\n");
    assert_eq!(status, 500);
    assert!(page.starts_with("<!doctype html>"), "{page}");
    assert!(
        page.contains("<p class=\"message\">no user to show</p>"),
        "{page}"
    );
    assert!(page.contains("<h2>Failure: SimpleError</h2>"), "{page}");
    // Values are escaped like any HTML interpolation.
    assert!(page.contains("no user &lt;7&gt;"), "{page}");
    assert!(page.contains("<h3>Error return trace</h3>"), "{page}");
    assert!(
        page.contains("<li><code>load</code> src/index.sk8:9:21</li>"),
        "{page}"
    );
    assert!(page.contains("<span class=\"here\">  19 │"), "{page}");

    // Anything else gets JSON, in the shape `skate test` uses.
    let (status, body) = server.get("/panic");
    assert_eq!(status, 500);
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["problem"]["kind"], "Panic");
    assert_eq!(json["problem"]["message"], "the handler broke");
    assert_eq!(json["problem"]["stack"][0]["function"], "respond");
    assert_eq!(json["request"], "GET /panic");
    let log = server.log_with(&["GET /panic 500 "]);
    let reference = json["reference"].as_str().unwrap();
    assert_eq!(reference.len(), 12, "{body}");
    let story = request_lines(&log, reference);
    assert_eq!(
        without_duration(&story[0].message),
        "GET /panic 500 _ms: the handler broke",
        "{log}"
    );

    // A page sent through `setBody` is sandboxed, and development says
    // to use `setHtml`, the first time only.
    for _ in 0..2 {
        let reply =
            server.raw_bytes(b"GET /page HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n");
        let head = String::from_utf8_lossy(&reply).to_lowercase();
        assert!(
            head.contains("content-security-policy: sandbox\r\n"),
            "{head}"
        );
    }
    let log = server.log_with(&["GET /page 200 ", "`setBody` sent `text/html`"]);
    let warning = lines(&log)
        .into_iter()
        .find(|line| line.level == "warning")
        .unwrap_or_else(|| panic!("no warning:\n{log}"));
    assert_eq!(
        warning.message,
        "`setBody` sent `text/html` at src/index.sk8:37:29 (in `respond`), so the page carries `Content-Security-Policy: sandbox` and runs no script: send a page the program makes with `response.setHtml(page)`"
    );
    let log = server.stop();
    assert_eq!(
        log.matches("`setBody` sent `text/html`").count(),
        1,
        "{log}"
    );
}

/// An app with a check that refuses the program (`refuse`) wherever
/// it's called: in `respond`, for `/check`, and in `onStart` when
/// `{start}` calls it. The refusal points at `check`'s call: line 22 in
/// `respond` when `{start}` is one line, line 18 in `prepare`.
fn make_refusing_app(start: &str) -> String {
    format!(
        "import @skate.diagnostics [Diagnostic, Label, SourceLocation, refuse];
import @skate.http [Application, Request, Response];

// Refuses `name` where `check` was called.
constant check = (name: string): never => {{
    constant location = SourceLocation.readCaller();
    refuse([
        Diagnostic({{
            code: 'unknownRole',
            message: `there's no role named {{name}}`,
            primary: Label({{ location, message: 'checked here' }}),
            help: 'use one of the roles the app declares',
        }}),
    ]);
}};

constant prepare = (context: {{}}): Result<void, Error> => {{
    {start}
}};

constant respond = (request: Request, response: Response, context: {{}}): Response => {{
    check('edtor') if (request.url.path == '/check');
    return response.setText('ok');
}};

export constant app = Application.create(onRequest = respond, context = {{}}, onStart = prepare);
"
    )
}

/// A check that refuses during a request is a panic like any other: a
/// 500, and an entry with what it said, then its diagnostic with the
/// line it points at, then where the check belongs, so the next one
/// stops the program loading instead. The development page and JSON say
/// the same.
// describes: "@skate.diagnostics.sk8"
#[test]
fn a_refusal_during_a_request_is_a_500_saying_where_the_check_belongs() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.development.server]\naddress = '127.0.0.1:0'\n",
        &make_refusing_app("return ok();"),
    );
    let server = start_with(dir.path(), &["--profile", "development"]);
    let (status, body) = server.get("/check");
    assert_eq!(status, 500);
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["problem"]["message"], "there's no role named edtor");
    let diagnostic = &json["problem"]["diagnostics"][0];
    assert_eq!(diagnostic["code"], "app/unknownRole", "{body}");
    assert_eq!(diagnostic["labels"][0]["span"]["startLine"], 22, "{body}");
    assert_eq!(diagnostic["labels"][0]["span"]["startColumn"], 5, "{body}");
    assert!(
        json["problem"]["help"]
            .as_str()
            .unwrap()
            .contains("If you keep it in a top-level constant"),
        "{body}"
    );
    let (status, page) = server.get_with("/check", "Accept: text/html,*/*\r\n");
    assert_eq!(status, 500);
    assert!(page.contains("error[app/unknownRole]: there"), "{page}");
    assert!(page.contains("check(&#39;edtor&#39;) if"), "{page}");
    assert!(
        page.contains("If you keep it in a top-level constant"),
        "{page}"
    );
    let log = server.log_with(&["GET /check 500 ", "If you keep it in a top-level constant"]);
    let reference = json["reference"].as_str().unwrap();
    let story: Vec<String> = request_lines(&log, reference)
        .into_iter()
        .map(|line| without_duration(&line.message))
        .collect();
    assert_eq!(
        story[0], "GET /check 500 _ms: there's no role named edtor",
        "{log}"
    );
    let rest = story[1..].join("\n");
    assert!(
        rest.contains("error[app/unknownRole]: there's no role named edtor"),
        "{log}"
    );
    assert!(rest.contains("src/index.sk8:22:5"), "{log}");
    assert!(rest.contains("check('edtor') if"), "{log}");
    assert!(
        story.last().unwrap().trim_start().starts_with(
            "This check ran after the program started. If you keep it in a top-level constant, it runs once as the program loads"
        ),
        "{log}"
    );
    server.stop();
}

/// `onStart` is part of the start: a check that refuses there stops the
/// server with its diagnostic shown with the source, as one in a
/// top-level constant does.
// describes: "@skate.diagnostics.sk8"
#[test]
fn a_refusal_in_on_start_stops_the_start_with_its_diagnostics() {
    let stderr = refused(
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        &make_refusing_app("check('edtor');\n    return ok();"),
    );
    assert!(
        stderr.contains("error[app/unknownRole]: there's no role named edtor"),
        "{stderr}"
    );
    assert!(stderr.contains("src/index.sk8:18:5"), "{stderr}");
    assert!(stderr.contains("check('edtor');"), "{stderr}");
    assert!(stderr.contains("━━━━━ checked here"), "{stderr}");
    assert!(
        stderr.contains("not starting: the application's `onStart` refused the program"),
        "{stderr}"
    );
}

const LOGGING: &str = "import @skate.http [Application, Request, Response];
import @skate.log [log];

constant respond = (request: Request, response: Response, context: {}): Response => {
    log('debug', 'only in development');
    log('info', `read {request.url.path.length} entries`);
    return response.setText('ok');
};

export constant app = Application.create(onRequest = respond, context = {});
";

#[test]
fn the_app_s_entries_carry_the_request_s_reference_and_their_line() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n\n[profiles.development.server]\naddress = '127.0.0.1:0'\n",
        LOGGING,
    );
    // Production: `info` and up, and no entry for the request itself.
    let server = start(dir.path());
    assert_eq!(server.get("/abc?token=x").0, 200);
    let log = server.stop();
    let entries: Vec<Line> = lines(&log)
        .into_iter()
        .filter(|l| l.reference != "-")
        .collect();
    assert_eq!(entries.len(), 1, "{log}");
    assert_eq!(entries[0].level, "info");
    assert_eq!(entries[0].message, "read 4 entries (src/index.sk8:6)");

    // Development: every level, then the request's own entry, all under
    // one reference.
    let server = start_with(dir.path(), &["--profile", "development"]);
    assert_eq!(server.get("/abc?token=x").0, 200);
    let log = server.stop();
    let entries: Vec<Line> = lines(&log)
        .into_iter()
        .filter(|l| l.reference != "-")
        .collect();
    let seen: Vec<(String, String)> = entries
        .iter()
        .map(|l| (l.level.clone(), without_duration(&l.message)))
        .collect();
    assert_eq!(
        seen,
        [
            (
                "debug".to_string(),
                "only in development (src/index.sk8:5)".to_string()
            ),
            (
                "info".to_string(),
                "read 4 entries (src/index.sk8:6)".to_string()
            ),
            ("info".to_string(), "GET /abc 200 _ms".to_string()),
        ],
        "{log}"
    );
    assert!(
        entries.iter().all(|l| l.reference == entries[0].reference),
        "{log}"
    );
}

#[test]
fn dev_is_refused_with_the_profile_to_use() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path(), "", INDEX);
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg("--dev")
        .arg(dir.path())
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    let all = lines(&stderr);
    assert_eq!(all.len(), 1, "{stderr}");
    assert_eq!(all[0].level, "error");
    assert_eq!(
        all[0].message,
        "not starting: `--dev` is now `--profile development`: run `skate serve --profile development`"
    );
}

#[test]
fn an_unknown_profile_is_refused_naming_the_profiles() {
    let stderr = refused_with(&["--profile", "staging"], QA, INDEX);
    let all = lines(&stderr);
    assert!(
        all[0].message.contains(
            "has no profile `staging`; its profiles are `development`, `production`, `qa`."
        ),
        "{stderr}"
    );
}

/// A declared profile, every setting written.
const QA: &str = "[profiles.qa.server]\naddress = '127.0.0.1:0'\nworkers = 2\nqueue = { capacity = 16, wait = '5s' }\nconnections = { maximum = 64, stall = '30s' }\nshutdownTimeout = '5s'\n\n[profiles.qa.limits]\ntime = '10s'\nmemory = '64MB'\nshared = '96MB'\nbody = '1MB'\nbodies = '256MB'\nminimumUploadPerSecond = '8KB'\n\n[profiles.qa.websockets]\nmaximum = 64\nmessage = '16KB'\nstate = '4KB'\nbuffer = '64KB'\nping = '30s'\n\n[profiles.qa.eventStreams]\nmaximum = 64\nbuffer = '64KB'\nping = '30s'\n\n[profiles.qa.log]\nminimumLevel = 'debug'\nrequests = true\n[profiles.qa.timers]\nmaximum = 100000\n[profiles.qa.subscriptions]\nmaximum = 10000\nmessage = '64KB'\nbuffer = '1MB'\n";

#[test]
fn a_declared_profile_runs_with_its_own_settings_and_no_detailed_pages() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path(), QA, ERRORS);
    let server = start_with(dir.path(), &["--profile", "qa"]);
    // Its log keeps every request, as `log.requests` says, but the
    // error page is production's: only the built-in development
    // profile shows details.
    let (status, body) = server.get_with("/failure", "Accept: text/html\r\n");
    assert_eq!(status, 500);
    assert!(body.starts_with("Internal Server Error (ref "), "{body}");
    assert_eq!(server.get("/empty").0, 204);
    let log = server.stop();
    let all = lines(&log);
    assert!(
        all.iter().any(|l| l.message.starts_with("listening on ")
            && l.message.contains("(2 workers, qa; version 1, code ")),
        "{log}"
    );
    assert!(
        all.iter()
            .any(|l| l.level == "info" && without_duration(&l.message) == "GET /empty 204 _ms"),
        "{log}"
    );
}

#[test]
fn a_declared_profile_missing_settings_is_refused() {
    let stderr = refused_with(
        &["--profile", "qa"],
        "[profiles.qa.server]\nworkers = 2\n",
        INDEX,
    );
    assert!(
        stderr.contains("error[E0705]: profile `qa` doesn't set 26 settings"),
        "{stderr}"
    );
}

#[test]
fn development_mode_on_a_public_address_warns() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.development.server]\naddress = '0.0.0.0:0'\n",
        INDEX,
    );
    let server = start_with(dir.path(), &["--profile", "development"]);
    let log = server.stop();
    let all = lines(&log);
    assert!(
        all.iter().any(|l| l.level == "warning"
            && l.reference == "-"
            && l.message
                .starts_with("the development profile is listening on 0.0.0.0:")),
        "{log}"
    );
    assert!(
        all.iter().any(|l| l.level == "info"
            && l.message.starts_with("listening on ")
            && l.message.contains(", development; version 1, code ")),
        "{log}"
    );
}

/// Each profile's parameters reach the program: a top-level constant
/// computed at load, and a request reading the source itself. The two
/// profiles' values differ, so the answer says which was read.
#[test]
fn the_profiles_parameters_reach_the_program() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n[profiles.production.parameters]\npayments = 'live'\n\n[profiles.development.server]\naddress = '127.0.0.1:0'\n[profiles.development.parameters]\npayments = 'sandbox'\n",
        "import @skate.http [Application, Request, Response];
import @skate.process [ProfileParameters];

type Parameters = { payments: 'sandbox' | 'live' };

constant parameters = try ProfileParameters.decode(Parameters, ProfileParameters.read());

constant respond = (request: Request, response: Response, context: {}): Response => response.setText(
    `{parameters.payments}/{ProfileParameters.read()['payments']?.readAs(string) ?? 'none'}`,
);

export constant app = Application.create(onRequest = respond, context = {});
",
    );
    let server = start(dir.path());
    assert_eq!(server.get("/").1, "live/live");
    drop(server);
    let server = start_with(dir.path(), &["--profile", "development"]);
    assert_eq!(server.get("/").1, "sandbox/sandbox");
}

impl Server {
    /// Sends `bytes` as they are, then reads whatever comes back until the
    /// server closes: for requests the server refuses before `onRequest`.
    /// `raw`, keeping the reply as bytes: for a binary body.
    fn raw_bytes(&self, bytes: &[u8]) -> Vec<u8> {
        let address = self.address.strip_prefix("http://").expect("a TCP server");
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        stream.write_all(bytes).unwrap();
        let mut response = Vec::new();
        let _ = stream.read_to_end(&mut response);
        response
    }

    fn raw(&self, bytes: &[u8]) -> String {
        let address = self.address.strip_prefix("http://").expect("a TCP server");
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        stream.write_all(bytes).unwrap();
        let mut response = Vec::new();
        let _ = stream.read_to_end(&mut response);
        String::from_utf8_lossy(&response).into_owned()
    }
}

/// The line the server wrote for a refusal, found by what it starts with
/// once its duration is taken out.
fn refusal(log: &str, start: &str) -> Line {
    lines(log)
        .into_iter()
        .find(|line| without_duration(&line.message).starts_with(start))
        .unwrap_or_else(|| panic!("no line starting {start:?} in:\n{log}"))
}

/// What the server answers before `onRequest` is logged, in production with
/// request entries off, so nothing else would show it: the status, why,
/// and the setting behind it, with a reference.
#[test]
fn requests_the_server_refuses_are_logged() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n[profiles.production.limits]\nbody = '16B'\ntime = '1s'\n",
        INDEX,
    );
    let server = start(dir.path());
    let too_big = server.raw(
        b"POST /upload HTTP/1.1\r\nHost: t\r\nContent-Length: 32\r\nConnection: close\r\n\r\n0123456789abcdef0123456789abcdef",
    );
    assert!(too_big.starts_with("HTTP/1.1 413"), "{too_big}");
    let elsewhere = server
        .raw(b"GET /elsewhere HTTP/1.1\r\nHost: elsewhere.example\r\nConnection: close\r\n\r\n");
    assert!(elsewhere.starts_with("HTTP/1.1 421"), "{elsewhere}");
    let broken = server.raw(
        b"POST /broken HTTP/1.1\r\nHost: t\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\nZZ\r\n",
    );
    assert!(broken.starts_with("HTTP/1.1 400"), "{broken}");
    let garbage = server.raw(b"NOT A REQUEST\r\n\r\n");
    assert!(garbage.starts_with("HTTP/1.1 400"), "{garbage}");
    // A control character written as itself in the target never reaches
    // `rawPath`: ESC, DEL, a tab and a lone carriage return.
    for target in [&b"/a\x1bb"[..], b"/a\x7fb", b"/a\tb", b"/a\rb", b"/?q=\x01"] {
        let mut request = b"GET ".to_vec();
        request.extend_from_slice(target);
        request.extend_from_slice(b" HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n");
        let reply = server.raw(&request);
        assert!(
            reply.starts_with("HTTP/1.1 400"),
            "{:?}: {reply}",
            String::from_utf8_lossy(target)
        );
    }
    let log = server.log_with(&[
        "POST /upload 413 ",
        "GET /elsewhere 421 ",
        "POST /broken 400 ",
        "a request the server couldn't read was answered 400: ",
    ]);

    let line = refusal(&log, "POST /upload 413 _ms: ");
    assert_eq!(line.level, "warning");
    assert_eq!(
        without_duration(&line.message),
        "POST /upload 413 _ms: the body is over limits.body (16B)"
    );
    assert_ne!(line.reference, "-", "a refused request has a reference");
    let line = refusal(&log, "GET /elsewhere 421 _ms: ");
    assert_eq!(
        without_duration(&line.message),
        "GET /elsewhere 421 _ms: its `Host`, \"elsewhere.example\", isn't one of the hosts `[http] hosts` lists for profile `production`"
    );
    assert_eq!(line.level, "warning");
    assert_ne!(line.reference, "-");
    let line = refusal(&log, "POST /broken 400 _ms: the body couldn't be read");
    assert_eq!(line.level, "warning");
    let line = refusal(
        &log,
        "a request the server couldn't read was answered 400: ",
    );
    assert_eq!(line.level, "warning");
    assert_ne!(line.reference, "-");
}

/// A busy server's two refusals, both 503 and both `error`: a full
/// queue, and a request that waited too long for a worker. One worker
/// and a queue of one: the first request runs, the second waits, the
/// third finds the queue full, and the second has waited too long by
/// the time the worker is free.
#[test]
fn a_busy_servers_refusals_are_logged() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        // The request's time limit is far past the loop's few seconds, so
        // a loaded machine slows the test rather than failing it.
        "[profiles.production.server]\naddress = '127.0.0.1:0'\nworkers = 1\nqueue = { capacity = 1, wait = '100ms' }\n\n[profiles.production.limits]\ntime = '10m'\n",
        "import @skate.http [Application, Request, Response];

constant respond = (request: Request, response: Response, context: {}): Response => {
    // About 4 seconds in a debug build: the worker stays busy while the
    // other two requests arrive.
    mutable count = 0;
    while (count < 30000000) {
        count = count + 1;
    }
    return response.setText(`{count}`);
};

export constant app = Application.create(onRequest = respond, context = {});
",
    );
    let server = Arc::new(start(dir.path()));
    let send = |path: &'static str| {
        let server = Arc::clone(&server);
        std::thread::spawn(move || server.get(path))
    };
    let running = send("/running");
    std::thread::sleep(Duration::from_millis(300));
    let waiting = send("/waiting");
    std::thread::sleep(Duration::from_millis(300));
    let (status, _) = server.get("/full");
    assert_eq!(status, 503);
    assert_eq!(running.join().unwrap().0, 200);
    assert_eq!(waiting.join().unwrap().0, 503);
    let log = server.log_with(&["GET /full 503 ", "GET /waiting 503 "]);
    let line = refusal(&log, "GET /full 503 _ms: ");
    assert_eq!(
        without_duration(&line.message),
        "GET /full 503 _ms: the queue is full (server.queue.capacity 1)"
    );
    assert_eq!(line.level, "error");
    let line = refusal(&log, "GET /waiting 503 _ms: ");
    assert_eq!(
        without_duration(&line.message),
        "GET /waiting 503 _ms: waited longer than server.queue.wait (100ms) for a worker"
    );
    assert_eq!(line.level, "error");
}

/// Responses read off one connection, each framed by its
/// `content-length` as a client or a proxy frames it: the status and
/// the body of each, in order. Bytes left after the last are one more
/// "response", so a body longer than its length shows.
fn framed_responses(mut bytes: &[u8]) -> Vec<(u16, String)> {
    let mut responses = Vec::new();
    while !bytes.is_empty() {
        let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else {
            responses.push((0, String::from_utf8_lossy(bytes).into_owned()));
            break;
        };
        let head = String::from_utf8_lossy(&bytes[..end]).to_lowercase();
        let status = head
            .strip_prefix("http/1.1 ")
            .and_then(|rest| rest.get(..3))
            .and_then(|code| code.parse().ok())
            .unwrap_or(0);
        let length: usize = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .and_then(|length| length.trim().parse().ok())
            .unwrap_or(0);
        let body = &bytes[end + 4..];
        let length = length.min(body.len());
        responses.push((
            status,
            String::from_utf8_lossy(&body[..length]).into_owned(),
        ));
        bytes = &body[length..];
    }
    responses
}

/// A header the server writes itself, or one it can't write, never
/// reaches the client. A `content-length` the app set would frame the
/// body wrongly: the client reads the rest as the next response on the
/// connection. Refused, the response is a 500 the server frames, so the
/// request after it on the same connection gets its own answer; each
/// refusal is logged, saying which header and why.
#[test]
fn a_header_the_server_can_t_send_is_a_logged_500() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        "import @skate.http [Application, Headers, Request, Response];

constant respond = (request: Request, response: Response, context: {}): Response => {
    match (request.url.path) {
        '/split' => {
            return response.setText('HTTP/1.1 200 OK smuggled body here').setHeader('content-length', '5');
        },
        '/copied' => {
            return response.setText('copied').setHeader('x-copied', request.url.query.get('v') ?? '');
        },
        '/built' => {
            // Past `setHeader`: a response written as a record.
            return Response({
                status: 200,
                headers: Headers({ 'transfer-encoding': 'chunked' }),
                body: bytes('HTTP/1.1 200 OK smuggled'),
            });
        },
        else => {
            return response.setText('next');
        },
    }
};

export constant app = Application.create(onRequest = respond, context = {});
",
    );
    let server = start(dir.path());
    let address = server.address.strip_prefix("http://").unwrap().to_string();
    let pipelined = |first: &str| {
        let mut stream = std::net::TcpStream::connect(&address).unwrap();
        let requests = format!(
            "GET {first} HTTP/1.1\r\nHost: t\r\n\r\nGET /next HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(requests.as_bytes()).unwrap();
        let mut bytes = Vec::new();
        let _ = stream.read_to_end(&mut bytes);
        framed_responses(&bytes)
    };
    // `%00`, `%7F` and the other controls but tab, line feed and
    // carriage return never get this far: the server answers 400.
    for first in ["/split", "/copied?v=a%0Ab", "/copied?v=a%0Db", "/built"] {
        let responses = pipelined(first);
        assert_eq!(responses.len(), 2, "{first}: {responses:?}");
        assert_eq!(responses[0].0, 500, "{first}: {responses:?}");
        assert!(
            responses[0].1.starts_with("Internal Server Error (ref "),
            "{first}: {responses:?}"
        );
        assert_eq!(responses[1], (200, String::from("next")), "{first}");
    }
    // A tab, and text beyond ASCII, are what a header can hold.
    let responses = pipelined("/copied?v=a%09caf%C3%A9");
    assert_eq!(
        responses,
        [(200, String::from("copied")), (200, String::from("next"))]
    );

    let log = server.log_with(&["GET /split 500 ", "GET /built 500 ", "GET /copied 500 "]);
    let line = refusal(&log, "GET /split 500 _ms: ");
    assert_eq!(line.level, "error");
    assert_eq!(
        without_duration(&line.message),
        "GET /split 500 _ms: a response can't set `content-length`: the server writes it from the body it sends, so leave it out"
    );
    let copied: Vec<String> = lines(&log)
        .into_iter()
        .filter(|line| line.message.starts_with("GET /copied 500 "))
        .map(|line| without_duration(&line.message))
        .collect();
    // The log doubles a backslash, so the escape the message names
    // reads `\\n` there.
    assert_eq!(
        copied,
        [
            "GET /copied 500 _ms: the value of `x-copied` holds a line feed (`\\\\n`), which a header can't: take it out, or encode the text with `Url.encodeComponent`",
            "GET /copied 500 _ms: the value of `x-copied` holds a carriage return (`\\\\r`), which a header can't: take it out, or encode the text with `Url.encodeComponent`",
        ]
    );
    let line = refusal(&log, "GET /built 500 _ms: ");
    assert_eq!(line.level, "error");
    assert_eq!(
        without_duration(&line.message),
        "GET /built 500 _ms: the response `onRequest` returned wasn't sent, since a response can't set `transfer-encoding`: the server writes it from the body it sends, so leave it out"
    );
}

/// Headers that never finish arriving close the connection with no
/// answer, and the log says so, also on a connection that was answered
/// before. A connection that sends nothing (a browser's spare one), or
/// nothing after its last answer (kept alive), is closed as quietly.
/// Slow: the deadline is 10 seconds, and the four wait it out together.
#[test]
fn a_connection_whose_headers_never_arrive_is_logged() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        INDEX,
    );
    let server = start(dir.path());
    let address = server
        .address
        .strip_prefix("http://")
        .expect("a TCP server")
        .to_string();
    let answered = "GET / HTTP/1.1\r\nHost: t\r\n\r\n";
    let partial = "GET / HTTP/1.1\r\nHost: t\r\n";
    // What each connection sends, then what it sends once the first
    // answer is in, as a client sends its next request.
    let sent: Vec<(&str, &str)> =
        vec![("", ""), (answered, ""), (partial, ""), (answered, partial)];
    let connections: Vec<_> = sent
        .into_iter()
        .map(|(first, then)| {
            let address = address.clone();
            std::thread::spawn(move || {
                let mut stream = std::net::TcpStream::connect(&address).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(30)))
                    .unwrap();
                stream.write_all(first.as_bytes()).unwrap();
                let mut response = Vec::new();
                if !then.is_empty() {
                    let mut buffer = [0u8; 4096];
                    while !String::from_utf8_lossy(&response).contains("\r\n\r\n") {
                        let read = stream.read(&mut buffer).unwrap();
                        response.extend_from_slice(&buffer[..read]);
                    }
                    stream.write_all(then.as_bytes()).unwrap();
                }
                stream
                    .read_to_end(&mut response)
                    .expect("closed by the server");
                String::from_utf8_lossy(&response).into_owned()
            })
        })
        .collect();
    let answers: Vec<String> = connections.into_iter().map(|c| c.join().unwrap()).collect();
    assert_eq!(answers[0], "", "nothing sent, nothing answered");
    assert!(answers[1].starts_with("HTTP/1.1 200"), "{}", answers[1]);
    assert_eq!(answers[2], "", "closed without an answer");
    assert!(answers[3].starts_with("HTTP/1.1 200"), "{}", answers[3]);
    let warning = "a connection's request headers took longer than 10s to arrive, so it was closed without an answer";
    server.log_with(&[warning]);
    // Each connection is closed by now, so every line it would write is in.
    std::thread::sleep(Duration::from_millis(200));
    let log = server.log.lock().unwrap().clone();
    let lines = lines(&log);
    let timeouts: Vec<_> = lines
        .iter()
        .filter(|line| line.message == warning)
        .collect();
    assert_eq!(timeouts.len(), 2, "the two partial requests only:\n{log}");
    assert!(timeouts.iter().all(|line| line.level == "warning"));
}

/// Builds the project in `dir` into `app.sk8r` beside its `skate.toml`,
/// as `skate build` does.
fn build(dir: &Path) -> std::path::PathBuf {
    let config = dir.join("skate.toml");
    let built = skate_semantics::Project::from_config(&config).unwrap();
    let file = dir.join("app.sk8r");
    std::fs::write(
        &file,
        skate_program::bundle(&built)
            .unwrap()
            .0
            .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
            .unwrap(),
    )
    .unwrap();
    file
}

/// A `.sk8r` serves under the `skate.toml` built into it, with the
/// source and the file itself gone: everything a deployment needs but
/// its environment is in the one file, and the log says which settings
/// it runs under.
#[test]
fn serves_a_compiled_file_without_the_source_or_its_settings() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        INDEX,
    );
    let file = build(dir.path());
    std::fs::remove_dir_all(dir.path().join("src")).unwrap();
    // Identical to the one built in: run beside it without a word.
    let server = start(&file);
    assert_eq!(
        server.get("/from/file"),
        (200, "\"/from/file\"".to_string())
    );
    let log = server.stop();
    let said = lines(&log);
    assert!(
        said.iter().any(|line| line.message
            == format!(
                "settings from the `skate.toml` built into {}, profile `production`; working directory {}",
                file.display(),
                dir.path().display()
            )),
        "{log}"
    );
    assert!(!log.contains("ignoring"), "{log}");

    std::fs::remove_file(dir.path().join("skate.toml")).unwrap();
    let server = start(&file);
    assert_eq!(server.get("/alone"), (200, "\"/alone\"".to_string()));
    server.stop();
}

/// A program built with a raised `buildSize` and larger than the default
/// is served: a server trusts the size a `.sk8r` was built with, as it
/// trusts its code. The program is a byte or so past 256 MB, from an
/// embedded file of zeros. `skate check` refusing the same file without
/// its flag is `skate-check`'s
/// `a_compiled_file_larger_than_the_default_needs_the_flag`. A header
/// claiming more than any `.sk8r` may hold is refused before a server
/// starts.
// describes: "tools/skate-toml/project#buildSize"
#[test]
fn serves_a_program_built_larger_than_the_default() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[project]\nbuildSize = '512MB'\n\n[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        INDEX,
    );
    let config = dir.path().join("skate.toml");
    let built = skate_semantics::Project::from_config(&config).unwrap();
    let (mut bundle, _) = skate_program::bundle(&built).unwrap();
    let contents = vec![0; skate_config::DEFAULT_BUILD_SIZE as usize];
    bundle
        .contents
        .embedded
        .push(skate_program::bundle::BundledEmbed {
            written: "padding.bin".to_string(),
            path: "padding.bin".to_string(),
            package: None,
            hash: skate_semantics::embed::sha256(&contents),
            contents,
        });
    let file = dir.path().join("app.sk8r");
    let mut bytes = bundle.to_bytes(512 << 20).unwrap();
    std::fs::write(&file, &bytes).unwrap();
    let server = start(&file);
    assert_eq!(server.get("/large"), (200, "\"/large\"".to_string()));
    server.stop();

    // The size, after `SK8R`, the format and the version: 4 GB and a
    // kilobyte.
    let length = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
    bytes[14 + length..14 + length + 8].copy_from_slice(&((4u64 << 30) + 1024).to_le_bytes());
    std::fs::write(&file, &bytes).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg(&file)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let said = String::from_utf8(output.stderr).unwrap();
    assert!(
        said.ends_with(&format!(
            " not starting: {}: this `.sk8r` is damaged or incomplete (its header says it unpacks to as much as 4194305KB, more than the 4GB a `.sk8r` may hold); run `skate build` again\n",
            file.display()
        )),
        "{said}"
    );
}

/// The project is written as a path, decided by its form and never by
/// what's on disk: a bare word is refused even with a project folder of
/// that name beside it, before a server or the commands for one, since
/// a bare word will name an app once projects can declare several.
/// `skate build`'s and `skate test`'s cases are the same; the commands'
/// own words are `daemon.rs`'s
/// `a_project_named_like_a_command_is_written_with_a_path`.
#[test]
fn a_bare_word_is_refused_and_a_path_is_served() {
    let parent = tempfile::tempdir().unwrap();
    let app = parent.path().join("guestbook");
    project(
        &app,
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        INDEX,
    );
    for (args, fix) in [
        (&["guestbook"][..], "skate serve ./guestbook"),
        (&["stop", "guestbook"][..], "skate serve stop ./guestbook"),
        (
            &["status", "guestbook"][..],
            "skate serve status ./guestbook",
        ),
        (
            &["reload", "guestbook"][..],
            "skate serve reload ./guestbook",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .args(args)
            .current_dir(parent.path())
            .output()
            .unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}: {stderr}");
        assert_eq!(
            stderr,
            format!(
                "error: `guestbook` isn't a path. Skate keeps a name like this for an app, which a project can't declare yet. To use the folder, write `{fix}`\n"
            )
        );
    }
    // A folder with a `/`, `skate.toml` with none, and a `.sk8r` with
    // none: each is served.
    let file = build(&app);
    for (given, cwd) in [
        ("./guestbook", parent.path()),
        ("skate.toml", app.as_path()),
        ("app.sk8r", app.as_path()),
    ] {
        let server = start_from(Path::new(given), &[], cwd);
        assert_eq!(server.get("/signed"), (200, "\"/signed\"".to_string()));
        server.stop();
    }
    assert!(file.is_file());
}

/// A `skate.toml` beside a `.sk8r` that says something else is ignored,
/// and the log says so and why: a new build copied over an old folder
/// must not run under the old folder's settings.
#[test]
fn a_compiled_file_ignores_a_different_settings_file_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        INDEX,
    );
    let file = build(dir.path());
    // Read, this would listen on a socket rather than on TCP.
    let socket = dir.path().join("beside.sock");
    std::fs::write(
        dir.path().join("skate.toml"),
        with_version(&format!(
            "[profiles.production.server]\naddress = 'unix:{}'\n",
            socket.display()
        )),
    )
    .unwrap();
    let server = start(&file);
    assert!(
        server.address.starts_with("http://127.0.0.1:"),
        "{}",
        server.address
    );
    assert!(!socket.exists());
    let log = server.stop();
    let warned = lines(&log)
        .into_iter()
        .find(|line| line.message.starts_with("ignoring "))
        .unwrap_or_else(|| panic!("no warning:\n{log}"));
    assert_eq!(warned.level, "warning");
    assert_eq!(
        warned.message,
        format!(
            "ignoring {}: {} runs under the `skate.toml` it was built with, and this one is different. To use this one, build the program again with it",
            dir.path().join("skate.toml").display(),
            file.display()
        )
    );
}

/// Opens `data.sqlite`, a relative path, on every request.
const OPENS_A_FILE: &str = "import @skate.http [Application, Request, Response];
import @skate.sql [Database, sql];

constant db = Database.configure('sqlite:data.sqlite') ?? panic('a SQLite URL');

constant respond = (request: Request, response: Response, context: {}): Response => {
    db.execute(sql`CREATE TABLE IF NOT EXISTS visits (id INTEGER)`) ?? panic('not a database');
    return response.setJson(string, 'opened');
};

export constant app = Application.create(onRequest = respond, context = {});
";

/// A built program's relative paths start from the folder holding the
/// `.sk8r`, never from where the server was started: a server started
/// in a folder holding a decoy `data.sqlite` (not a database, so opening
/// it fails the request) opens the one beside the program.
#[test]
fn a_compiled_file_opens_relative_paths_beside_itself() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[files]\nwrite = ['data.sqlite']\n\n[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        OPENS_A_FILE,
    );
    let file = build(dir.path());
    // Nothing beside it but the program: no source, no settings file.
    std::fs::remove_dir_all(dir.path().join("src")).unwrap();
    std::fs::remove_file(dir.path().join("skate.toml")).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::write(elsewhere.path().join("data.sqlite"), "not a database").unwrap();
    let server = start_from(&file, &[], elsewhere.path());
    assert_eq!(server.get("/"), (200, "\"opened\"".to_string()));
    server.stop();
    assert!(dir.path().join("data.sqlite").is_file());
    assert_eq!(
        std::fs::read_to_string(elsewhere.path().join("data.sqlite")).unwrap(),
        "not a database"
    );
}

/// `workingDirectory` moves where relative paths start: relative to the
/// folder holding `skate.toml`, or absolute.
#[test]
fn working_directory_moves_where_relative_paths_start() {
    for absolute in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let written = if absolute {
            data.path().display().to_string()
        } else {
            std::fs::create_dir(dir.path().join("data")).unwrap();
            "data".to_string()
        };
        project(
            dir.path(),
            &format!(
                "[files]\nwrite = ['data.sqlite']\n\n[profiles.production]\nworkingDirectory = '{written}'\n\n[profiles.production.server]\naddress = '127.0.0.1:0'\n"
            ),
            OPENS_A_FILE,
        );
        let server = start(dir.path());
        assert_eq!(server.get("/"), (200, "\"opened\"".to_string()));
        let log = server.stop();
        let expected = if absolute {
            data.path().to_path_buf()
        } else {
            dir.path().join("data")
        };
        assert!(expected.join("data.sqlite").is_file(), "{log}");
        assert!(!dir.path().join("data.sqlite").exists(), "{log}");
        assert!(
            log.contains(&format!("; working directory {}\n", expected.display())),
            "{log}"
        );
    }
}

/// A `workingDirectory` that isn't there stops the start, naming the
/// folder and the setting, rather than failing on the first request
/// that opens a file.
#[test]
fn refuses_to_start_in_a_working_directory_that_isnt_there() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production]\nworkingDirectory = 'missing'\n",
        INDEX,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg(dir.path())
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "not starting: the working directory {} doesn't exist: create it, or change `workingDirectory` under `[profiles.production]` in skate.toml",
            dir.path().join("missing").display()
        )),
        "{stderr}"
    );
}

/// A server runs the program without its tests. A test file whose
/// top-level constant would stop a load (as
/// `refuses_to_start_when_a_top_level_value_fails` shows one in the program
/// does) leaves the server to start.
#[test]
fn serves_without_the_tests() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        INDEX,
    );
    std::fs::write(
        dir.path().join("src/index.test.sk8"),
        "constant fixture: integer = panic('only the tests compute this');\n",
    )
    .unwrap();
    let server = start(dir.path());
    assert_eq!(server.get("/up"), (200, "\"/up\"".to_string()));
    let log = server.stop();
    assert!(!log.contains("only the tests compute this"), "{log}");
}

/// `response.answer` answers a failure that isn't an `HttpError` with a
/// bare 500, and logs its message under the request's reference at the
/// app's line that called `answer`, not a line inside the standard
/// library, which a reader couldn't act on.
#[test]
fn an_answered_failure_is_logged_at_the_app_s_line() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        "import @skate.errors [SimpleError];
import @skate.http [Application, Request, Response];

constant find = (): Result<Response, Error> => {
    fail SimpleError({ reason: 'the disk is full' });
};

constant respond = (request: Request, response: Response, context: {}): Response =>
    find().catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond, context = {});
",
    );
    let server = start(dir.path());
    assert_eq!(server.get("/"), (500, String::new()));
    let log = server.stop();
    let failed: Vec<Line> = lines(&log)
        .into_iter()
        .filter(|l| l.reference != "-" && l.level == "error")
        .collect();
    assert_eq!(
        failed[0].message, "the disk is full (src/index.sk8:9)",
        "{log}"
    );
    assert_eq!(failed[0].reference, failed[1].reference, "{log}");
}

/// A `GET` route answers `HEAD` (the router routes it), and the server
/// sends `HEAD` the headers without the body, as RFC 9110 asks: a link
/// checker or a monitor gets the page's status, not a 405 or a body.
#[test]
fn answers_head_without_a_body() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        "import @skate.http [Application, Request, Response, Routes];\n\
         constant handleHome = (request: Request, response: Response, context: {}): Result<Response, Error> =>\n    \
         ok(response.setText('the page'));\n\
         constant pages = Routes.create().add('GET', '/', handleHome).finish();\n\
         constant respond = (request: Request, response: Response, context: {}): Response =>\n    \
         pages.dispatch(request, response).catch((error) => ok(response.answer(error)));\n\
         export constant app = Application.create(onRequest = respond, context = {});\n",
    );
    let server = start(dir.path());
    assert_eq!(server.get("/"), (200, "the page".to_string()));
    assert_eq!(server.request("HEAD", "/", ""), (200, String::new()));
    let (status, body) = server.request("POST", "/", "");
    assert_eq!(
        (status, body.as_str()),
        (405, "this page answers GET, HEAD")
    );
    server.stop();
}

/// Every response tells the browser not to guess a content type: one
/// `onRequest` returns (from the initial response it was given), a panic's
/// 500, and one the server writes before `onRequest` runs (413). A handler
/// that removes the header sends none: the initial response is a plain
/// container, not a rule.
#[test]
fn every_response_says_not_to_sniff() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n[profiles.production.limits]\nbody = '16B'\n",
        "import @skate.http [Application, Request, Response];\n\
         constant respond = (request: Request, response: Response, context: {}): Response => {\n    \
         match (request.url.path) {\n        \
         '/removed' => {\n            \
         return response.removeHeader('x-content-type-options').setText('guess');\n        \
         },\n        \
         '/broken' => {\n            \
         panic('the handler broke');\n        \
         },\n        \
         else => {\n            \
         return response.setText('hello');\n        \
         },\n    \
         }\n\
         };\n\
         export constant app = Application.create(onRequest = respond, context = {});\n",
    );
    let server = start(dir.path());
    let nosniff = |response: &str| {
        let head = response.split_once("\r\n\r\n").unwrap().0.to_lowercase();
        head.lines()
            .filter(|line| *line == "x-content-type-options: nosniff")
            .count()
    };
    let answered = server.exchange("GET", "/", "");
    assert!(answered.starts_with("HTTP/1.1 200"), "{answered}");
    assert_eq!(nosniff(&answered), 1, "{answered}");
    let removed = server.exchange("GET", "/removed", "");
    assert!(removed.starts_with("HTTP/1.1 200"), "{removed}");
    assert_eq!(nosniff(&removed), 0, "{removed}");
    let broken = server.exchange("GET", "/broken", "");
    assert!(broken.starts_with("HTTP/1.1 500"), "{broken}");
    assert_eq!(nosniff(&broken), 1, "{broken}");
    let too_big = server.raw(
        b"POST /upload HTTP/1.1\r\nHost: t\r\nContent-Length: 32\r\nConnection: close\r\n\r\n0123456789abcdef0123456789abcdef",
    );
    assert!(too_big.starts_with("HTTP/1.1 413"), "{too_big}");
    assert_eq!(nosniff(&too_big), 1, "{too_big}");
}

/// What only a real server shows about an embedded file's route (the
/// rest is `corpus/features/static_files`): the body arrives whole with
/// its length, `HEAD` gets the same length and no body, and `304`
/// carries the tag and no body.
#[test]
fn serves_an_embedded_file() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        "import @skate.embed [embedFile];\n\
         import @skate.http [Application, Request, Response, Routes];\n\
         constant pages = Routes.create().addFile('/site.css', embedFile('assets/site.css')).finish();\n\
         constant respond = (request: Request, response: Response, context: {}): Response =>\n    \
         pages.dispatch(request, response).catch((error) => ok(response.answer(error)));\n\
         export constant app = Application.create(onRequest = respond, context = {});\n",
    );
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/site.css"), "body { margin: 0; }\n").unwrap();
    let server = start(dir.path());
    let headers = |response: &str| -> Vec<String> {
        let head = response.split_once("\r\n\r\n").unwrap().0;
        head.lines()
            .skip(1)
            .map(str::to_lowercase)
            .filter(|line| !line.starts_with("date:"))
            .collect()
    };
    // `shasum -a 256`, its first 32 hex digits.
    let tag = "etag: \"eac0e790573fb6424e6008c9f3a1bdf2\"";

    let sent = server.exchange("GET", "/site.css", "");
    assert!(sent.starts_with("HTTP/1.1 200"), "{sent}");
    assert!(sent.ends_with("\r\n\r\nbody { margin: 0; }\n"), "{sent}");
    let sent_headers = headers(&sent);
    for expected in [
        "content-type: text/css; charset=utf-8",
        "content-length: 20",
        tag,
        "cache-control: no-cache",
        "x-content-type-options: nosniff",
    ] {
        assert!(
            sent_headers.iter().any(|h| h == expected),
            "{expected}: {sent}"
        );
    }

    let head = server.exchange("HEAD", "/site.css", "");
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(head.ends_with("\r\n\r\n"), "{head}");
    assert!(
        headers(&head).iter().any(|h| h == "content-length: 20"),
        "{head}"
    );

    let held = server.exchange(
        "GET",
        "/site.css",
        "If-None-Match: \"eac0e790573fb6424e6008c9f3a1bdf2\"\r\n",
    );
    assert!(held.starts_with("HTTP/1.1 304"), "{held}");
    assert!(held.ends_with("\r\n\r\n"), "{held}");
    assert!(headers(&held).iter().any(|h| h == tag), "{held}");
    server.stop();
}

/// A served `Routes` table checks where a request came from without
/// being asked: a form another site posts is refused with 403 and a
/// warning, one from the site itself (`Origin` matching `Host`) and one
/// from the profile's `[http] trustedOrigins` are answered. The cases
/// in `corpus/features/cross_origin` cover each step of the check.
#[test]
fn a_served_route_table_refuses_a_cross_origin_post() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[http]\ntrustedOrigins = ['https://admin.example.com']\n\n\
         [profiles.production.server]\naddress = '127.0.0.1:0'\n",
        "import @skate.http [Application, Request, Response, Routes];\n\
         constant handleSign = (request: Request, response: Response, context: {}): Result<Response, Error> =>\n    \
         ok(response.setText('signed'));\n\
         constant pages = Routes.create().add('POST', '/sign', handleSign).finish();\n\
         constant respond = (request: Request, response: Response, context: {}): Response =>\n    \
         pages.dispatch(request, response).catch((error) => ok(response.answer(error)));\n\
         export constant app = Application.create(onRequest = respond, context = {});\n",
    );
    let server = start(dir.path());
    assert_eq!(
        server.request(
            "POST",
            "/sign",
            "Origin: https://evil.example\r\nSec-Fetch-Site: cross-site\r\nContent-Length: 0\r\n"
        ),
        (403, "this request came from another site".to_string())
    );
    assert_eq!(
        server.request(
            "POST",
            "/sign",
            "Origin: http://test\r\nContent-Length: 0\r\n"
        ),
        (200, "signed".to_string())
    );
    assert_eq!(
        server.request(
            "POST",
            "/sign",
            "Origin: https://admin.example.com\r\nSec-Fetch-Site: cross-site\r\nContent-Length: 0\r\n"
        ),
        (200, "signed".to_string())
    );
    let log = server.stop();
    // The entry names the app's line that called `dispatch`.
    let warnings: Vec<String> = lines(&log)
        .into_iter()
        .filter(|l| l.level == "warning")
        .map(|l| l.message)
        .collect();
    assert_eq!(
        warnings,
        [
            "refused a cross-origin request: POST /sign (sec-fetch-site: cross-site) (src/index.sk8:6)"
        ],
        "{log}"
    );
}

/// A project naming a later Skate doesn't start: the settings' error is
/// shown, and the code, which this Skate may not understand, isn't read
/// (its type error isn't reported).
#[test]
fn refuses_to_start_a_project_for_a_later_skate() {
    let (later, running) = (later_skate(), skate_config::read_current_minor());
    let stderr = refused(
        &format!(
            "[project]\nskate = '{later}'\n\n[profiles.production.server]\naddress = '127.0.0.1:0'\n"
        ),
        "export constant count: integer = 'three';\n",
    );
    assert!(
        stderr.contains(&format!(
            "error[E0717]: this project needs Skate {later} or later, and this is Skate {running}"
        )),
        "{stderr}"
    );
    assert!(!stderr.contains("E0304"), "{stderr}");
}

/// Keeps a visitor in a session store made at the top level, in the
/// default `sessions.sqlite`; `/count` reads that file beside the store,
/// to count the sessions it saved.
const SESSIONS: &str = "import @skate.http [Application, Request, Response];
import @skate.session [SessionStore];
import @skate.sql [sql, Database];

type Visitor = { name: string };

constant sessions = try SessionStore.create(Visitor);
constant file = try Database.configure('sqlite:sessions.sqlite');

constant respond = (request: Request, response: Response, context: {}): Response => {
    if (request.url.path == '/count') {
        constant count = file.fetchOne(integer, sql`SELECT count(*) FROM skate_sessions`) ??
            panic('the count failed');
        return response.setJson(integer, count);
    }
    return sessions.update(request, response.setJson(string, 'saved'), (current) =>
        Visitor({ name: 'Ada' })) ?? panic('the session store failed');
};

export constant app = Application.create(onRequest = respond, context = {});
";

/// Making a session store does no I/O, so loading the program creates
/// no `sessions.sqlite`; the first requests to save a session create it
/// and its table. Eight first visits at once on four workers all find
/// the table missing, and each one's session is saved: none fails, and
/// none is lost, while they race to create it.
#[test]
fn a_session_store_makes_its_file_at_the_first_request_not_at_load() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[files]\nwrite = ['sessions.sqlite']\n\n[profiles.production.server]\naddress = '127.0.0.1:0'\nworkers = 4\n",
        SESSIONS,
    );
    let file = dir.path().join("sessions.sqlite");
    let server = Arc::new(start(dir.path()));
    assert!(
        !file.exists(),
        "loading the program made {}",
        file.display()
    );
    let visits: Vec<_> = (0..8)
        .map(|_| {
            let server = Arc::clone(&server);
            std::thread::spawn(move || server.get("/"))
        })
        .collect();
    for visit in visits {
        assert_eq!(visit.join().unwrap(), (200, "\"saved\"".to_string()));
    }
    assert!(file.is_file());
    assert_eq!(server.get("/count"), (200, "8".to_string()));
    Arc::into_inner(server).unwrap().stop();
}

/// A session file that isn't a database no longer stops the program
/// loading: the first request that saves a session fails, saying what's
/// wrong with the file and what to do about it.
#[test]
fn a_session_file_that_cant_be_opened_fails_the_first_request_that_uses_it() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[files]\nwrite = ['sessions.sqlite']\n\n[profiles.development.server]\naddress = '127.0.0.1:0'\n",
        SESSIONS,
    );
    std::fs::write(dir.path().join("sessions.sqlite"), "notes, not sessions\n").unwrap();
    let server = start_with(dir.path(), &["--profile", "development"]);
    let (status, body) = server.get("/");
    assert_eq!(status, 500, "{body}");
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["problem"]["message"], "the session store failed");
    let failure = json["problem"]["failure"]["message"].as_str().unwrap();
    assert!(
        failure.starts_with("couldn't connect to sqlite:/")
            && failure.ends_with(
                "/sessions.sqlite: the file isn't a SQLite database: point the URL at the database you meant, or move this file aside and the first query makes a new, empty one"
            ),
        "{failure}"
    );
    server.stop();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("sessions.sqlite")).unwrap(),
        "notes, not sessions\n"
    );
}

/// A constant of text about 300 KB long (300,000 characters, and 40
/// bytes for the value around them), and an `app` that serves it.
const BANNER: &str = "import @skate.http [Application, Request, Response];

constant banner = ''.padEnd(300_000, '=');

constant respond = (request: Request, response: Response, context: {}): Response =>
    response.setText(banner);

export constant app = Application.create(onRequest = respond, context = {});
";

/// The startup log says what the workers will keep between requests,
/// against `[limits] shared`: each worker's copy of the text, three
/// times, and no bytes.
#[test]
fn the_startup_log_says_what_the_constants_take() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\nworkers = 3\n",
        BANNER,
    );
    let server = start(dir.path());
    let log = server.stop();
    let line = lines(&log)
        .into_iter()
        .find(|line| line.message.starts_with("shared memory: "))
        .unwrap_or_else(|| panic!("{log}"));
    assert_eq!(line.level, "info");
    assert_eq!(
        line.message,
        "shared memory: 293KB per worker × 3 workers + 0B of bytes kept once = 880KB of 256MB"
    );
}

/// The startup log gives what the WebSocket connections it may hold
/// could take, at most and idle (decisions: *WebSockets and pub/sub*,
/// 14): `maximum × (about 6KB + state + buffer)`, and `maximum × 6KB`.
#[test]
fn the_startup_log_says_what_the_connections_could_take() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n\n[profiles.production.websockets]\nmaximum = 100\nbuffer = '1MB'\n",
        INDEX,
    );
    let server = start(dir.path());
    let log = server.stop();
    let line = lines(&log)
        .into_iter()
        .find(|line| line.message.starts_with("websockets: "))
        .unwrap_or_else(|| panic!("{log}"));
    assert_eq!(line.level, "info");
    assert_eq!(
        line.message,
        "websockets: up to 100, at most 103MB (600KB when idle)"
    );
}

/// `skate serve` under a limit on open files set with `ulimit -n`,
/// which no process can raise past.
fn serve_with_open_files(dir: &Path, limit: u64) -> std::process::Output {
    Command::new("sh")
        .arg("-c")
        .arg(format!("ulimit -n {limit} && exec \"$0\" \"$1\""))
        .arg(env!("CARGO_BIN_EXE_skate-serve"))
        .arg(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
        .wait_with_output()
        .unwrap()
}

/// The open files the profile needs, at its boundary: one below is
/// refused (E0735), naming the numbers and the lines that fix it;
/// exactly enough starts. 18 connections, 100 WebSockets and 50 event
/// streams, 4 files of each of the 2 workers' own and 32 of the
/// server's: 208. The check counts both tables: 207 would hold
/// the WebSockets alone (they'd need 158), and it's refused (decisions:
/// *WebSockets and pub/sub*, 14 and 30).
#[test]
fn refuses_to_start_with_too_few_open_files_and_starts_with_exactly_enough() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\nworkers = 2\nqueue = { capacity = 16, wait = '5s' }\nconnections = { maximum = 18, stall = '30s' }\n\n[profiles.production.websockets]\nmaximum = 100\n\n[profiles.production.eventStreams]\nmaximum = 50\n",
        INDEX,
    );
    let output = serve_with_open_files(dir.path(), 207);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    let at = stderr
        .find("error[E0735]")
        .unwrap_or_else(|| panic!("{stderr}"));
    let (diagnostic, rest) = stderr[at..].split_once("\n\n").unwrap();
    assert_eq!(
        diagnostic,
        "error[E0735]: the server needs 208 open files, and this process may open only 207
  │
  ├ note: Each connection is an open file: 18 for `server.connections.maximum`, 100 for `websockets.maximum`, 50 for `eventStreams.maximum`, 8 for what the 2 workers open themselves (4 each), and 32 for the server's own. The server already raised its own limit as far as the system allows, which is 207.
  ├ help: raise the limit where the server is started: `ulimit -n 208` in the shell or script that runs `skate serve`, or `LimitNOFILE=208` in the `[Service]` section of its systemd unit
  ╰ help: or hold fewer connections at once: there's room for 149 WebSockets and event streams in all
              [profiles.production.websockets]
              maximum = 99
              [profiles.production.eventStreams]
              maximum = 50"
    );
    assert!(
        rest.contains("not starting: the process may open too few files for the connections the profile allows"),
        "{rest}"
    );

    let mut child = Command::new("sh")
        .arg("-c")
        .arg("ulimit -n 208 && exec \"$0\" \"$1\"")
        .arg(env!("CARGO_BIN_EXE_skate-serve"))
        .arg(dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let started = lines
        .by_ref()
        .map_while(Result::ok)
        .any(|line| message(&line).starts_with("listening on "));
    let _ = child.kill();
    let _ = child.wait();
    assert!(started, "didn't start with exactly enough open files");
}

/// A soft limit below the need, under a hard one that allows it, is
/// raised by the server itself, which says so.
#[test]
fn a_soft_limit_on_open_files_below_the_need_is_raised() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\nworkers = 2\nqueue = { capacity = 16, wait = '5s' }\nconnections = { maximum = 18, stall = '30s' }\n\n[profiles.production.websockets]\nmaximum = 100\n\n[profiles.production.eventStreams]\nmaximum = 50\n",
        INDEX,
    );
    let mut child = Command::new("sh")
        .arg("-c")
        .arg("ulimit -S -n 150 && exec \"$0\" \"$1\"")
        .arg(env!("CARGO_BIN_EXE_skate-serve"))
        .arg(dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut log = Vec::new();
    for line in BufReader::new(child.stderr.take().unwrap())
        .lines()
        .map_while(Result::ok)
    {
        let listening = message(&line).starts_with("listening on ");
        log.push(message(&line).to_string());
        if listening {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    let raised = log
        .iter()
        .find(|line| line.starts_with("raised the limit on open files"))
        .unwrap_or_else(|| panic!("{log:#?}"));
    assert!(
        raised.starts_with("raised the limit on open files from 150 to ")
            && raised.ends_with(": the server needs up to 208"),
        "{raised}"
    );
    assert!(log.last().unwrap().starts_with("listening on "), "{log:#?}");
}

/// Four copies of the text are over a 1MB `[limits] shared`: the server
/// refuses to start, saying what they'd take and what to change.
#[test]
fn refuses_to_start_when_the_constants_take_more_than_shared() {
    let config = "[profiles.production.server]\naddress = '127.0.0.1:0'\nworkers = 4\n\n[profiles.production.limits]\nshared = '1MB'\n";
    let stderr = refused(config, BANNER);
    assert!(
        stderr.contains("error[E0720]: the top-level constants would take 1.2MB across 4 workers, more than `[limits] shared` allows (1MB)"),
        "{stderr}"
    );
    assert!(stderr.contains("`banner` in src/index.sk8"), "{stderr}");
    assert!(stderr.contains("shared = '2MB'"), "{stderr}");
    assert!(stderr.contains("workers = 3"), "{stderr}");
    assert!(!stderr.contains("listening on"), "{stderr}");

    // Three fit.
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        &config.replace("workers = 4", "workers = 3"),
        BANNER,
    );
    start(dir.path()).stop();

    // A built program's settings are built in: the fix says so.
    let dir = tempfile::tempdir().unwrap();
    project(dir.path(), config, BANNER);
    let file = build(dir.path());
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg(&file)
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("error[E0720]"), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "is built into {}: change the project's `skate.toml`, then build the program again with `skate build`",
            file.display()
        )),
        "{stderr}"
    );
}

/// Text of `length` characters held in a top-level constant: as many
/// bytes, as the memory count sees it.
fn huge_banner(length: &str) -> String {
    BANNER.replace("300_000", length)
}

/// Computing the top-level constants may take what `[limits] shared` gives
/// them, since they're kept under it: with `shared` at 1GB, a constant
/// of 1.2 billion characters stops at 1GB, not at a fixed 512MB, which
/// left `shared` past 512MB unreachable. The native refuses before it
/// allocates, so this costs no memory.
#[test]
fn computing_the_top_level_values_may_take_what_shared_allows() {
    let roomy = "[profiles.production.server]\naddress = '127.0.0.1:0'\nworkers = 1\n\n[profiles.production.limits]\nshared = '1GB'\n";
    let stderr = refused(roomy, &huge_banner("1_200_000_000"));
    assert!(
        stderr.contains("not starting: computing the top-level constants stopped: stopped when its values took more than 1 GB, the memory limit for a run"),
        "{stderr}"
    );
    assert!(
        stderr.contains("help: the memory limit for computing the top-level constants is `[limits] shared` (1GB), or 512MB if that's more. Keep less in the values, or raise `shared` under `[profiles.production.limits]` in `skate.toml`"),
        "{stderr}"
    );
    // Under a `shared` smaller than 512MB, the load still has 512MB:
    // what it makes on the way isn't all kept, and E0720 checks what is.
    let small = "[profiles.production.server]\naddress = '127.0.0.1:0'\nworkers = 1\n\n[profiles.production.limits]\nshared = '64MB'\n";
    let stderr = refused(small, &huge_banner("600_000_000"));
    assert!(
        stderr
            .contains("stopped when its values took more than 512 MB, the memory limit for a run"),
        "{stderr}"
    );
}

/// A Skate later than this one: a project naming it is refused.
fn later_skate() -> skate_config::SkateVersion {
    let running = skate_config::read_current_minor();
    skate_config::SkateVersion {
        minor: running.minor + 1,
        ..running
    }
}

/// Saves an upload under a name it makes and serves it back.
const UPLOADS: &str = "import @skate.http [Application, FormFile, Request, Response];
import @skate.http.status [Status];
import @skate.image [Image];
import @skate.io [FileError, FileReader, FileWriter, ReadError, WriteError];

type NewAvatar = { caption: string, picture: FormFile };

// Never the name the browser sent: one of the app's own.
constant save = (contents: bytes): Result<string, FileError | WriteError> => {
    constant name = `{bytes.generateRandom(16).toHex()}.png`;
    constant file = try FileWriter.open(`uploads/{name}`, 'create');
    defer file.close();
    try file.write(contents);
    try file.flush();
    return ok(name);
};

constant load = (path: string): Result<bytes, FileError | ReadError> => {
    constant file = try FileReader.open(path);
    defer file.close();
    return file.readAll();
};

constant upload = (request: Request, response: Response): Response => match (
    request.decodeForm(NewAvatar)
) {
    form: NewAvatar => match (Image.parse(form.picture.contents)) {
        image: Image => match (save(form.picture.contents)) {
            name: string => response.setJson(type { caption: string, clientName: string, name: string, width: integer }, {
                caption: form.caption,
                clientName: form.picture.clientName,
                name,
                width: image.width,
            }),
            else => response.setStatus(Status.internalServerError),
        },
        else => response.setStatus(Status.unprocessableContent),
    },
    else => response.setStatus(Status.badRequest),
};

constant respond = (request: Request, response: Response, context: {}): Response => {
    if (request.method == 'POST') {
        return upload(request, response);
    }
    constant path = request.url.path.slice(1, request.url.path.length);
    return match (load(path)) {
        data: bytes => response.setBody(data, 'image/png'),
        else => response.setStatus(Status.notFound),
    };
};

export constant app = Application.create(onRequest = respond, context = {});
";

/// A one-pixel PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5, 0x1c, 0x0c,
    0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0x00, 0x00,
    0x00, 0x06, 0x00, 0x02, 0x30, 0x81, 0xd0, 0x2f, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44,
    0xae, 0x42, 0x60, 0x82,
];

/// A multipart POST of a caption and a file, as a browser sends one.
fn upload_request(file_name: &str, contents: &[u8]) -> Vec<u8> {
    let body = [
        &b"--b0und\r\ncontent-disposition: form-data; name=\"caption\"\r\n\r\nA cat\r\n"[..],
        format!("--b0und\r\ncontent-disposition: form-data; name=\"picture\"; filename=\"{file_name}\"\r\ncontent-type: image/png\r\n\r\n").as_bytes(),
        contents,
        b"\r\n--b0und--\r\n",
    ]
    .concat();
    [
        format!(
            "POST /avatar HTTP/1.1\r\nHost: t\r\nContent-Type: multipart/form-data; boundary=b0und\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .as_bytes(),
        &body,
    ]
    .concat()
}

/// Makes a temporary folder, puts a file in it, and answers with its
/// path and what the request saw there.
const TEMPORARY: &str = "import @skate.http [Application, Request, Response];
import @skate.io [File, FileDetails];

constant respond = (request: Request, response: Response, context: {}): Response => {
    constant folder = File.createTemporaryFolder('scratch') ?? panic('made');
    File.write(`{folder}/work.txt`, bytes('working'), 'create') ?? panic('written');
    constant seen = match (File.inspect(`{folder}/work.txt`)) {
        found: FileDetails => found.kind,
        else => 'nothing',
    };
    return response.setText(`{folder} {seen}`);
};

export constant app = Application.create(onRequest = respond, context = {});
";

/// A server's request-scoped temporary folder is there while the
/// request runs and gone once its response is made, with what's in it;
/// each request gets its own.
// describes: "@skate.io.sk8"
#[test]
fn a_requests_temporary_folder_is_removed_at_its_response() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[files]\nwrite = ['scratch/']\n\n[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        TEMPORARY,
    );
    std::fs::create_dir(dir.path().join("scratch")).unwrap();
    let server = start(dir.path());
    let mut made = Vec::new();
    for _ in 0..2 {
        let (status, body) = server.get("/");
        assert_eq!(status, 200, "{body}");
        let (folder, seen) = body.split_once(' ').expect("a path and a kind");
        assert!(folder.starts_with("scratch/skate-"), "{body}");
        assert_eq!(seen, "file");
        made.push(folder.to_string());
    }
    assert_ne!(made[0], made[1]);
    assert_eq!(
        std::fs::read_dir(dir.path().join("scratch"))
            .unwrap()
            .count(),
        0
    );
}

/// An upload over a real socket: the multipart body is read, the PNG in
/// it parses, it's saved under a name the app made (not the path the
/// browser sent) and served back byte for byte. A body over
/// `limits.body` is still refused with 413 before the app runs, and
/// logged.
#[test]
fn an_upload_is_saved_under_its_own_name_and_served_back() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[files]\nwrite = ['uploads/']\n\n[profiles.production.server]\naddress = '127.0.0.1:0'\n[profiles.production.limits]\nbody = '1KB'\n",
        UPLOADS,
    );
    std::fs::create_dir(dir.path().join("uploads")).unwrap();
    let server = start(dir.path());
    let reply = server.raw(&upload_request("../../etc/passwd", PNG));
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    let json: serde_json::Value =
        serde_json::from_str(reply.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(json["caption"], "A cat");
    assert_eq!(json["clientName"], "../../etc/passwd");
    assert_eq!(json["width"], 1);
    let name = json["name"].as_str().unwrap();
    assert_eq!(
        name.len(),
        "0123456789abcdef0123456789abcdef.png".len(),
        "{name}"
    );
    let saved: Vec<_> = std::fs::read_dir(dir.path().join("uploads"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(saved, [name.to_string()]);
    let served = server.raw_bytes(
        format!("GET /uploads/{name} HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n").as_bytes(),
    );
    let at = served.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    assert!(served.starts_with(b"HTTP/1.1 200"));
    assert_eq!(&served[at..], PNG);

    let too_big = server.raw(&upload_request("big.png", &[0xff; 2000]));
    assert!(too_big.starts_with("HTTP/1.1 413"), "{too_big}");
    let log = server.log_with(&["POST /avatar 413 "]);
    let line = refusal(&log, "POST /avatar 413 _ms: ");
    assert_eq!(
        without_duration(&line.message),
        "POST /avatar 413 _ms: the body is over limits.body (1KB)"
    );
    server.stop();
}

/// `skate serve` refuses a profile with no `[http] hosts` (E0779): the
/// built-in `production`, and a profile the file declares, each with the
/// lines to write. `development` lists this machine's names itself
/// (`skate-config`'s tests).
// describes: "tools/skate-toml/http#hosts"
#[test]
fn a_profile_without_hosts_is_refused() {
    let stderr = refused(
        "[http]\nhosts = []\n\n[profiles.production.server]\naddress = '127.0.0.1:0'\n",
        INDEX,
    );
    assert!(
        stderr.contains("not starting: profile `production` can't be served with these settings"),
        "{stderr}"
    );
    assert!(
        stderr.contains("error[E0779]: profile `production` lists no host names in `[http] hosts`, and the server answers only those it lists"),
        "{stderr}"
    );
    assert!(
        stderr.contains("[http]\n              hosts = ['example.com', 'www.example.com']"),
        "{stderr}"
    );
    let stderr = refused_with(
        &["--profile", "qa"],
        &format!("[http]\nhosts = []\n\n{QA}"),
        INDEX,
    );
    assert!(
        stderr.contains("error[E0779]: profile `qa` lists no host names"),
        "{stderr}"
    );
    assert!(stderr.contains("[profiles.qa.http]"), "{stderr}");
}

/// `skate serve` refuses limits that couldn't hold the body they allow
/// (E0780), naming both settings: a `body` over `memory`, and `bodies`
/// under `body`. At exactly `memory` and `bodies` it starts.
// describes: "tools/skate-toml/limits#bodies", "tools/skate-toml/limits#body"
#[test]
fn a_body_the_other_limits_can_t_hold_is_refused() {
    let stderr = refused(
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n[profiles.production.limits]\nbody = '2MB'\nmemory = '1MB'\nbodies = '1MB'\n",
        INDEX,
    );
    assert!(
        stderr.contains("error[E0780]: profile `production`'s `limits.body` ('2MB') is more than its `limits.memory` ('1MB')"),
        "{stderr}"
    );
    assert!(
        stderr.contains("error[E0780]: profile `production`'s `limits.bodies` ('1MB') is less than its `limits.body` ('2MB')"),
        "{stderr}"
    );
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n[profiles.production.limits]\nbody = '1MB'\nmemory = '1MB'\nbodies = '1MB'\n",
        INDEX,
    );
    start(dir.path()).stop();
}

/// A request's body counts under its `limits.memory`, as a value the
/// request made: a body of 1MB stops a request allowed 1MB, whose own
/// values come on top, and is answered under 2MB.
// describes: "tools/request-lifecycle#bodies"
#[test]
fn a_body_counts_under_the_request_s_memory() {
    let body = "b".repeat(1 << 20);
    for (memory, status) in [("1MB", "HTTP/1.1 500"), ("2MB", "HTTP/1.1 200")] {
        let dir = tempfile::tempdir().unwrap();
        project(
            dir.path(),
            &format!(
                "[profiles.production.server]\naddress = '127.0.0.1:0'\n[profiles.production.limits]\nbody = '1MB'\nmemory = '{memory}'\n"
            ),
            INDEX,
        );
        let server = start(dir.path());
        let answer = server.raw(
            format!(
                "POST /upload HTTP/1.1\r\nHost: t\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        );
        assert!(answer.starts_with(status), "{memory}: {answer}");
        server.stop();
    }
}

/// Keeps a worker busy for a span, since Skate code never sleeps, and
/// changes its own limits with `setLimits` on some paths.
const LIMITED: &str = "import @skate.http [Application, Request, Response];
import @skate.lock [Lock];
import @skate.process [setLimits];
import @skate.timestamp [Duration, Timestamp];

// Keeps the worker busy for `milliseconds`.
constant spin = (milliseconds: integer): integer => {
    constant until = Timestamp.now() + Duration.fromMilliseconds(milliseconds);
    mutable turns = 0;
    while (Timestamp.now() < until) {
        turns = turns + 1;
    }
    return turns;
};

constant respond = (request: Request, response: Response, context: {}): Result<Response, Error> => {
    constant path = request.url.path;
    mutable size = 0;
    if (path == '/slow') {
        spin(1500);
    } else if (path == '/raised') {
        setLimits(time = Duration.fromSeconds(3));
        spin(1500);
    } else if (path == '/past') {
        setLimits(time = Duration.fromMinutes(1));
    } else if (path == '/lowered') {
        setLimits(time = Duration.fromMilliseconds(200));
        spin(600);
    } else if (path == '/late') {
        spin(700);
        setLimits(time = Duration.fromMilliseconds(1200));
        spin(700);
    } else if (path == '/big') {
        size = ''.padEnd(4_000_000, '=').length;
    } else if (path == '/bigger') {
        setLimits(memory = 8_000_000);
        size = ''.padEnd(4_000_000, '=').length;
    } else if (path == '/hungry') {
        setLimits(memory = 512_000_000);
    } else if (path == '/locked') {
        constant lock = try Lock.acquire('report', Duration.fromSeconds(0));
        defer lock.release();
        setLimits(time = Duration.fromMilliseconds(500));
        setLimits(time = Duration.fromSeconds(2));
    }
    return ok(response.setText(`{path} {size}`));
};

export constant app = Application.create(
    onRequest = (request, response, context) =>
        respond(request, response, context).catch((error) => ok(response.answer(error))),
    context = {},
);
";

/// The log's lines for the request to `path`, without the time and
/// duration, and trimmed: `GET /slow 500 _ms: stopped after 1 s, …`,
/// then its detail. The busy loop's own place in the trace, and the
/// `onRequest` wrapper's, are left out: where the loop is when the
/// clock is read varies.
fn request_log(log: &str, path: &str) -> Vec<String> {
    let all = lines(log);
    let Some(first) = all
        .iter()
        .find(|line| line.message.starts_with(&format!("GET {path} ")))
    else {
        panic!("no line for {path}:\n{log}");
    };
    request_lines(log, &first.reference)
        .iter()
        .map(|line| without_duration(line.message.trim()))
        .filter(|line| !line.starts_with("at spin ") && !line.starts_with("at app#"))
        .collect()
}

// describes: "@skate.process.sk8", "tools/skate-toml/limits#time", "tools/skate-toml/limits#memory"
/// With `{ default, maximum }`, a request starts at the default and
/// `setLimits` raises its own up to the maximum: what would have run out
/// of time or memory finishes. Asking past the maximum panics at the
/// call with the line to write; lowering stops a request sooner; the
/// clock counts from when the request started (raised to 1.2s after
/// 0.7s, it stops at 1.2s, not 1.9s); a lock held refuses more time but
/// not less. A request stopped by a limit is logged with how to give it
/// more.
#[test]
fn a_request_changes_its_own_limits_up_to_the_maximum() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\nworkers = 2\n\n[profiles.production.limits]\ntime = { default = '1s', maximum = '3s' }\nmemory = { default = '2MB', maximum = '16MB' }\nbody = '1MB'\n",
        LIMITED,
    );
    let server = start(dir.path());
    assert_eq!(server.get("/slow").0, 500);
    assert_eq!(server.get("/raised"), (200, "/raised 0".to_string()));
    assert_eq!(server.get("/past").0, 500);
    assert_eq!(server.get("/lowered").0, 500);
    assert_eq!(server.get("/late").0, 500);
    assert_eq!(server.get("/big").0, 500);
    assert_eq!(server.get("/bigger"), (200, "/bigger 4000000".to_string()));
    assert_eq!(server.get("/hungry").0, 500);
    assert_eq!(server.get("/locked").0, 500);
    let log = server.stop();
    let time_help = "help: if this is meant to take longer, start its handler with `setLimits(time = Duration.fromSeconds(3))` from `@skate.process`: `[profiles.production.limits]` lets a request ask for up to 3s (`maximum`). To let it ask for more, raise `maximum` there";
    assert_eq!(
        request_log(&log, "/slow"),
        [
            "GET /slow 500 _ms: stopped after 1 s, the time limit for a run",
            "at respond (src/index.sk8:20:9)",
            time_help,
        ]
    );
    assert_eq!(
        request_log(&log, "/past"),
        [
            "GET /past 500 _ms: `setLimits` asked for 1m of time, but the `production` profile allows at most 3s: to allow it, write `time = { default = '1s', maximum = '1m' }` under `[profiles.production.limits]` in `skate.toml`. Each request still starts with 1s, and only one that calls `setLimits` gets more",
            "at respond (src/index.sk8:25:9)",
        ]
    );
    assert_eq!(
        request_log(&log, "/lowered"),
        [
            "GET /lowered 500 _ms: stopped after 200 ms, the time limit for a run",
            "at respond (src/index.sk8:28:9)",
            time_help,
        ]
    );
    assert_eq!(
        request_log(&log, "/late"),
        [
            "GET /late 500 _ms: stopped after 1.2 s, the time limit for a run",
            "at respond (src/index.sk8:32:9)",
            time_help,
        ]
    );
    assert_eq!(
        request_log(&log, "/big"),
        [
            "GET /big 500 _ms: stopped when its values took more than 2 MB, the memory limit for a run",
            "at respond (src/index.sk8:34:19)",
            "help: if this is meant to take more memory, start its handler with `setLimits(memory = 16_777_216)` from `@skate.process`: `[profiles.production.limits]` lets a request ask for up to 16MB (`maximum`). To let it ask for more, raise `maximum` there",
        ]
    );
    assert_eq!(
        request_log(&log, "/hungry"),
        [
            "GET /hungry 500 _ms: `setLimits` asked for 512000000 bytes of memory (489MB), but the `production` profile allows at most 16MB: to allow it, write `memory = { default = '2MB', maximum = '489MB' }` under `[profiles.production.limits]` in `skate.toml`. Each request still starts with 2MB, and only one that calls `setLimits` gets more",
            "at respond (src/index.sk8:39:9)",
        ]
    );
    // Lowering with the lock held (line 43) is allowed; raising past
    // where its lease was set (line 44) isn't.
    assert_eq!(
        request_log(&log, "/locked"),
        [
            "GET /locked 500 _ms: `setLimits` can't give this run more time while it holds the lock on `report`: the lock's lease was set from the time the run had when it took it. Call `setLimits` before `Lock.acquire`",
            "at respond (src/index.sk8:44:9)",
        ]
    );
}

// describes: "tools/skate-toml/limits#time", "tools/skate-toml/limits#memory"
/// One value is the default and the maximum both: a request can't
/// raise it but can lower it, and the help for one that ran out says
/// what to write.
#[test]
fn a_single_limit_can_only_be_lowered() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[profiles.production.server]\naddress = '127.0.0.1:0'\n\n[profiles.production.limits]\ntime = '1s'\nmemory = '2MB'\nbody = '1MB'\n",
        LIMITED,
    );
    let server = start(dir.path());
    assert_eq!(server.get("/raised").0, 500);
    assert_eq!(server.get("/slow").0, 500);
    assert_eq!(server.get("/lowered").0, 500);
    assert_eq!(server.get("/bigger").0, 500);
    assert_eq!(server.get("/big").0, 500);
    let log = server.stop();
    assert_eq!(
        request_log(&log, "/raised"),
        [
            "GET /raised 500 _ms: `setLimits` asked for 3s of time, but the `production` profile allows at most 1s: to allow it, write `time = { default = '1s', maximum = '3s' }` under `[profiles.production.limits]` in `skate.toml`. Each request still starts with 1s, and only one that calls `setLimits` gets more",
            "at respond (src/index.sk8:22:9)",
        ]
    );
    assert_eq!(
        request_log(&log, "/slow"),
        [
            "GET /slow 500 _ms: stopped after 1 s, the time limit for a run",
            "at respond (src/index.sk8:20:9)",
            "help: if this is meant to take longer, start its handler with `setLimits(time = Duration.fromSeconds(2))` from `@skate.process`, and allow it in `skate.toml`, keeping 1s for everything else:",
            "[profiles.production.limits]",
            "time = { default = '1s', maximum = '2s' }",
        ]
    );
    assert_eq!(
        request_log(&log, "/lowered")[0],
        "GET /lowered 500 _ms: stopped after 200 ms, the time limit for a run"
    );
    assert_eq!(
        request_log(&log, "/bigger")[0],
        "GET /bigger 500 _ms: `setLimits` asked for 8000000 bytes of memory (7.7MB), but the `production` profile allows at most 2MB: to allow it, write `memory = { default = '2MB', maximum = '8MB' }` under `[profiles.production.limits]` in `skate.toml`. Each request still starts with 2MB, and only one that calls `setLimits` gets more"
    );
    assert_eq!(
        request_log(&log, "/big")[2..],
        [
            "help: if this is meant to take more memory, start its handler with `setLimits(memory = 4_194_304)` from `@skate.process`, and allow it in `skate.toml`, keeping 2MB for everything else:",
            "[profiles.production.limits]",
            "memory = { default = '2MB', maximum = '4MB' }",
        ]
    );
}
