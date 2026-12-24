//! `request.clientAddress` and the scheme in a real server, over TCP and
//! a Unix socket (decisions: *`@skate.http` message shape*, the client's
//! address, and *Cookies and URLs: when*; `std/http#client-address`):
//!
//! - the client is the peer by default, whatever header it sends;
//! - through a trusted proxy, it's the client named in
//!   `forwardedHeader`, read from the right past every trusted proxy;
//! - through a trusted proxy, the scheme is the profile's `scheme`,
//!   never a header's;
//! - a mapped peer is read as IPv4;
//! - over a Unix socket there's no client, unless `'unix'` is trusted;
//! - an ignored header is warned about once;
//! - a WebSocket's `request` has the client too;
//! - a reload can change the setting;
//! - `[http] hosts` is checked against the host a trusted proxy
//!   forwards, and `[http] blockedCidrs` against the client.
//!
//! How a header is read is unit-tested in
//! `skate-runtime/src/forwarded.rs`, the settings in `skate-config`, and
//! `Request.create(…, clientAddress = …)` in
//! `corpus/features/client_address`.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod client;

use client::Client;

/// Answers with who sent the request and how, `203.0.113.9 https 443`,
/// or `none http 80` when there's no address; `/ws` opens a WebSocket
/// that sends the same of its `request`; `/host` answers with the URL's
/// host and port, `shop.example 8443`.
const APP: &str = "import @skate.http [Application, Request, Response];
import @skate.http.websocket [WebSocket, WebSocketHandler];

constant describe = (request: Request): string => {
    constant client = request.clientAddress;
    constant url = request.url;
    if (client == null) {
        return `none {url.scheme} {url.port}`;
    }
    return `{client} {url.scheme} {url.port}`;
};

constant opened = (socket: WebSocket, state: {}, context: {}): Result<{}, Error> => {
    try socket.sendText(describe(socket.request));
    return ok(state);
};

constant respond = (request: Request, response: Response, context: {}): Response => {
    if (request.url.path == '/ws') {
        return response
            .upgrade(request, WebSocketHandler.create(onOpen = opened), context)
            .catch((error) => ok(response.answer(error)));
    }
    if (request.url.path == '/host') {
        return response.setText(`{request.url.host} {request.url.port}`);
    }
    return response.setText(describe(request));
};

export constant app = Application.create(onRequest = respond, context = {});
";

/// How long to wait for a line the server writes.
const WAIT: Duration = Duration::from_secs(20);

/// `skate.toml` for a server listening on `address`, answering for
/// `app.example.com` and `shop.example`, with `http` (the production
/// profile's `[http]` lines) if any.
fn settings(address: &str, http: &str) -> String {
    let mut text = format!(
        "[project]\nskate = '{}'\n\n[http]\nhosts = ['app.example.com', 'shop.example']\n\n[profiles.production.server]\naddress = '{address}'\n",
        skate_config::read_current_minor()
    );
    if !http.is_empty() {
        text.push_str(&format!("\n[profiles.production.http]\n{http}"));
    }
    text
}

struct Server {
    child: Child,
    /// What follows `listening on `: `http://…` or `unix:…`.
    address: String,
    log: Arc<Mutex<String>>,
    reader: Option<std::thread::JoinHandle<()>>,
    dir: tempfile::TempDir,
}

/// A project of [`APP`] served with `http` under the profile's
/// `[http]`, on `address` (`unix` for a socket in its own folder).
fn serve(address: &str, http: &str) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let address = match address {
        "unix" => format!("unix:{}", dir.path().join("app.sock").display()),
        tcp => tcp.to_string(),
    };
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("skate.toml"), settings(&address, http)).unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), APP).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_skate-serve"))
        .arg(dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let log = Arc::new(Mutex::new(String::new()));
    let mut server = Server {
        child,
        address: String::new(),
        log: Arc::clone(&log),
        reader: None,
        dir,
    };
    for line in lines.by_ref() {
        let line = line.unwrap();
        log.lock().unwrap().push_str(&format!("{line}\n"));
        if let Some(rest) = line
            .get(46..)
            .unwrap_or_default()
            .strip_prefix("listening on ")
        {
            server.address = rest.split(' ').next().unwrap().to_string();
            break;
        }
    }
    assert!(
        !server.address.is_empty(),
        "didn't start:\n{}",
        log.lock().unwrap()
    );
    let rest = Arc::clone(&log);
    server.reader = Some(std::thread::spawn(move || {
        for line in lines.map_while(Result::ok) {
            rest.lock().unwrap().push_str(&format!("{line}\n"));
        }
    }));
    server
}

impl Server {
    /// The body of a `GET /` with `headers` (each line ending `\r\n`),
    /// sent to `127.0.0.1` on the server's port, or to its socket.
    fn ask(&self, headers: &str) -> String {
        let response = self.send("/", "app.example.com", headers);
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        response.split_once("\r\n\r\n").unwrap().1.to_string()
    }

    /// The whole response to a `GET target` for `host` with `headers`.
    fn send(&self, target: &str, host: &str, headers: &str) -> String {
        let request =
            format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n{headers}Connection: close\r\n\r\n");
        let mut response = String::new();
        if let Some(path) = self.address.strip_prefix("unix:") {
            let mut stream = std::os::unix::net::UnixStream::connect(path).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            stream.read_to_string(&mut response).unwrap();
        } else {
            let (_, port) = self.address.rsplit_once(':').unwrap();
            let mut stream =
                std::net::TcpStream::connect(("127.0.0.1", port.parse().unwrap())).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            stream.read_to_string(&mut response).unwrap();
        }
        response
    }

    /// The log, once it holds `text`.
    fn wait_for(&self, text: &str) -> String {
        let started = Instant::now();
        loop {
            let log = self.log.lock().unwrap().clone();
            if log.contains(text) {
                return log;
            }
            assert!(
                started.elapsed() < WAIT,
                "timed out waiting for {text:?} in the log:\n{log}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn signal(&self, name: &str) {
        let status = Command::new("kill")
            .args([&format!("-{name}"), &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(status.success());
    }

    /// Stops the server and gives its whole log.
    fn stop(mut self) -> String {
        self.signal("TERM");
        let exit = self.child.wait().unwrap();
        if let Some(reader) = self.reader.take() {
            reader.join().unwrap();
        }
        let log = self.log.lock().unwrap().clone();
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

/// The warning lines in `log`, each from its message on.
fn warnings(log: &str) -> Vec<&str> {
    log.lines()
        .filter(|line| line.get(25..32) == Some("warning"))
        .map(|line| line.get(46..).unwrap_or_default())
        .collect()
}

/// With no setting the client is the peer, whatever header it sends:
/// the header is provably ignored, and the scheme stays `http`. The
/// first one ignored is logged once, with the lines that would trust
/// the peer.
#[test]
fn with_no_trusted_proxy_the_client_is_the_peer() {
    let server = serve("127.0.0.1:0", "");
    assert_eq!(server.ask(""), "127.0.0.1 http 80");
    let forged = "X-Forwarded-For: 1.2.3.4\r\nX-Forwarded-Proto: https\r\nForwarded: for=1.2.3.4;proto=https\r\n";
    assert_eq!(server.ask(forged), "127.0.0.1 http 80");
    assert_eq!(server.ask(forged), "127.0.0.1 http 80");
    let log = server.stop();
    assert_eq!(
        warnings(&log),
        [
            "ignored `x-forwarded-for` from 127.0.0.1, which isn't a trusted proxy, so the client is 127.0.0.1; if that's your proxy, write `trustedProxies = ['127.0.0.1']` and `forwardedHeader = 'x-forwarded-for'` under `[profiles.production.http]` (said once)"
        ],
        "{log}"
    );
}

/// From a trusted proxy, the client is the rightmost address that isn't
/// one: not the leftmost, which the client wrote itself, and not a
/// proxy in a trusted range. The scheme is the profile's `scheme`, and
/// `x-forwarded-proto` says nothing either way.
// describes: "tools/skate-toml/http#scheme"
#[test]
fn a_trusted_proxy_names_the_client_from_the_right() {
    let server = serve(
        "127.0.0.1:0",
        "trustedProxies = ['127.0.0.1']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'http'\n",
    );
    assert_eq!(
        server.ask("X-Forwarded-For: 6.6.6.6, 203.0.113.9\r\n"),
        "203.0.113.9 http 80"
    );
    // With only loopback trusted, the private proxy is the client.
    assert_eq!(
        server.ask("X-Forwarded-For: 6.6.6.6, 203.0.113.9, 10.1.2.3\r\n"),
        "10.1.2.3 http 80"
    );
    assert_eq!(
        server.ask("X-Forwarded-For: 203.0.113.9\r\nX-Forwarded-Proto: https\r\n"),
        "203.0.113.9 http 80"
    );
    // No header from a proxy: the proxy.
    assert_eq!(server.ask(""), "127.0.0.1 http 80");
    let log = server.stop();
    assert_eq!(warnings(&log), Vec::<&str>::new(), "{log}");

    let server = serve(
        "127.0.0.1:0",
        "trustedProxies = ['127.0.0.1', '10.0.0.0/8']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'https'\n",
    );
    assert_eq!(
        server.ask("X-Forwarded-For: 6.6.6.6, 203.0.113.9, 10.1.2.3\r\n"),
        "203.0.113.9 https 443"
    );
    // A proxy passing on a client's own `X-Forwarded-Proto: http`
    // doesn't make the site look like `http`.
    assert_eq!(
        server.ask("X-Forwarded-For: 203.0.113.9\r\nX-Forwarded-Proto: http\r\n"),
        "203.0.113.9 https 443"
    );
    server.stop();
}

/// The same headers from a peer that isn't trusted give the peer and
/// the connection's scheme, `http`, not the proxies' `scheme`; the
/// warning names the peer and the list that would trust it.
#[test]
fn an_untrusted_peer_is_the_client() {
    let server = serve(
        "127.0.0.1:0",
        "trustedProxies = ['10.0.0.0/8']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'https'\n",
    );
    assert_eq!(
        server.ask("X-Forwarded-For: 6.6.6.6, 203.0.113.9\r\nX-Forwarded-Proto: https\r\n"),
        "127.0.0.1 http 80"
    );
    let log = server.stop();
    assert_eq!(
        warnings(&log),
        [
            "ignored `x-forwarded-for` from 127.0.0.1, which isn't a trusted proxy, so the client is 127.0.0.1; if that's your proxy, write `trustedProxies = ['10.0.0.0/8', '127.0.0.1']` under `[profiles.production.http]` (said once)"
        ],
        "{log}"
    );
}

/// `forwardedHeader = 'forwarded'` reads `for=` with a quoted IPv6
/// address and a port, and not its `proto=`; `x-forwarded-for` is then
/// ignored entirely.
#[test]
fn forwarded_is_the_only_header_read_when_its_named() {
    let server = serve(
        "127.0.0.1:0",
        "trustedProxies = ['127.0.0.1']\nforwardedHeader = 'forwarded'\nscheme = 'http'\n",
    );
    assert_eq!(
        server.ask(
            "X-Forwarded-For: 6.6.6.6\r\nForwarded: for=\"[2001:db8:cafe::17]:4711\";proto=https\r\n"
        ),
        "2001:db8:cafe::17 http 80"
    );
    assert_eq!(
        server.ask("X-Forwarded-For: 6.6.6.6\r\nX-Forwarded-Proto: https\r\n"),
        "127.0.0.1 http 80"
    );
    server.stop();
}

/// A dual-stack socket reports an IPv4 peer as `::ffff:127.0.0.1`; the
/// server reads it as `127.0.0.1`, and trusts it as that.
#[test]
fn a_mapped_peer_is_its_ipv4_address() {
    let server = serve(
        "[::]:0",
        "trustedProxies = ['127.0.0.1']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'http'\n",
    );
    assert_eq!(server.ask(""), "127.0.0.1 http 80");
    assert_eq!(
        server.ask("X-Forwarded-For: 203.0.113.9\r\n"),
        "203.0.113.9 http 80"
    );
    server.stop();
}

/// Over a Unix socket there's no address: no client, unless `'unix'` is
/// trusted and the proxy names one. A WebSocket's `request` is the
/// handshake's, client included.
#[test]
fn a_unix_socket_has_a_client_only_through_a_trusted_proxy() {
    let server = serve("unix", "");
    assert_eq!(
        server.ask("X-Forwarded-For: 203.0.113.9\r\n"),
        "none http 80"
    );
    let log = server.stop();
    assert_eq!(
        warnings(&log),
        [
            "ignored `x-forwarded-for` from the server's Unix socket, which isn't a trusted proxy, so the request has no client address; if that's your proxy, write `trustedProxies = ['unix']` and `forwardedHeader = 'x-forwarded-for'` under `[profiles.production.http]` (said once)"
        ],
        "{log}"
    );

    let server = serve(
        "unix",
        "trustedProxies = ['unix']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'https'\n",
    );
    assert_eq!(
        server.ask("X-Forwarded-For: 203.0.113.9\r\n"),
        "203.0.113.9 https 443"
    );
    // Through the proxy, naming no one: nobody, by `https`.
    assert_eq!(server.ask(""), "none https 443");
    let socket = Path::new(server.address.strip_prefix("unix:").unwrap()).to_path_buf();
    let mut client = Client::connect(&socket, "/ws", "X-Forwarded-For: 198.51.100.7\r\n");
    assert_eq!(client.read(), "198.51.100.7 https 443");
    client.close(1000, "");
    server.stop();
}

/// A reload applies a changed `trustedProxies`, as it does
/// `trustedOrigins`: the next request is read under the new list.
#[test]
fn a_reload_applies_the_trusted_proxies() {
    let server = serve("127.0.0.1:0", "");
    let forwarded = "X-Forwarded-For: 203.0.113.9\r\n";
    assert_eq!(server.ask(forwarded), "127.0.0.1 http 80");
    // The address as written, which a reload can't change.
    std::fs::write(
        server.dir.path().join("skate.toml"),
        settings(
            "127.0.0.1:0",
            "trustedProxies = ['127.0.0.1']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'http'\n",
        ),
    )
    .unwrap();
    server.signal("HUP");
    server.wait_for("changed: http.trustedProxies, http.forwardedHeader, http.scheme");
    assert_eq!(server.ask(forwarded), "203.0.113.9 http 80");
    server.stop();
}

/// `[http] hosts` (decisions: *Hardening the paths client data takes*,
/// 5), checked before `onRequest`: a `Host` the profile lists is
/// answered and one it doesn't is 421, logged. Behind a trusted proxy
/// the host it forwards is the one checked, and the one `request.url`
/// is built from; from any other peer the same header is ignored and
/// `Host` stands.
// describes: "tools/skate-toml/http#hosts", "tools/request-lifecycle#malformed-requests"
#[test]
fn only_the_hosts_the_profile_lists_are_answered() {
    let server = serve(
        "127.0.0.1:0",
        "trustedProxies = ['127.0.0.1']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'http'\n",
    );
    let body = |response: &str| response.split_once("\r\n\r\n").unwrap().1.to_string();
    let listed = server.send("/host", "app.example.com:8080", "");
    assert!(listed.starts_with("HTTP/1.1 200"), "{listed}");
    assert_eq!(body(&listed), "app.example.com 8080");
    let other = server.send("/host", "evil.example", "");
    assert!(other.starts_with("HTTP/1.1 421"), "{other}");
    assert_eq!(body(&other), "Misdirected Request\n");

    // From the trusted proxy, the forwarded host is the client's.
    let forwarded = server.send(
        "/host",
        "internal:8080",
        "X-Forwarded-For: 203.0.113.9\r\nX-Forwarded-Host: shop.example:8443\r\n",
    );
    assert!(forwarded.starts_with("HTTP/1.1 200"), "{forwarded}");
    assert_eq!(body(&forwarded), "shop.example 8443");
    let forged = server.send(
        "/host",
        "app.example.com",
        "X-Forwarded-For: 203.0.113.9\r\nX-Forwarded-Host: evil.example\r\n",
    );
    assert!(forged.starts_with("HTTP/1.1 421"), "{forged}");
    let broken = server.send(
        "/host",
        "app.example.com",
        "X-Forwarded-For: 203.0.113.9\r\nX-Forwarded-Host: shop.example:99999\r\n",
    );
    assert!(broken.starts_with("HTTP/1.1 400"), "{broken}");
    let log = server.stop();
    assert!(log.contains("GET /host 421 "), "{log}");
    assert!(
        log.contains("ms: its `Host`, \"evil.example\", isn't one of the hosts `[http] hosts` lists for profile `production`"),
        "{log}"
    );
    assert!(
        log.contains("ms: the host its proxy forwarded, \"evil.example\", isn't one of the hosts `[http] hosts` lists for profile `production`"),
        "{log}"
    );
    assert!(
        log.contains("ms: the host its proxy forwarded, \"shop.example:99999\", isn't a host and port: its port isn't a number from 1 to 65535"),
        "{log}"
    );

    // From a peer that isn't trusted, `Host` is checked and read.
    let untrusted = serve("127.0.0.1:0", "");
    let ignored = untrusted.send(
        "/host",
        "app.example.com",
        "X-Forwarded-Host: shop.example\r\n",
    );
    assert!(ignored.starts_with("HTTP/1.1 200"), "{ignored}");
    assert_eq!(body(&ignored), "app.example.com 80");
    untrusted.stop();
}

/// `[http] blockedCidrs` (decisions: *Rate limits and blocked
/// addresses*): the client, read behind the trusted proxies as
/// `request.clientAddress` is, is answered 403 before `onRequest` when
/// a listed range holds it, and the refusal is logged. A `/64` covers
/// two addresses in it and not the next `/64`; a header from a peer
/// that isn't trusted lands no block; a reload applies a change.
// describes: "tools/skate-toml/http#blockedCidrs", "tools/request-lifecycle#blocked-clients"
#[test]
fn a_blocked_client_is_refused_before_the_program() {
    let proxy =
        "trustedProxies = ['127.0.0.1']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'https'\n";
    let server = serve(
        "127.0.0.1:0",
        &format!("{proxy}blockedCidrs = ['2001:db8:1::/64', '198.51.100.0/24']\n"),
    );
    let from = |client: &str| {
        server.send(
            "/",
            "app.example.com",
            &format!("X-Forwarded-For: {client}\r\n"),
        )
    };
    for blocked in [
        "2001:db8:1::5",
        "2001:db8:1:0:ffff:ffff:ffff:ffff",
        "198.51.100.0",
        "198.51.100.255",
    ] {
        let response = from(blocked);
        assert!(
            response.starts_with("HTTP/1.1 403"),
            "{blocked}: {response}"
        );
        assert!(response.ends_with("\r\n\r\nForbidden\n"), "{response}");
    }
    for answered in [
        "2001:db8:1:1::1",
        "2001:db8:0:ffff:ffff:ffff:ffff:ffff",
        "198.51.99.255",
        "198.51.101.0",
    ] {
        assert_eq!(
            server.ask(&format!("X-Forwarded-For: {answered}\r\n")),
            format!("{answered} https 443")
        );
    }
    let log = server.stop();
    assert!(
        log.contains("GET / 403 ") && log.contains("ms: the client, 2001:db8:1::5, is in `2001:db8:1::/64`, which `[http] blockedCidrs` lists for profile `production`"),
        "{log}"
    );

    // From a peer that isn't a trusted proxy the header is ignored: the
    // client is the peer, which isn't blocked.
    let untrusted = serve(
        "127.0.0.1:0",
        "trustedProxies = ['10.0.0.0/8']\nforwardedHeader = 'x-forwarded-for'\nscheme = 'https'\nblockedCidrs = ['198.51.100.0/24']\n",
    );
    assert_eq!(
        untrusted.ask("X-Forwarded-For: 198.51.100.7\r\n"),
        "127.0.0.1 http 80"
    );
    untrusted.stop();

    // A reload applies the list: the next request is refused.
    let server = serve("127.0.0.1:0", proxy);
    let client = "X-Forwarded-For: 203.0.113.9\r\n";
    assert_eq!(server.ask(client), "203.0.113.9 https 443");
    std::fs::write(
        server.dir.path().join("skate.toml"),
        settings(
            "127.0.0.1:0",
            &format!("{proxy}blockedCidrs = ['203.0.113.9/32']\n"),
        ),
    )
    .unwrap();
    server.signal("HUP");
    server.wait_for("changed: http.blockedCidrs");
    let refused = server.send("/", "app.example.com", client);
    assert!(refused.starts_with("HTTP/1.1 403"), "{refused}");
    server.stop();
}
