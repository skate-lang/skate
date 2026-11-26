//! `@skate.http`'s `HttpClient`: requests to other services. The only
//! file that calls the transport (`ureq`, on rustls with `aws-lc-rs`).
//!
//! A client is a `Resource` whose settings live here, by its id: clients
//! are usually top-level constants, configured once and shared by every
//! request. Where a program may send is the profile's
//! `[network] destinations`, which the host gives with [`set_destinations`]
//! before running anything; with none given, nothing may be reached.
//!
//! Under `skate test`, a test replaces a client with a handler of its own
//! ([`intercept`]); a client that isn't intercepted refuses to send, so a
//! test never reaches the network by accident.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::net::{IpAddr, ToSocketAddrs};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use skate_config::Destination;
use skate_log::Level;
use skate_vm::{Args, Resource, Trap, Value, Vm};

use crate::http::{destination_text, parse_absolute};
use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.http.HttpClient.configure", configure),
    ("@skate.http.HttpClient.send", send),
    ("@skate.http.Response.decodeJson", response_json),
    ("@skate.test.intercept", intercept),
    ("@skate.test.readRequests", read_requests),
];

static DESTINATIONS: RwLock<Vec<Destination>> = RwLock::new(Vec::new());

/// Where this process's programs may send: the profile's
/// `[network] destinations`. A server runs under one profile, so this is
/// set once, before the program runs. `thread` sets them for this thread
/// only, for a runner whose threads run projects with lists of their own.
pub fn set_destinations(list: Vec<Destination>, thread: bool) {
    if thread {
        THREAD_DESTINATIONS.with(|d| *d.borrow_mut() = Some(list));
    } else {
        *DESTINATIONS.write().unwrap_or_else(|e| e.into_inner()) = list;
    }
}

/// Whether `[network] destinations` names `scheme://host:port` itself:
/// for a database, which `https://*` never covers.
pub(crate) fn allowed(scheme: &str, host: &str, port: u16) -> bool {
    destinations()
        .iter()
        .any(|d| !d.is_any() && d.allows(scheme, host, port))
}

fn destinations() -> Vec<Destination> {
    THREAD_DESTINATIONS
        .with(|d| d.borrow().clone())
        .unwrap_or_else(|| {
            DESTINATIONS
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        })
}

thread_local! {
    static THREAD_DESTINATIONS: RefCell<Option<Vec<Destination>>> = const { RefCell::new(None) };

    /// Whether a test's body is running on this thread: then a client a
    /// test hasn't intercepted refuses to send.
    static IN_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A test's body starts; gives what to restore when it ends.
pub(crate) fn enter_test() -> bool {
    IN_TEST.with(|t| t.replace(true))
}

pub(crate) fn leave_test(outer: bool) {
    IN_TEST.with(|t| t.set(outer));
}

/// Whether a test's body is running on this thread: then nothing
/// reaches outside the process, a program included.
pub(crate) fn in_test() -> bool {
    IN_TEST.with(std::cell::Cell::get)
}

/// A client's settings, by its resource id.
struct Client {
    scheme: String,
    host: String,
    port: u16,
    destination: String,
    headers: Vec<(String, String)>,
    timeout: Duration,
    retries: u32,
    redirects: u32,
    max_response_bytes: u64,
    /// Whether only `https://*` allows it, so its address must be public.
    public_only: bool,
}

fn clients() -> &'static Mutex<HashMap<u64, Arc<Client>>> {
    static CLIENTS: OnceLock<Mutex<HashMap<u64, Arc<Client>>>> = OnceLock::new();
    CLIENTS.get_or_init(|| Mutex::new(HashMap::new()))
}

static NEXT: AtomicU64 = AtomicU64::new(1);

/// Forgets the settings of the `HttpClient` handles `ids` (see
/// [`crate::end_run`]).
pub(crate) fn forget(ids: &[u64]) {
    clients()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|id, _| !ids.contains(id));
}

/// Forgets these `HttpClient` handles' settings (see [`crate::retire`]).
pub(crate) fn retire(resources: &[skate_vm::Resource]) {
    let ids: Vec<u64> = resources
        .iter()
        .filter(|r| r.kind == "HttpClient")
        .map(|r| r.id)
        .collect();
    forget(&ids);
}

/// The `HttpClient` handles configured for the destination `settings`.
/// Their connections are pooled by the agent, out of sight (see
/// [`crate::kept`]).
pub(crate) fn kept_for(settings: &str) -> crate::Kept {
    let handles = clients()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .filter(|client| client.destination == settings)
        .count();
    crate::Kept { handles, idle: 0 }
}

thread_local! {
    /// A test's handlers, by client id, and the requests sent through
    /// them, oldest first. Cleared when the session ends.
    static INTERCEPTS: RefCell<HashMap<u64, Value>> = RefCell::new(HashMap::new());
    static REQUESTED: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
}

/// Forgets the session's intercepts and requests: a session's end.
pub fn release() {
    INTERCEPTS.with(|i| i.borrow_mut().clear());
    REQUESTED.with(|r| r.borrow_mut().clear());
}

fn configuration_error(vm: &Vm<'_>, reason: String) -> Value {
    let error = vm.std_record("ConfigurationError", &[("reason", Value::str(reason))]);
    Value::failure(error, Vec::new())
}

/// `HttpClient.configure(destination, headers, timeout, retries,
/// redirects, maxResponseBytes)`.
fn configure(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = vm.arg(args, 0).as_str().to_string();
    let after_scheme = text.split_once("://").map_or("", |(_, rest)| rest);
    if after_scheme.contains(['/', '?']) {
        return Ok(configuration_error(
            vm,
            format!(
                "`{text}` isn't a destination: a client is for a scheme, a host and a port, and each request gives its own path"
            ),
        ));
    }
    let parts = match parse_absolute(&text) {
        Ok(parts) => parts,
        Err((reason, _)) => {
            return Ok(configuration_error(
                vm,
                format!("`{text}` isn't a destination: {reason}"),
            ));
        }
    };
    let port = u16::try_from(parts.port).unwrap_or(0);
    let destination = destination_text(&parts.scheme, &parts.host, parts.port);
    let allowed = destinations();
    let by_name = allowed
        .iter()
        .any(|a| !a.is_any() && a.allows(&parts.scheme, &parts.host, port));
    let by_any = allowed
        .iter()
        .any(|a| a.is_any() && a.allows(&parts.scheme, &parts.host, port));
    if !by_name && !by_any {
        let reason = crate::files::refuse_unclaimed_destination(
            &format!("send to `{destination}`"),
            &destination,
        )
        .unwrap_or_else(|| {
            format!(
                "`{destination}` isn't in `skate.toml`'s `[network] destinations`, so the program may not send to it: add `'{destination}'` there"
            )
        });
        return Ok(configuration_error(vm, reason));
    }
    let headers = header_pairs(vm.arg(args, 1));
    let timeout = vm.arg(args, 2).as_int();
    let Ok(timeout_micros) = u64::try_from(timeout) else {
        return Err(panic(
            "a client's `timeout` must be more than zero".to_string(),
        ));
    };
    if timeout_micros == 0 {
        return Err(panic(
            "a client's `timeout` must be more than zero".to_string(),
        ));
    }
    let count = |value: i64, name: &str| {
        u32::try_from(value).map_err(|_| panic(format!("a client's `{name}` can't be negative")))
    };
    let retries = count(vm.arg(args, 3).as_int(), "retries")?;
    let redirects = count(vm.arg(args, 4).as_int(), "redirects")?;
    let max = vm.arg(args, 5).as_int();
    let Ok(max_response_bytes) = u64::try_from(max) else {
        return Err(panic(
            "a client's `maxResponseBytes` can't be negative".to_string(),
        ));
    };
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let client = Client {
        scheme: parts.scheme,
        host: parts.host,
        port,
        destination: destination.clone(),
        headers,
        timeout: Duration::from_micros(timeout_micros),
        retries,
        redirects,
        max_response_bytes,
        public_only: !by_name,
    };
    clients()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, Arc::new(client));
    crate::configured("HttpClient", id);
    Ok(Value::Resource(Rc::new(Resource {
        id,
        kind: "HttpClient".to_string(),
        settings: destination,
        ty: None,
    })))
}

/// A `Headers` value's pairs, lowercase names, in order.
fn header_pairs(value: &Value) -> Vec<(String, String)> {
    let Value::Map(by_name) = value else {
        return Vec::new();
    };
    let mut pairs = Vec::new();
    for (name, values) in by_name.iter() {
        if let Value::Array(values) = values {
            for value in values.iter() {
                pairs.push((
                    name.0.as_str().to_ascii_lowercase(),
                    value.as_str().to_string(),
                ));
            }
        }
    }
    pairs
}

fn client_of(vm: &Vm<'_>, args: Args) -> Result<(u64, Arc<Client>), Trap> {
    let Value::Resource(resource) = vm.arg(args, 0) else {
        return Err(wrong("a client that isn't an `HttpClient`"));
    };
    let client = clients()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&resource.id)
        .cloned()
        .ok_or_else(|| wrong("an `HttpClient` this process didn't configure"))?;
    Ok((resource.id, client))
}

/// Headers a request carries for the app that mustn't go to another
/// service: the visitor's cookies, the host it was sent to, and those
/// that describe this connection rather than the message.
const NEVER_SENT: &[&str] = &[
    "host",
    "cookie",
    "connection",
    "content-length",
    "transfer-encoding",
    "keep-alive",
    "upgrade",
    "proxy-authorization",
    "te",
    "trailer",
];

/// What one exchange gave: a reply, or why there's none.
enum Outcome {
    Reply {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    /// Couldn't connect (or the TLS handshake failed): a `ConnectError`.
    Connect(String),
    /// Broke after connecting: a `TransferError`. `timed_out` says
    /// whether it was the timeout.
    Transfer { reason: String, timed_out: bool },
}

/// `client.send(request)`.
fn send(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (id, client) = client_of(vm, args)?;
    let request = vm.arg(args, 1).clone();
    let method = vm.field(&request, "method").as_str().to_string();
    let url = vm.field(&request, "url");
    let raw_path = vm.field(&url, "rawPath").as_str().to_string();
    let raw_query = vm.field(&url, "rawQuery").as_str().to_string();
    let target = if raw_query.is_empty() {
        raw_path
    } else {
        format!("{raw_path}?{raw_query}")
    };
    let mut headers = client.headers.clone();
    for (name, value) in header_pairs(&vm.field(&request, "headers")) {
        if !NEVER_SENT.contains(&name.as_str()) {
            headers.push((name, value));
        }
    }
    let body = match vm.field(&request, "body") {
        Value::Bytes(body) => body.to_vec(),
        _ => Vec::new(),
    };
    let started = Instant::now();
    let intercepted = INTERCEPTS.with(|i| i.borrow().get(&id).cloned());
    let outcome = if let Some(handler) = intercepted {
        let mut seen = headers.clone();
        seen.push(("host".to_string(), host_header(&client)));
        // As the destination would receive it: who sent it is the
        // destination's to work out, so no client address.
        let as_sent = crate::http::request(
            vm,
            &method,
            &target,
            &seen,
            &body,
            crate::http::Arrival::default(),
        );
        let full = parse_absolute(&format!("{}{target}", client.destination))
            .map(|parts| crate::http::url_value(vm, &parts))
            .unwrap_or(Value::Null);
        let as_sent = vm.with_field(&as_sent, "url", full);
        REQUESTED.with(|r| r.borrow_mut().push(as_sent.clone()));
        let seed = crate::http::seed(vm);
        let reply = vm.call_value(&handler, vec![as_sent, seed])?;
        let sent = crate::http::sent(vm, reply);
        Outcome::Reply {
            status: sent.status,
            headers: sent.headers,
            body: sent.body.into(),
        }
    } else if IN_TEST.with(std::cell::Cell::get) {
        return Err(panic(format!(
            "a test sent a request to `{}` without `intercept`: under `skate test` a client never reaches the network, so give it a handler with `intercept(client, (request, response) => …)`",
            client.destination
        )));
    } else {
        exchange(vm, &client, &method, &target, &headers, &body)
    };
    let elapsed = started.elapsed().as_millis();
    let result = match outcome {
        Outcome::Reply {
            status,
            headers,
            body,
        } => {
            let response = vm.std_record(
                "Response",
                &[
                    ("status", Value::Int(i64::from(status))),
                    (
                        "headers",
                        crate::http::fields(headers, crate::http::Fields::Headers),
                    ),
                    ("body", Value::bytes(body)),
                ],
            );
            let level = if (200..300).contains(&status) {
                Level::Debug
            } else {
                Level::Warning
            };
            vm.log(
                level,
                &format!("{method} {} {status} {elapsed}ms", client.destination),
            );
            if (200..300).contains(&status) {
                response
            } else {
                let error = vm.std_record(
                    "StatusError",
                    &[
                        ("destination", Value::str(client.destination.as_str())),
                        ("response", response),
                    ],
                );
                Value::failure(error, Vec::new())
            }
        }
        Outcome::Connect(reason) => {
            vm.log(
                Level::Warning,
                &format!(
                    "{method} {} failed {elapsed}ms: {reason}",
                    client.destination
                ),
            );
            let error = vm.std_record(
                "ConnectError",
                &[
                    ("target", Value::str(client.destination.as_str())),
                    ("reason", Value::str(reason)),
                ],
            );
            Value::failure(error, Vec::new())
        }
        Outcome::Transfer { reason, .. } => {
            vm.log(
                Level::Warning,
                &format!(
                    "{method} {} failed {elapsed}ms: {reason}",
                    client.destination
                ),
            );
            let error = vm.std_record(
                "TransferError",
                &[
                    ("destination", Value::str(client.destination.as_str())),
                    ("reason", Value::str(reason)),
                ],
            );
            Value::failure(error, Vec::new())
        }
    };
    Ok(result)
}

fn host_header(client: &Client) -> String {
    let default = if client.scheme == "https" { 443 } else { 80 };
    if client.port == default {
        client.host.clone()
    } else {
        format!("{}:{}", client.host, client.port)
    }
}

/// Whether an address is one `https://*` may not reach: loopback, private,
/// link-local, unspecified, and their IPv6 counterparts.
fn private(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1])
                || v4.octets()[0] == 0
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|v4| private(IpAddr::V4(v4)))
        }
    }
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        let crypto = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(crypto)
            .build();
        ureq::Agent::config_builder()
            .tls_config(tls)
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent("skate")
            .build()
            .new_agent()
    })
}

/// Methods a retry may repeat without doing the work twice.
fn idempotent(method: &str) -> bool {
    matches!(method, "GET" | "HEAD" | "PUT" | "DELETE" | "OPTIONS")
}

/// One exchange with retries and redirects, as the client is configured.
fn exchange(
    vm: &Vm<'_>,
    client: &Client,
    method: &str,
    target: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Outcome {
    let keyed = headers.iter().any(|(name, _)| name == "idempotency-key");
    let repeatable = idempotent(method) || keyed;
    let mut method = method.to_string();
    let mut target = target.to_string();
    let mut body = body.to_vec();
    let mut redirects_left = client.redirects;
    let mut attempt = 0;
    loop {
        let outcome = once(vm, client, &method, &target, headers, &body);
        let retry = match &outcome {
            Outcome::Connect(_) => true,
            Outcome::Transfer { timed_out, .. } => *timed_out && repeatable,
            Outcome::Reply { status, .. } => matches!(status, 429 | 502 | 503 | 504) && repeatable,
        };
        if retry && attempt < client.retries && time_left(vm).is_none_or(|left| !left.is_zero()) {
            attempt += 1;
            std::thread::sleep(
                Duration::from_millis(100 * u64::from(attempt))
                    .min(time_left(vm).unwrap_or(Duration::MAX)),
            );
            continue;
        }
        if let Outcome::Reply {
            status,
            headers: reply_headers,
            ..
        } = &outcome
            && (300..400).contains(status)
            && redirects_left > 0
            && let Some(location) = reply_headers
                .iter()
                .find(|(name, _)| name == "location")
                .map(|(_, value)| value.clone())
            && let Some(next) = same_destination(client, &location)
        {
            redirects_left -= 1;
            // 303, and 301 and 302 after a `POST`, are followed with a
            // `GET`, as browsers do; 307 and 308 keep the method and body.
            if *status == 303 || (matches!(status, 301 | 302) && method == "POST") {
                method = "GET".to_string();
                body.clear();
            }
            target = next;
            continue;
        }
        return outcome;
    }
}

/// A redirect's `Location` as a target within the client's destination,
/// or `None` when it leads elsewhere (then the 3xx is the result).
fn same_destination(client: &Client, location: &str) -> Option<String> {
    if location.starts_with('/') && !location.starts_with("//") {
        return Some(location.to_string());
    }
    let parts = parse_absolute(location).ok()?;
    let same = parts.scheme == client.scheme
        && parts.host == client.host
        && u16::try_from(parts.port).ok() == Some(client.port);
    same.then(|| {
        if parts.raw_query.is_empty() {
            parts.raw_path
        } else {
            format!("{}?{}", parts.raw_path, parts.raw_query)
        }
    })
}

/// What's left of the request's deadline, if it has one.
fn time_left(vm: &Vm<'_>) -> Option<Duration> {
    vm.deadline()
        .map(|deadline| deadline.saturating_duration_since(Instant::now()))
}

fn once(
    vm: &Vm<'_>,
    client: &Client,
    method: &str,
    target: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Outcome {
    let timeout = time_left(vm).map_or(client.timeout, |left| left.min(client.timeout));
    if timeout.is_zero() {
        return Outcome::Transfer {
            reason: "the request's own deadline had passed".to_string(),
            timed_out: true,
        };
    }
    if client.public_only {
        let addresses = (client.host.trim_matches(['[', ']']), client.port).to_socket_addrs();
        match addresses {
            Ok(mut addresses) => {
                if addresses.any(|a| private(a.ip())) {
                    return Outcome::Connect(format!(
                        "`{}` resolves to a private address, which `https://*` doesn't allow: list it in `[network] destinations` by name",
                        client.host
                    ));
                }
            }
            Err(error) => return Outcome::Connect(format!("couldn't find the host: {error}")),
        }
    }
    let url = format!("{}{target}", client.destination);
    let mut builder = ureq::http::Request::builder().method(method).uri(&url);
    for (name, value) in headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    let request = match builder.body(body.to_vec()) {
        Ok(request) => request,
        Err(error) => {
            return Outcome::Transfer {
                reason: format!("the request couldn't be written: {error}"),
                timed_out: false,
            };
        }
    };
    let configured = agent()
        .configure_request(request)
        .timeout_global(Some(timeout))
        .build();
    let mut response = match agent().run(configured) {
        Ok(response) => response,
        Err(error) => return failure(error, timeout),
    };
    let status = response.status().as_u16();
    let reply_headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_ascii_lowercase(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    let mut body = Vec::new();
    let read = response
        .body_mut()
        .with_config()
        .limit(client.max_response_bytes.saturating_add(1))
        .reader()
        .take(client.max_response_bytes.saturating_add(1))
        .read_to_end(&mut body);
    if let Err(error) = read {
        let timed_out = error.kind() == std::io::ErrorKind::TimedOut;
        return Outcome::Transfer {
            reason: if timed_out {
                format!("the reply didn't arrive within {}", show(timeout))
            } else {
                format!("the reply couldn't be read: {error}")
            },
            timed_out,
        };
    }
    if body.len() as u64 > client.max_response_bytes {
        return Outcome::Transfer {
            reason: format!(
                "the reply is larger than the client's `maxResponseBytes` ({})",
                client.max_response_bytes
            ),
            timed_out: false,
        };
    }
    Outcome::Reply {
        status,
        headers: reply_headers,
        body,
    }
}

fn show(duration: Duration) -> String {
    if duration.as_millis() % 1000 == 0 {
        format!("{}s", duration.as_secs())
    } else {
        format!("{}ms", duration.as_millis())
    }
}

/// A transport error as the outcome the program sees.
fn failure(error: ureq::Error, timeout: Duration) -> Outcome {
    match error {
        ureq::Error::Timeout(_) => Outcome::Transfer {
            reason: format!("no reply within {}", show(timeout)),
            timed_out: true,
        },
        ureq::Error::HostNotFound => Outcome::Connect("couldn't find the host".to_string()),
        ureq::Error::ConnectionFailed => Outcome::Connect("the connection was refused".to_string()),
        ureq::Error::Tls(reason) => Outcome::Connect(format!("TLS failed: {reason}")),
        ureq::Error::Rustls(error) => Outcome::Connect(format!(
            "the service's certificate wasn't accepted: {error}"
        )),
        ureq::Error::Io(error) => match error.kind() {
            std::io::ErrorKind::ConnectionRefused => {
                Outcome::Connect("the connection was refused".to_string())
            }
            std::io::ErrorKind::TimedOut => Outcome::Transfer {
                reason: format!("no reply within {}", show(timeout)),
                timed_out: true,
            },
            _ => match error
                .get_ref()
                .and_then(|e| e.downcast_ref::<rustls::Error>())
            {
                Some(tls) => {
                    Outcome::Connect(format!("the service's certificate wasn't accepted: {tls}"))
                }
                None => Outcome::Transfer {
                    reason: format!("the connection broke: {error}"),
                    timed_out: false,
                },
            },
        },
        ureq::Error::BodyExceedsLimit(_) => Outcome::Transfer {
            reason: "the reply is larger than the client's `maxResponseBytes`".to_string(),
            timed_out: false,
        },
        other => Outcome::Transfer {
            reason: format!("the exchange failed: {other}"),
            timed_out: false,
        },
    }
}

/// `response.decodeJson(Type)`: a reply read as JSON, whatever content
/// type it came with; its failures carry no status.
fn response_json(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let response = vm.arg(args, 0).clone();
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("`response.decodeJson` without a type"));
    };
    let max = crate::json::max_issues(vm.arg(args, 2))?;
    let Value::Bytes(body) = vm.field(&response, "body") else {
        return Err(wrong("a response whose body isn't bytes"));
    };
    let Ok(text) = std::str::from_utf8(&body) else {
        let error = vm.std_record(
            "InvalidJson",
            &[
                ("line", Value::Int(1)),
                ("column", Value::Int(1)),
                ("reason", Value::str("the body isn't UTF-8 text")),
            ],
        );
        return Ok(Value::failure(error, Vec::new()));
    };
    let text = text.to_string();
    match crate::json::decode_text(vm, &ty, &text, max) {
        Ok(value) => crate::json::gated(vm, &ty, value),
        Err(crate::json::Failed::Invalid(failure)) => Ok(failure),
        Err(crate::json::Failed::Issues(issues)) => {
            Ok(crate::json::issues_failure(vm, "DecodeError", issues))
        }
    }
}

/// `intercept(client, handler)`: the client's requests go to `handler`
/// for the rest of the session, never to the network.
fn intercept(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (id, _) = client_of(vm, args)?;
    let handler = vm.arg(args, 1).clone();
    INTERCEPTS.with(|i| i.borrow_mut().insert(id, handler));
    Ok(Value::Null)
}

/// `readRequests()`: every request sent through an intercepted client, as it
/// was sent, oldest first.
fn read_requests(_: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
    let all = REQUESTED.with(|r| r.borrow().clone());
    Ok(Value::array(all))
}
