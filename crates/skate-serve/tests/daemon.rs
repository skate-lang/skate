//! `skate serve -d` and the commands for a running server (decisions:
//! *Daemon mode and server control*): the real program against a project
//! in a temporary directory. Every test that may start a server holds a
//! [`Cleanup`] first, which kills whatever is still running from that
//! directory when the test ends, however it ends.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

/// Answers with the request's path.
const INDEX: &str = "import @skate.http [Request, Response];

export constant main = (
    request: Request,
    response: Response,
): Response => response.setJson(request.url.path);
";

/// The `[daemon]` table the tests run with: files beside `skate.toml`.
const DAEMON: &str = "[profiles.production.daemon]\npidFile = 'app.pid'\nlogFile = 'app.log'\n";

/// A project in a new temporary directory, listening on a free port.
/// `config` is the rest of `skate.toml`.
struct Project {
    dir: tempfile::TempDir,
    port: u16,
}

impl Project {
    fn new(config: &str, index: &str) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let port = free_port();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("skate.toml"),
            format!(
                "[project]\nskate = '{}'\n\n[profiles.production.server]\naddress = '127.0.0.1:{port}'\n\n{config}",
                skate_config::toolchain()
            ),
        )
        .unwrap();
        std::fs::write(dir.path().join("src/index.sk8"), index).unwrap();
        Project { dir, port }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// `skate serve` with `args`, then the project. Started from the
    /// system's temporary directory, so nothing depends on where the
    /// tests run.
    fn serve(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .args(args)
            .arg(self.path())
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap()
    }

    /// `skate serve -d`, expecting it to start: the server's process id.
    fn start(&self) -> u32 {
        let output = self.serve(&["-d"]);
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let started = stderr
            .split("started in the background as process ")
            .nth(1)
            .unwrap_or_else(|| panic!("no startup line:\n{stderr}"));
        let (pid, rest) = started.split_once(", listening on ").unwrap();
        assert!(
            rest.starts_with(&format!("http://127.0.0.1:{}; its log is ", self.port)),
            "{stderr}"
        );
        assert!(
            rest.contains(&self.file("app.log").display().to_string()),
            "{stderr}"
        );
        pid.parse().unwrap()
    }

    /// A GET, answered: the status and the body.
    fn get(&self, target: &str) -> (u16, String) {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", self.port)).unwrap();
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

    fn log(&self) -> String {
        std::fs::read_to_string(self.file("app.log")).unwrap_or_default()
    }
}

/// A port nothing listens on, just now.
fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Kills every process started from the project's directory when it's
/// dropped: a test that fails half-way leaves no server behind. The
/// directory is unique, and every `skate serve` here is given it, so it's
/// on the command line of each server and of nothing else.
struct Cleanup(PathBuf);

impl Cleanup {
    fn of(project: &Project) -> Cleanup {
        Cleanup(project.path().to_path_buf())
    }

    /// The processes still running from the directory.
    fn running(&self) -> Vec<String> {
        let output = Command::new("pgrep")
            .args(["-f", &self.0.display().to_string()])
            .output()
            .unwrap();
        text(&output.stdout).lines().map(str::to_string).collect()
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = Command::new("pkill")
            .args(["-KILL", "-f", &self.0.display().to_string()])
            .status();
    }
}

/// Waits up to five seconds for `done`.
fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timed out waiting: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether a process with this id exists.
fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

fn signal(name: &str, pid: u32) {
    let status = Command::new("kill")
        .args([&format!("-{name}"), &pid.to_string()])
        .status()
        .unwrap();
    assert!(status.success());
}

/// `-d` returns once the server is serving, so the first request after it
/// is answered; the server holds its pid file with its own id, and its
/// log starts with the settings it runs under.
#[test]
fn the_server_is_serving_when_dash_d_returns() {
    let project = Project::new(DAEMON, INDEX);
    let _cleanup = Cleanup::of(&project);
    let pid = project.start();
    assert_eq!(project.get("/first"), (200, "\"/first\"".to_string()));
    assert_eq!(
        std::fs::read_to_string(project.file("app.pid")).unwrap(),
        format!("{pid}\n")
    );
    assert!(alive(pid));
    let log = project.log();
    let lines: Vec<&str> = log.lines().map(|line| line.get(46..).unwrap()).collect();
    assert_eq!(
        lines[0],
        format!(
            "settings from {}, profile `production`; working directory {}",
            project.file("skate.toml").display(),
            project.path().display()
        )
    );
    let listening = format!("listening on http://127.0.0.1:{} (", project.port);
    assert!(
        lines.iter().any(|line| line.starts_with(&listening)),
        "{log}"
    );
    // Logs only to the file: the log file is the server's standard
    // error, and it's made readable by its owner and group only.
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(project.file("app.log"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o007, 0, "{mode:o}");
    signal("TERM", pid);
    eventually("the server to stop", || !alive(pid));
}

/// A project that doesn't compile, or a top-level value that fails, or an
/// address in use: `-d` fails, saying why as the foreground would, and
/// leaves no server and no pid file behind.
#[test]
fn a_server_that_cant_start_is_reported_where_it_was_started() {
    let project = Project::new(DAEMON, "export constant count: integer = 'three';\n");
    let cleanup = Cleanup::of(&project);
    let output = project.serve(&["-d"]);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("error[E0304]"), "{stderr}");
    assert!(
        stderr.contains("not starting: the project has errors"),
        "{stderr}"
    );
    assert!(!project.file("app.pid").exists());
    assert_eq!(cleanup.running(), Vec::<String>::new());

    // A failure in the server itself, after it was forked: the terminal
    // and the log both say why.
    let project = Project::new(
        DAEMON,
        &format!("export constant port: integer = panic('no port configured');\n{INDEX}"),
    );
    let cleanup = Cleanup::of(&project);
    let output = project.serve(&["-d"]);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    let refusal = "not starting: computing the top-level values stopped: no port configured";
    assert!(stderr.contains(refusal), "{stderr}");
    assert!(stderr.contains("at port (src/index.sk8:1:33)"), "{stderr}");
    let log = project.log();
    assert!(log.contains(refusal), "{log}");
    assert!(log.contains("at port (src/index.sk8:1:33)"), "{log}");
    assert!(!project.file("app.pid").exists());
    assert_eq!(cleanup.running(), Vec::<String>::new());

    // The address is in use.
    let project = Project::new(DAEMON, INDEX);
    let cleanup = Cleanup::of(&project);
    let _taken = std::net::TcpListener::bind(("127.0.0.1", project.port)).unwrap();
    let output = project.serve(&["-d"]);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "not starting: couldn't listen on 127.0.0.1:{}: ",
            project.port
        )),
        "{stderr}"
    );
    assert!(
        stderr.contains("Another server is listening there: stop it, or give this profile another `address` under `[profiles.production.server]` in skate.toml"),
        "{stderr}"
    );
    assert!(!project.file("app.pid").exists());
    assert_eq!(cleanup.running(), Vec::<String>::new());
}

/// The pid file is locked for the server's life: a second server with
/// the same file refuses, naming the first.
#[test]
fn a_second_server_with_the_same_pid_file_refuses() {
    let project = Project::new(DAEMON, INDEX);
    let cleanup = Cleanup::of(&project);
    let pid = project.start();
    // What the other tests find none of when a server didn't start.
    assert_eq!(cleanup.running(), [pid.to_string()]);
    let output = project.serve(&["-d"]);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "not starting: process {pid} is already running with this profile's pid file, {}. Stop it with `skate serve stop {}`, or give this profile a `pidFile` of its own",
            project.file("app.pid").display(),
            project.path().display()
        )),
        "{stderr}"
    );
    // In the foreground too, and the first is untouched.
    let output = project.serve(&[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains(&format!("process {pid} is already running")));
    assert_eq!(
        std::fs::read_to_string(project.file("app.pid")).unwrap(),
        format!("{pid}\n")
    );
    assert_eq!(project.get("/still"), (200, "\"/still\"".to_string()));
    assert_eq!(cleanup.running(), [pid.to_string()]);
}

/// A pid file nobody holds was left by a server that's gone: the next
/// one takes it over, and says so.
#[test]
fn a_stale_pid_file_is_replaced() {
    let project = Project::new(DAEMON, INDEX);
    let _cleanup = Cleanup::of(&project);
    std::fs::write(project.file("app.pid"), "999999\n").unwrap();
    let output = project.serve(&["-d"]);
    let stderr = text(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "replacing the pid file {}, left by process 999999, which isn't running",
            project.file("app.pid").display()
        )),
        "{stderr}"
    );
    let pid: u32 = stderr
        .split("started in the background as process ")
        .nth(1)
        .and_then(|rest| rest.split(',').next())
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(project.file("app.pid")).unwrap(),
        format!("{pid}\n")
    );
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .args(["stop"])
        .arg(project.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
}

/// `status` says whether the server is running, for people and as JSON,
/// with LSB's exit codes: 0 running, 3 not.
#[test]
fn status_says_whether_the_server_is_running() {
    let project = Project::new(DAEMON, INDEX);
    let _cleanup = Cleanup::of(&project);
    let status = |format: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg("status")
            .args(format)
            .arg(project.path())
            .output()
            .unwrap();
        (
            output.status.code(),
            text(&output.stdout),
            text(&output.stderr),
        )
    };
    let pid_file = project.file("app.pid").display().to_string();
    let (code, stdout, stderr) = status(&[]);
    assert_eq!(code, Some(3), "{stderr}");
    assert_eq!(
        stdout,
        format!(
            "not running    there's no pid file, so no server holds it\nprofile        production\naddress        127.0.0.1:{}\npid file       {pid_file}\n",
            project.port
        )
    );
    let (code, stdout, _) = status(&["--format", "json"]);
    assert_eq!(code, Some(3));
    let document: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(
        document,
        serde_json::json!({
            "schemaVersion": 1,
            "diagnostics": [],
            "server": {
                "running": false,
                "pid": null,
                "since": null,
                "profile": "production",
                "address": format!("127.0.0.1:{}", project.port),
                "pidFile": pid_file,
            }
        })
    );

    let before = jiff::Timestamp::now();
    let pid = project.start();
    let (code, stdout, stderr) = status(&[]);
    assert_eq!(code, Some(0), "{stderr}");
    let (first, rest) = stdout.split_once('\n').unwrap();
    let since = first
        .strip_prefix(&format!("running        process {pid}, since "))
        .unwrap_or_else(|| panic!("{stdout}"));
    let since: jiff::Timestamp = since.parse().unwrap();
    // To the second, written as the server started.
    assert!(since.as_second() >= before.as_second(), "{since} {before}");
    assert!(since <= jiff::Timestamp::now(), "{since}");
    assert_eq!(
        rest,
        format!(
            "profile        production\naddress        127.0.0.1:{}\npid file       {pid_file}\n",
            project.port
        )
    );
    let (code, stdout, _) = status(&["--format", "json"]);
    assert_eq!(code, Some(0));
    let document: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(document["server"]["running"], true);
    assert_eq!(document["server"]["pid"], pid);
    assert_eq!(document["server"]["since"], since.to_string());
    assert_eq!(document["server"]["pidFile"], pid_file);

    // A pid file left by a server that's gone isn't a running server.
    signal("KILL", pid);
    eventually("the server to die", || !alive(pid));
    let (code, stdout, _) = status(&[]);
    assert_eq!(code, Some(3));
    assert!(
        stdout.starts_with(&format!(
            "not running    the pid file names process {pid}, which stopped without removing it\n"
        )),
        "{stdout}"
    );
}

/// `stop` sends SIGTERM and waits until the server has gone, and the pid
/// file with it; stopping a server that isn't running succeeds.
#[test]
fn stop_stops_the_server_and_removes_its_pid_file() {
    let project = Project::new(DAEMON, INDEX);
    let _cleanup = Cleanup::of(&project);
    let pid = project.start();
    let stop = || {
        Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg("stop")
            .arg(project.path())
            .output()
            .unwrap()
    };
    let output = stop();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stderr), format!("stopped process {pid}\n"));
    // Gone when `stop` returns: no waiting here.
    assert!(!alive(pid));
    assert!(!project.file("app.pid").exists());
    let log = project.log();
    assert!(log.contains("shutting down\n"), "{log}");
    assert!(log.ends_with("stopped\n"), "{log}");

    let output = stop();
    assert!(output.status.success());
    assert_eq!(
        text(&output.stderr),
        format!(
            "not running: there's no pid file {}, so there's nothing to stop\n",
            project.file("app.pid").display()
        )
    );
}

/// SIGUSR1 opens the log file again: once rotation has moved it away,
/// new entries go to a new file at `logFile`, and none to the old one.
#[test]
fn sigusr1_opens_the_log_file_again() {
    let project = Project::new(
        &format!("{DAEMON}\n[profiles.production.log]\nrequests = true\n"),
        INDEX,
    );
    let _cleanup = Cleanup::of(&project);
    let pid = project.start();
    project.get("/before");
    std::fs::rename(project.file("app.log"), project.file("app.log.1")).unwrap();
    signal("USR1", pid);
    eventually("a new log file", || project.file("app.log").exists());
    project.get("/after");
    eventually("the request's entry", || {
        project.log().contains("GET /after")
    });
    let old = std::fs::read_to_string(project.file("app.log.1")).unwrap();
    assert!(old.contains("GET /before 200"), "{old}");
    assert!(!old.contains("/after"), "{old}");
    let new = project.log();
    let messages: Vec<&str> = new.lines().map(|line| line.get(46..).unwrap()).collect();
    assert_eq!(
        messages[0],
        format!(
            "opened the log file {} again (SIGUSR1)",
            project.file("app.log").display()
        )
    );
    assert!(messages[1].starts_with("GET /after 200 "), "{new}");
    assert_eq!(messages.len(), 2, "{new}");
}

/// A profile that names a pid file has it in the foreground too, with
/// the server's own id, and it's gone once the server stops.
#[test]
fn the_foreground_writes_and_removes_the_pid_file() {
    let project = Project::new("[profiles.production.daemon]\npidFile = 'app.pid'\n", INDEX);
    let _cleanup = Cleanup::of(&project);
    let mut child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg(project.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid_file = project.file("app.pid");
    eventually("the pid file", || {
        std::fs::read_to_string(&pid_file).is_ok_and(|text| text.ends_with('\n'))
    });
    assert_eq!(
        std::fs::read_to_string(&pid_file).unwrap(),
        format!("{}\n", child.id())
    );
    eventually("the server to listen", || {
        std::net::TcpStream::connect(("127.0.0.1", project.port)).is_ok()
    });
    signal("TERM", child.id());
    assert!(child.wait().unwrap().success());
    assert!(!pid_file.exists());
}

/// `-d` with no `[daemon]` files, and `stop` and `status` with no pid
/// file, are refused with the lines to add (E0722).
#[test]
fn the_daemon_files_are_asked_for_with_the_lines_to_add() {
    let project = Project::new("", INDEX);
    let _cleanup = Cleanup::of(&project);
    let output = project.serve(&["-d"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr);
    let name = project
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(
        stderr.starts_with(&format!(
            "error[E0722]: `skate serve -d` needs a pid file and a log file, and profile `production` names neither
  │
  ├ note: A server in the background has no terminal: it writes its log to `logFile`, and its process id to `pidFile`, where `skate serve stop` and `skate serve status` find it.
  ╰ help: add them to skate.toml (these relative paths start at the working directory, {}):
              [profiles.production.daemon]
              pidFile = '{name}.pid'
              logFile = '{name}.log'
",
            project.path().display()
        )),
        "{stderr}"
    );
    assert!(
        stderr.contains("not starting: the profile names no files for a server in the background"),
        "{stderr}"
    );
    // The lines it gives are lines that work.
    let mut config = std::fs::read_to_string(project.file("skate.toml")).unwrap();
    config.push_str(&format!(
        "\n[profiles.production.daemon]\npidFile = '{name}.pid'\nlogFile = '{name}.log'\n"
    ));
    std::fs::write(project.file("skate.toml"), config).unwrap();
    let output = project.serve(&["-d"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(project.get("/"), (200, "\"/\"".to_string()));
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg("stop")
        .arg(project.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));

    // One file named, the other asked for under the same heading.
    let project = Project::new("[profiles.production.daemon]\npidFile = 'app.pid'\n", INDEX);
    let output = project.serve(&["-d"]);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("error[E0722]: `skate serve -d` needs a pid file and a log file, and profile `production` names no `logFile`"),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!(
            "help: add it under `[profiles.production.daemon]`, beside `pidFile` (these relative paths start at the working directory, {}):\n              logFile = '",
            project.path().display()
        )),
        "{stderr}"
    );

    for command in ["stop", "status"] {
        let project = Project::new("", INDEX);
        let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .arg(command)
            .arg(project.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let stderr = text(&output.stderr);
        assert!(
            stderr.starts_with(&format!(
                "error[E0722]: `skate serve {command}` finds the server through its pid file, and profile `production` names none"
            )),
            "{stderr}"
        );
        assert!(
            stderr.contains("[profiles.production.daemon]\n"),
            "{stderr}"
        );
    }
}

/// `reload` is reserved, and refuses until it's built, saying how to
/// restart instead; the profile and project it was given are in the fix.
#[test]
fn reload_refuses_until_it_is_built() {
    let project = Project::new(DAEMON, INDEX);
    let path = project.path().display();
    // The profile before the command or after it.
    for args in [["reload", "--profile", "qa"], ["--profile", "qa", "reload"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .args(args)
            .arg(project.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(
            text(&output.stderr),
            format!(
                "error: `skate serve reload` isn't built yet: this version of Skate can't reload a running server. To pick up a change, restart it: `skate serve stop --profile qa {path}`, then `skate serve -d --profile qa {path}`\n"
            )
        );
    }
}

/// The commands' names are reserved: in a folder holding a project named
/// like one, the bare command is refused as ambiguous, and `./stop`
/// serves the project.
#[test]
fn a_project_named_like_a_command_is_written_with_a_path() {
    let parent = tempfile::tempdir().unwrap();
    std::fs::create_dir(parent.path().join("stop")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg("stop")
        .current_dir(parent.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        text(&output.stderr),
        "error: `skate serve stop` could mean two things here: `stop` is a command of `skate serve`, and there's also a folder named `stop` in this directory. To serve that project, write `skate serve ./stop`; to stop the server of the project here, name it: `skate serve stop skate.toml`\n"
    );
    // Before the command, a project or `-d` is refused, never guessed at.
    for (args, says) in [
        (
            ["app", "stop"],
            "error: the project goes after the command: `skate serve stop app`\n",
        ),
        (
            ["-d", "stop"],
            "error: `-d` starts a server in the background, and `skate serve stop` doesn't take it: run `skate serve stop`\n",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
            .args(args)
            .current_dir(parent.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(text(&output.stderr), says);
    }
    // `./stop` is the project: here, one with no `skate.toml`.
    let output = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg("./stop")
        .current_dir(parent.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        text(&output.stderr).contains("not starting: couldn't read ./stop/skate.toml"),
        "{}",
        text(&output.stderr)
    );
}

/// Reloading isn't built: until it is, SIGHUP to a server in the
/// background is answered in its log, with the commands that restart it,
/// and the server goes on serving rather than dying of the signal.
#[test]
fn sighup_is_answered_with_a_warning_until_reload_is_built() {
    let project = Project::new(DAEMON, INDEX);
    let _cleanup = Cleanup::of(&project);
    let pid = project.start();
    signal("HUP", pid);
    eventually("the warning", || project.log().contains("ignoring SIGHUP"));
    let path = project.path().display();
    assert!(
        project.log().contains(&format!(
            "ignoring SIGHUP: reloading isn't built yet, so the server goes on with the code and settings it started with. To pick up a change, restart it: `skate serve stop {path}`, then `skate serve -d {path}`\n"
        )),
        "{}",
        project.log()
    );
    assert!(alive(pid));
    assert_eq!(project.get("/after"), (200, "\"/after\"".to_string()));
}
