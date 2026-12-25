//! `HttpClient` against a server on 127.0.0.1: what an intercepted client
//! can't show. Timeouts, the size limit, redirects, retries, TLS
//! verification and the destination list, each through a real exchange.
//! The client's behaviour in a program (headers, errors, `decodeJson`) is
//! the corpus's `http_client` case.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use skate_semantics::Project;
use skate_vm::Limits;

/// What a client is set up with, and what it sends.
struct Call<'a> {
    destinations: &'a str,
    destination: String,
    timeout_ms: u64,
    retries: u32,
    redirects: u32,
    max: u64,
    /// A Skate expression for the request.
    request: &'a str,
    /// A Skate expression for what a reply shows, over `reply`.
    shown: &'a str,
}

impl Call<'_> {
    fn to(destination: String) -> Self {
        Call {
            destinations: "",
            destination,
            timeout_ms: 2_000,
            retries: 0,
            redirects: 0,
            max: 8_388_608,
            request: "Request.create('GET', '/')",
            shown: "`ok {reply.status} {string(reply.body) ?? panic('text')}`",
        }
    }
}

/// Runs a program that makes `call`, under `limits`: the outcome as text,
/// `ok 200 body`, or the error's type and message.
fn run(call: &Call<'_>, limits: Limits) -> String {
    let project = tempfile::tempdir().expect("a directory");
    let listed = if call.destinations.is_empty() {
        format!("\"{}\"", call.destination)
    } else {
        call.destinations.to_string()
    };
    std::fs::write(
        project.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n[network]\ndestinations = [{listed}]\n",
            skate_config::read_current_minor()
        ),
    )
    .expect("skate.toml");
    std::fs::create_dir(project.path().join("src")).expect("src");
    let source = format!(
        r#"import @skate.compression [decompress];
import @skate.errors [ConnectError];
import @skate.http [Headers, HttpClient, Request, Response, SendError, StatusError, TransferError];
import @skate.timestamp [Duration];

constant outcome = (sent: Result<Response, SendError>): string => match (sent) {{
    failed: ConnectError => `ConnectError: {{failed.message}}`,
    failed: TransferError => `TransferError: {{failed.message}}`,
    failed: StatusError => `StatusError: {{failed.message}}`,
    reply: Response => {shown},
}};

export constant main = (): string => match (HttpClient.configure(
    '{destination}',
    Headers({{ authorization: 'Bearer k' }}),
    Duration.fromMilliseconds({timeout}),
    {retries},
    {redirects},
    {max},
)) {{
    failed: Error => `refused: {{failed.message}}`,
    client: HttpClient => outcome(client.send({request})),
}};
"#,
        destination = call.destination,
        timeout = call.timeout_ms,
        retries = call.retries,
        redirects = call.redirects,
        max = call.max,
        request = call.request,
        shown = call.shown,
    );
    std::fs::write(project.path().join("src/index.sk8"), source).expect("index.sk8");
    let config = project.path().join("skate.toml");
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let project = Project::from_config(&config).expect("a project");
            let destinations =
                skate_program::development_destinations(&project).expect("destinations");
            skate_std::set_destinations(destinations, true);
            let loaded = skate_program::load_with(
                &project,
                skate_std::natives(),
                limits,
                &Default::default(),
                skate_program::Tests::LeaveOut,
            )
            .unwrap_or_else(|error| panic!("the program loads: {error}"));
            let main = loaded.entry_function("main").expect("a `main`");
            let mut run = loaded.run(limits);
            match run.call(main, Vec::new()) {
                Ok(value) => value.as_str().to_string(),
                Err(trap) => format!("trap: {trap}"),
            }
        })
        .expect("a thread")
        .join()
        .expect("the run finished")
}

fn quick(call: &Call<'_>) -> String {
    run(call, Limits::default().enable_checks())
}

/// A server on 127.0.0.1 that answers each connection with `answer`,
/// given the connection's number (from 0) and the request it read. Gives
/// its port and every request it read.
fn serve(
    answer: impl Fn(usize, &str) -> Vec<u8> + Send + 'static,
) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&seen);
    std::thread::spawn(move || {
        for (n, stream) in listener.incoming().enumerate() {
            let Ok(mut stream) = stream else { return };
            let request = read_request(&mut stream);
            kept.lock().unwrap().push(request.clone());
            let reply = answer(n, &request);
            let _ = stream.write_all(&reply);
        }
    });
    (port, seen)
}

/// A request's head and body, as text.
fn read_request(stream: &mut TcpStream) -> String {
    let mut data = Vec::new();
    let mut buffer = [0; 4096];
    while let Ok(read) = stream.read(&mut buffer) {
        if read == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..read]);
        let text = String::from_utf8_lossy(&data);
        if let Some(end) = text.find("\r\n\r\n") {
            let length = text[..end]
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())?
                })
                .unwrap_or(0);
            if data.len() >= end + 4 + length {
                break;
            }
        }
    }
    String::from_utf8_lossy(&data).into_owned()
}

fn reply(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n{headers}\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

fn local(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

#[test]
fn a_request_carries_the_clients_headers_and_never_the_visitors_cookie() {
    let (port, seen) = serve(|_, _| reply("200 OK", "", b"hello"));
    let outcome = quick(&Call {
        request: "Request.create('POST', '/v1/notes?a=1').setHeader('cookie', 'session=s').setText('note')",
        ..Call::to(local(port))
    });
    assert_eq!(outcome, "ok 200 hello");
    let request = seen.lock().unwrap()[0].to_ascii_lowercase();
    assert!(
        request.starts_with("post /v1/notes?a=1 http/1.1\r\n"),
        "{request}"
    );
    assert!(
        request.contains("\r\nauthorization: bearer k\r\n"),
        "{request}"
    );
    assert!(!request.contains("cookie"), "{request}");
    assert!(request.ends_with("\r\n\r\nnote"), "{request}");
}

/// A header's value may hold a tab and text beyond ASCII, sent as UTF-8.
/// A response's are in `skate-serve`'s `tests/cli.rs`.
#[test]
fn a_header_with_text_beyond_ascii_is_sent_as_it_is() {
    let (port, seen) = serve(|_, _| reply("200 OK", "", b"hello"));
    let outcome = quick(&Call {
        request: "Request.create('GET', '/').setHeader('x-note', 'a\\tcafé ☕')",
        ..Call::to(local(port))
    });
    assert_eq!(outcome, "ok 200 hello");
    let request = seen.lock().unwrap()[0].clone();
    assert!(request.contains("x-note: a\tcafé ☕\r\n"), "{request}");
}

/// How long `serve_too_slowly` takes to reply: longer than any timeout
/// these tests set, so a client that waited for the reply is caught.
const NEVER: Duration = Duration::from_secs(60);

/// How long after its request arrived a client must have given up. It is
/// many times the timeouts below, so a busy machine's scheduling can't
/// reach it, and far short of `NEVER` and the timeouts the tests cut
/// short, so a client that waited for either can't pass.
const GIVEN_UP: Duration = Duration::from_secs(15);

/// A server that reads a request and holds the connection open, replying
/// only after `NEVER`. Gives its port and when the request arrived: the
/// client's wait is timed from there, because the program's loading
/// before it is no part of the timeout, and on a loaded machine loading
/// alone can take seconds.
fn serve_too_slowly() -> (u16, Arc<Mutex<Option<Instant>>>) {
    let arrived = Arc::new(Mutex::new(None));
    let kept = Arc::clone(&arrived);
    let (port, _) = serve(move |_, _| {
        *kept.lock().unwrap() = Some(Instant::now());
        std::thread::sleep(NEVER);
        reply("200 OK", "", b"late")
    });
    (port, arrived)
}

/// How long since the request reached `serve_too_slowly`.
fn wait_since(arrived: &Mutex<Option<Instant>>) -> Duration {
    arrived
        .lock()
        .unwrap()
        .expect("the request reached the server")
        .elapsed()
}

#[test]
fn a_reply_slower_than_the_timeout_is_a_transfer_error() {
    let (port, arrived) = serve_too_slowly();
    let outcome = quick(&Call {
        timeout_ms: 300,
        ..Call::to(local(port))
    });
    assert_eq!(
        outcome,
        format!("TransferError: {}: no reply within 300ms", local(port))
    );
    let waited = wait_since(&arrived);
    assert!(waited < GIVEN_UP, "{waited:?}");
}

#[test]
fn the_requests_own_deadline_cuts_the_timeout_short() {
    let (port, arrived) = serve_too_slowly();
    // The client would wait 30 seconds; the request has half of one.
    let limits = Limits {
        time: Some(Duration::from_millis(500)),
        ..Limits::default().enable_checks()
    };
    let outcome = run(
        &Call {
            timeout_ms: 30_000,
            ..Call::to(local(port))
        },
        limits,
    );
    // The client's own timeout would say `no reply within 30s`; the
    // request's says what was left of its half second, in milliseconds,
    // or the run stops at its deadline.
    let shortened = outcome
        .strip_prefix(&format!("TransferError: {}: no reply within ", local(port)))
        .and_then(|left| left.strip_suffix("ms"))
        .and_then(|millis| millis.parse::<u64>().ok())
        .is_some_and(|millis| millis <= 500);
    assert!(shortened || outcome.starts_with("trap: "), "{outcome}");
    let waited = wait_since(&arrived);
    assert!(waited < GIVEN_UP, "{waited:?}: {outcome}");
}

#[test]
fn a_reply_over_the_limit_is_a_transfer_error_and_one_at_it_isnt() {
    let (port, _) = serve(|n, _| reply("200 OK", "", &vec![b'a'; 1000 + n]));
    let at = quick(&Call {
        max: 1000,
        ..Call::to(local(port))
    });
    assert_eq!(at, format!("ok 200 {}", "a".repeat(1000)));
    let over = quick(&Call {
        max: 1000,
        ..Call::to(local(port))
    });
    assert_eq!(
        over,
        format!(
            "TransferError: {}: the reply is larger than the client's `maxResponseBytes` (1000)",
            local(port)
        )
    );
}

#[test]
fn the_limit_counts_the_body_after_decompression() {
    use flate2::write::GzEncoder;
    let mut encoder = GzEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(&[b'a'; 5000]).unwrap();
    let gzipped = encoder.finish().unwrap();
    assert!(gzipped.len() < 1000, "{} bytes compressed", gzipped.len());
    let (port, _) = serve(move |_, _| reply("200 OK", "content-encoding: gzip\r\n", &gzipped));
    let outcome = quick(&Call {
        max: 1000,
        ..Call::to(local(port))
    });
    assert_eq!(
        outcome,
        format!(
            "TransferError: {}: the reply is larger than the client's `maxResponseBytes` (1000)",
            local(port)
        )
    );
}

fn gzip(data: &[u8]) -> Vec<u8> {
    use flate2::write::GzEncoder;
    let mut encoder = GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

/// A gzip reply the client decoded describes the body it holds now: no
/// `content-encoding`, and no `content-length` of the compressed bytes.
#[test]
fn a_decoded_reply_drops_the_headers_of_its_encoding() {
    let gzipped = gzip(b"hello, skate");
    let head = format!(
        "content-encoding: gzip\r\ncontent-length: {}\r\n",
        gzipped.len()
    );
    let (port, _) = serve(move |_, _| reply("200 OK", &head, &gzipped));
    let outcome = quick(&Call {
        shown: "`{string(reply.body) ?? panic('text')} encoding={reply.headers.get('content-encoding') ?? 'none'} length={reply.headers.get('content-length') ?? 'none'}`",
        ..Call::to(local(port))
    });
    assert_eq!(outcome, "hello, skate encoding=none length=none");
}

/// A coding the client doesn't decode arrives as it was sent, header and
/// all, so the app can decompress it by name.
#[test]
fn a_reply_in_a_coding_the_client_doesnt_decode_arrives_as_sent() {
    // `printf 'hello, skate' | zstd`
    let packed: Vec<u8> = (0..50)
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(
                &"28b52ffd045861000068656c6c6f2c20736b617465db8bec25"[i..i + 2],
                16,
            )
            .unwrap()
        })
        .collect();
    let (port, _) = serve(move |_, _| reply("200 OK", "content-encoding: zstd\r\n", &packed));
    let outcome = quick(&Call {
        shown: "`{reply.headers.get('content-encoding') ?? 'none'} {string(decompress(reply.body, 'zstd') ?? panic('zstd')) ?? panic('text')}`",
        ..Call::to(local(port))
    });
    assert_eq!(outcome, "zstd hello, skate");
}

/// A gzip reply that can't be decoded is unreadable, as any broken reply
/// is: a `TransferError`, never bytes passed on half-read.
#[test]
fn a_damaged_gzip_reply_is_a_transfer_error() {
    let mut gzipped = gzip(b"hello, skate");
    // The stored checksum, so the deflate data itself still decodes.
    let at = gzipped.len() - 8;
    gzipped[at] ^= 0x01;
    let (port, _) = serve(move |_, _| reply("200 OK", "content-encoding: gzip\r\n", &gzipped));
    let outcome = quick(&Call::to(local(port)));
    assert!(
        outcome.starts_with(&format!("TransferError: {}: ", local(port))),
        "{outcome}"
    );
}

#[test]
fn redirects_are_refused_unless_allowed_and_never_leave_the_destination() {
    let (port, seen) = serve(|_, request| {
        if request.starts_with("GET /old ") {
            reply("302 Found", "location: /new\r\n", b"")
        } else if request.starts_with("GET /away ") {
            reply("302 Found", "location: http://example.com/new\r\n", b"")
        } else {
            reply("200 OK", "", b"moved")
        }
    });
    let refused = quick(&Call {
        request: "Request.create('GET', '/old')",
        ..Call::to(local(port))
    });
    assert_eq!(
        refused,
        format!("StatusError: {} answered 302 Found", local(port))
    );
    let followed = quick(&Call {
        redirects: 1,
        request: "Request.create('GET', '/old')",
        ..Call::to(local(port))
    });
    assert_eq!(followed, "ok 200 moved");
    let elsewhere = quick(&Call {
        redirects: 1,
        request: "Request.create('GET', '/away')",
        ..Call::to(local(port))
    });
    assert_eq!(
        elsewhere,
        format!("StatusError: {} answered 302 Found", local(port))
    );
    let paths: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.lines().next().unwrap_or("").to_string())
        .collect();
    assert_eq!(
        paths,
        [
            "GET /old HTTP/1.1",
            "GET /old HTTP/1.1",
            "GET /new HTTP/1.1",
            "GET /away HTTP/1.1"
        ]
    );
}

#[test]
fn a_retry_repeats_a_get_but_not_a_post_without_an_idempotency_key() {
    // The first request to each path is answered 503, the rest 200.
    let answered = Mutex::new(std::collections::HashSet::new());
    let (flaky, seen) = serve(move |_, request| {
        let line = request.lines().next().unwrap_or("").to_string();
        if answered.lock().unwrap().insert(line) {
            reply("503 Service Unavailable", "", b"")
        } else {
            reply("200 OK", "", b"done")
        }
    });
    let get = quick(&Call {
        retries: 1,
        request: "Request.create('GET', '/charges')",
        ..Call::to(local(flaky))
    });
    assert_eq!(get, "ok 200 done");
    let post = quick(&Call {
        retries: 1,
        request: "Request.create('POST', '/charges')",
        ..Call::to(local(flaky))
    });
    assert_eq!(
        post,
        format!(
            "StatusError: {} answered 503 Service Unavailable",
            local(flaky)
        )
    );
    let keyed = quick(&Call {
        retries: 1,
        request: "Request.create('POST', '/keyed').setHeader('idempotency-key', 'k1')",
        ..Call::to(local(flaky))
    });
    assert_eq!(keyed, "ok 200 done");
    let lines: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.lines().next().unwrap_or("").to_string())
        .collect();
    assert_eq!(
        lines,
        [
            "GET /charges HTTP/1.1",
            "GET /charges HTTP/1.1",
            "POST /charges HTTP/1.1",
            "POST /keyed HTTP/1.1",
            "POST /keyed HTTP/1.1",
        ]
    );
}

#[test]
fn a_refused_connection_is_a_connect_error() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        listener.local_addr().expect("an address").port()
    };
    let outcome = quick(&Call::to(local(port)));
    assert!(
        outcome.starts_with("ConnectError: ") && outcome.contains("refused"),
        "{outcome}"
    );
}

/// What a TLS server agreed with a client: the key exchange group, and
/// whether it had to ask for another key share (a `HelloRetryRequest`).
type Agreed = (Option<rustls::NamedGroup>, Option<rustls::HandshakeKind>);

/// A TLS server on 127.0.0.1 with a self-signed certificate for
/// `localhost`, offering only the key exchange `groups`: its port, and
/// what it agreed with each client, sent once the client has gone. The
/// client refuses the certificate, but only after the key exchange.
fn serve_tls(
    groups: &[&'static dyn rustls::crypto::SupportedKxGroup],
) -> (u16, std::sync::mpsc::Receiver<Agreed>) {
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).expect("a certificate");
    let chain = vec![certified.cert.der().clone()];
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(certified.signing_key.serialize_der().into());
    let provider = Arc::new(rustls::crypto::CryptoProvider {
        kx_groups: groups.to_vec(),
        ..rustls::crypto::aws_lc_rs::default_provider()
    });
    let config = Arc::new(
        rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("TLS versions")
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .expect("a server configuration"),
    );
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let (recorded, agreed) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut connection =
                rustls::ServerConnection::new(Arc::clone(&config)).expect("a connection");
            let mut tls = rustls::Stream::new(&mut connection, &mut stream);
            let mut buffer = [0; 1024];
            if tls.read(&mut buffer).is_ok() {
                let _ = tls.write_all(&reply("200 OK", "", b"trusted"));
            }
            let _ = recorded.send((
                connection.negotiated_key_exchange_group().map(|g| g.name()),
                connection.handshake_kind(),
            ));
        }
    });
    (port, agreed)
}

#[test]
fn a_self_signed_certificate_is_refused() {
    let (port, agreed) = serve_tls(rustls::crypto::aws_lc_rs::DEFAULT_KX_GROUPS);
    let outcome = quick(&Call::to(format!("https://localhost:{port}")));
    assert!(
        outcome.starts_with("ConnectError: ") && outcome.contains("certificate"),
        "{outcome}"
    );
    // It got as far as the handshake: the refusal is the certificate's.
    agreed
        .recv_timeout(Duration::from_secs(5))
        .expect("a handshake");
}

/// The client offers the hybrid post-quantum key exchange first, with
/// a key share for it in its first message: a server that accepts both
/// it and X25519 picks the hybrid without asking again, and one with
/// only X25519 connects in one round trip too. A server accepting only
/// the hybrid wouldn't tell this from a client listing it last, which
/// gets there through a retry. Postgres and Redis share this client's
/// provider; their cases are in `skate-std`'s `src/tls.rs`.
// describes: "std/http#http-client"
#[test]
fn tls_offers_the_post_quantum_hybrid_first() {
    use rustls::crypto::aws_lc_rs::kx_group::{X25519, X25519MLKEM768};
    use rustls::{HandshakeKind, NamedGroup};
    for (groups, expected) in [
        (vec![X25519MLKEM768, X25519], NamedGroup::X25519MLKEM768),
        (vec![X25519], NamedGroup::X25519),
    ] {
        let (port, agreed) = serve_tls(&groups);
        let outcome = quick(&Call::to(format!("https://localhost:{port}")));
        assert!(outcome.contains("certificate"), "{outcome}");
        assert_eq!(
            agreed.recv_timeout(Duration::from_secs(5)),
            Ok((Some(expected), Some(HandshakeKind::Full)))
        );
    }
}

#[test]
fn a_destination_not_listed_is_refused_when_the_client_is_configured() {
    let (port, seen) = serve(|_, _| reply("200 OK", "", b"reached"));
    // The same host on the listed port, and another port of it.
    let listed = format!("\"{}\"", local(port + 1));
    let outcome = quick(&Call {
        destinations: &listed,
        ..Call::to(local(port))
    });
    assert_eq!(
        outcome,
        format!(
            "refused: `{0}` isn't in `skate.toml`'s `[network] destinations`, so the program may not send to it: add `'{0}'` there",
            local(port)
        )
    );
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn any_public_https_host_never_reaches_a_private_address() {
    let outcome = quick(&Call {
        destinations: "\"https://*\"",
        ..Call::to("https://localhost".to_string())
    });
    assert_eq!(
        outcome,
        "ConnectError: couldn't connect to https://localhost: `localhost` resolves to a private address, which `https://*` doesn't allow: list it in `[network] destinations` by name"
    );
}
