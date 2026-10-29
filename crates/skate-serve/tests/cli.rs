//! `skate serve` as a program: it starts, serves concurrent requests on
//! TCP and on a Unix socket, stops on SIGTERM, and refuses to start when
//! the project or its settings have errors.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn project(dir: &Path, config: &str, index: &str) {
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("skate.toml"), config).unwrap();
    std::fs::write(dir.join("src/index.sk8"), index).unwrap();
}

const INDEX: &str = "export constant greeting = 'hello';\n";

struct Server {
    child: Child,
    /// What follows `listening on `: `http://…` or `unix:…`.
    address: String,
    log: Arc<Mutex<String>>,
}

/// Starts `skate serve` on the project and waits until it listens.
fn start(dir: &Path) -> Server {
    let mut child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg(dir)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let log = Arc::new(Mutex::new(String::new()));
    let mut address = None;
    for line in lines.by_ref() {
        let line = line.unwrap();
        log.lock().unwrap().push_str(&format!("{line}\n"));
        if let Some(rest) = line.strip_prefix("skate serve: listening on ") {
            address = Some(rest.split(' ').next().unwrap().to_string());
            break;
        }
    }
    let address = address.unwrap_or_else(|| panic!("didn't start:\n{}", log.lock().unwrap()));
    let rest = Arc::clone(&log);
    std::thread::spawn(move || {
        for line in lines.map_while(Result::ok) {
            rest.lock().unwrap().push_str(&format!("{line}\n"));
        }
    });
    Server {
        child,
        address,
        log,
    }
}

impl Server {
    fn get(&self, target: &str) -> (u16, String) {
        let request = format!("GET {target} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n");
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
        let status = response[9..12].parse().unwrap();
        let body = response.split_once("\r\n\r\n").unwrap().1.to_string();
        (status, body)
    }

    /// Sends SIGTERM and waits for a clean exit; returns the log.
    fn stop(mut self) -> String {
        let status = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(status.success());
        let exit = self.child.wait().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let log = self.log.lock().unwrap().clone();
        assert!(exit.success(), "{log}");
        log
    }
}

#[test]
fn serves_concurrent_requests_on_tcp() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        "[server]\naddress = '127.0.0.1:0'\nworkers = 4\n",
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
        assert!(body.contains(&format!("GET /page/{i}")), "{body}");
    }
    let server = Arc::into_inner(server).unwrap();
    let log = server.stop();
    assert!(log.contains("(4 workers, production)"), "{log}");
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
        &format!("[server]\naddress = 'unix:{}'\n", socket.display()),
        INDEX,
    );
    let server = start(dir.path());
    assert_eq!(server.address, format!("unix:{}", socket.display()));
    assert_eq!(server.get("/").0, 200);
    server.stop();
    assert!(!socket.exists());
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
        "[server]\naddress = '127.0.0.1:0'\n",
        "export constant count: integer = 'three';\n",
    );
    assert!(stderr.contains("error[E0304]"), "{stderr}");
}

#[test]
fn refuses_to_start_when_a_top_level_value_fails() {
    let stderr = refused(
        "[server]\naddress = '127.0.0.1:0'\n",
        "export constant port: integer = panic('no port configured');\n",
    );
    assert!(stderr.contains("no port configured"), "{stderr}");
    assert!(
        stderr.contains("computing the top-level values stopped"),
        "{stderr}"
    );
}

#[test]
fn refuses_to_start_with_errors_in_the_settings() {
    let stderr = refused("[server]\nadress = '127.0.0.1:0'\n", INDEX);
    assert!(stderr.contains("error[E0701]"), "{stderr}");
    assert!(stderr.contains("did you mean `address`?"), "{stderr}");
}
