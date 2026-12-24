//! `@skate.redis`: commands built from `redis` templates, and the
//! settings of a server to send them to.
//!
//! The checker has split a template into words and checked each
//! interpolation's type, so the natives here only assemble: a command is a
//! `RedisParts` record, its text form with `?` for each value and its
//! arguments as bytes, each in a `Secret` so no rendering, log or codec
//! shows one.
//!
//! `Redis.configure` reads a URL and checks it against `skate.toml`
//! without any I/O. The password, from the URL or the parameter, is kept
//! here by the handle's id and never in the handle itself, so the
//! handle's text can't show it.
//!
//! `lock` takes a lock among every process using the server
//! (`lock.rs`), given back with the in-process ones.
//!
//! `call` sends a command on the run's connection (`connection.rs`:
//! blocking sockets, the handshake, the pool) and reads the reply into
//! the type the program named (`reply.rs`). Nothing logged or put in an
//! error holds a key or a value: a log line names the command's first
//! word, and an error the command's text form, `?` for each value.

pub(crate) mod connection;
mod lock;
mod reply;

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use skate_bytecode::{TypeDesc, Width};
use skate_log::Level;
use skate_resp::Frame;
use skate_vm::{Args, Resource, Trap, TrapKind, Value, Vm};

use crate::files::{self, Access};
use crate::{Natives, wrong};
use connection::{Broke, Deadline, Failed, Unreached};

pub(crate) use connection::release;

pub(crate) const NATIVES: Natives = &[
    ("@skate.redis.Redis.configure", configure),
    ("@skate.redis.Redis.connect", connect),
    ("@skate.redis.Redis.call", call),
    ("@skate.redis.Redis.sendPipeline", send_pipeline),
    ("@skate.redis.sendNamedPipeline", send_named_pipeline),
    ("@skate.redis.Redis.lock", lock::lock),
    ("@skate.redis.CommandError.message", command_error_message),
    ("@skate.redis.words", words),
    ("@skate.redis.argument", argument),
    ("@skate.redis.joined", joined),
];

/// The record a `RedisCommand` is.
const PARTS: &str = "RedisParts";

/// A command of these arguments, shown as `shown`.
fn parts(vm: &Vm<'_>, shown: String, arguments: Vec<Value>) -> Value {
    vm.std_record(
        PARTS,
        &[
            ("shown", Value::str(shown)),
            ("arguments", Value::array(arguments)),
        ],
    )
}

/// One argument: its bytes, kept secret.
fn kept(data: Vec<u8>) -> Value {
    Value::secret(Value::bytes(data))
}

/// Words written in the template, each one argument.
fn words(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Array(texts) = vm.arg(args, 0) else {
        return Err(wrong("a command's words that aren't an array"));
    };
    let arguments = texts
        .iter()
        .map(|text| kept(text.as_str().as_bytes().to_vec()))
        .collect();
    let shown = vm.arg(args, 1).as_str().to_string();
    Ok(parts(vm, shown, arguments))
}

/// An interpolation: one argument, or one per item of an array, each shown
/// `?`.
fn argument(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("an interpolation in a command without its type"));
    };
    let arguments = spread(vm.arg(args, 0), &ty)?;
    let shown = vec!["?"; arguments.len()].join(" ");
    Ok(parts(vm, shown, arguments))
}

/// The arguments an interpolation's value of type `ty` makes.
pub(crate) fn spread(value: &Value, ty: &TypeDesc) -> Result<Vec<Value>, Trap> {
    match (value, ty) {
        (Value::Array(items), TypeDesc::Array(item)) => {
            items.iter().map(|value| one(value, item)).collect()
        }
        _ => Ok(vec![one(value, ty)?]),
    }
}

fn one(value: &Value, ty: &TypeDesc) -> Result<Value, Trap> {
    let (value, ty) = match (value, ty) {
        (Value::Secret(hidden), TypeDesc::Secret(inner)) => (&hidden.0, &**inner),
        (Value::Secret(hidden), _) => (&hidden.0, ty),
        _ => (value, ty),
    };
    Ok(match value {
        // Shared, not copied: a large value isn't held twice.
        Value::Bytes(_) => Value::secret(value.clone()),
        Value::Str(text) => kept(text.as_bytes().to_vec()),
        // A number as Skate writes it in text: the width says how the
        // bits read, which the value alone can't.
        Value::Int(_) | Value::Float(_) | Value::Decimal(_) => {
            kept(skate_vm::text(value, width(ty)).into_bytes())
        }
        _ => {
            return Err(wrong(
                "an interpolation in a command of a type it can't hold",
            ));
        }
    })
}

/// The width a number of type `ty` has.
fn width(ty: &TypeDesc) -> Width {
    match ty {
        TypeDesc::Int(width) | TypeDesc::Float(width) => *width,
        _ => Width::S64,
    }
}

/// The parts of a template put together, in order.
fn joined(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Array(all) = vm.arg(args, 0).clone() else {
        return Err(wrong("a command's parts that aren't an array"));
    };
    let mut shown: Vec<String> = Vec::new();
    let mut arguments: Vec<Value> = Vec::new();
    for part in all.iter() {
        let text = vm.field(part, "shown");
        if !text.as_str().is_empty() {
            shown.push(text.as_str().to_string());
        }
        if let Value::Array(items) = vm.field(part, "arguments") {
            arguments.extend(items.iter().cloned());
        }
    }
    Ok(parts(vm, shown.join(" "), arguments))
}

/// Where a server is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Endpoint {
    /// A host and port, over TLS when `tls`.
    Tcp { tls: bool, host: String, port: u16 },
    /// A Unix socket's path.
    Socket(String),
}

/// A Redis URL, read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Url {
    pub endpoint: Endpoint,
    pub user: Option<String>,
    pub password: Option<String>,
    pub database: u32,
}

impl Url {
    /// The URL as the handle shows it: no password, the scheme's own
    /// port and database 0 left out.
    pub(crate) fn shown(&self) -> String {
        let user = self
            .user
            .as_ref()
            .map_or_else(String::new, |user| format!("{user}@"));
        match &self.endpoint {
            Endpoint::Tcp { tls, host, port } => {
                let scheme = if *tls { "rediss" } else { "redis" };
                let port = if *port == skate_config::default_port(scheme) {
                    String::new()
                } else {
                    format!(":{port}")
                };
                let database = match self.database {
                    0 => String::new(),
                    n => format!("/{n}"),
                };
                format!("{scheme}://{user}{host}{port}{database}")
            }
            Endpoint::Socket(path) => {
                let database = match self.database {
                    0 => String::new(),
                    n => format!("?db={n}"),
                };
                format!("unix://{user}{path}{database}")
            }
        }
    }
}

/// The forms a URL can take, for a message about one that isn't any.
const FORMS: &str =
    "`redis://host`, `rediss://host` for TLS, or `unix:///path/to/redis.sock` for a socket";

/// `text` read as a Redis URL, or why it isn't one.
pub(crate) fn parse(text: &str) -> Result<Url, String> {
    let Some((scheme, rest)) = text.split_once("://") else {
        return Err(match text.split_once(':') {
            Some(("unix", path)) if path.starts_with('/') => {
                format!("a socket is written `unix://` and its path: write `unix://{path}`")
            }
            _ => format!("`{text}` isn't a Redis URL: write {FORMS}"),
        });
    };
    let tls = match scheme.to_ascii_lowercase().as_str() {
        "redis" => Some(false),
        "rediss" => Some(true),
        "unix" => None,
        "valkey" => {
            return Err(
                "a Valkey server is reached with `redis://`, the protocol's own scheme: write `redis://` for `valkey://`".to_string(),
            );
        }
        "valkeys" => {
            return Err(
                "a Valkey server is reached with `rediss://`, the protocol's own scheme: write `rediss://` for `valkeys://`".to_string(),
            );
        }
        "redis+unix" | "redis-socket" | "valkey+unix" => {
            return Err(format!(
                "a socket is written `unix://` and its path: write `unix://` for `{scheme}://`"
            ));
        }
        _ => {
            return Err(format!("`{scheme}` isn't a Redis scheme: write {FORMS}"));
        }
    };
    if rest.contains('#') {
        return Err(format!("`{text}` has a `#`, which a Redis URL can't have"));
    }
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (userinfo, host) = match authority.rsplit_once('@') {
        Some((userinfo, host)) => (Some(userinfo), host),
        None => (None, authority),
    };
    let (user, password) = match userinfo {
        None => (None, None),
        Some(userinfo) => {
            let (user, password) = match userinfo.split_once(':') {
                Some((user, password)) => (user, Some(password)),
                None => (userinfo, None),
            };
            if password == Some("") {
                return Err(
                    "the URL's password is empty: remove the `:` before the `@`, or give the password".to_string(),
                );
            }
            let user = (!user.is_empty()).then(|| crate::postgres::decode_component(user));
            (user, password.map(crate::postgres::decode_component))
        }
    };
    let mut database = 0;
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        match key {
            "db" if tls.is_none() => {
                database = number(value)?;
            }
            "db" | "database" if tls.is_some() => {
                return Err(format!(
                    "`{key}` isn't a setting a `redis://` URL takes: write the database number after the host, as `/{value}`"
                ));
            }
            "database" => {
                return Err(format!(
                    "`database` isn't a setting a socket's URL takes: write `?db={value}`"
                ));
            }
            "password" | "pass" => {
                return Err(format!(
                    "`{key}` isn't a setting a Redis URL takes: give the password as `Redis.configure`'s `password`"
                ));
            }
            "ssl" | "tls" | "ssl_cert_reqs" | "ssl_ca_certs" => {
                return Err(format!(
                    "`{key}` isn't a setting a Redis URL takes: TLS is the `rediss://` scheme, and a certificate authority `Redis.configure`'s `rootCertificate`"
                ));
            }
            _ => {
                let takes = if tls.is_some() {
                    "a `redis://` URL takes no settings after `?`"
                } else {
                    "a socket's URL takes only `db`"
                };
                return Err(format!(
                    "`{key}` isn't a setting a Redis URL takes: {takes}, and everything else is a parameter of `Redis.configure`"
                ));
            }
        }
    }
    let endpoint = match tls {
        Some(tls) => {
            if host.is_empty() {
                return Err(format!(
                    "`{text}` has no host: write one, as `redis://cache.internal`"
                ));
            }
            let (host, port) = host_and_port(host)?;
            database = match path {
                "" | "/" => 0,
                _ => number(&path[1..]).map_err(|_| {
                    format!(
                        "`{path}` isn't a database number: a `redis://` URL's path is the database, as `/2`, or nothing for database 0"
                    )
                })?,
            };
            Endpoint::Tcp { tls, host, port }
        }
        None => {
            if !host.is_empty() {
                return Err(format!(
                    "a socket's URL has no host: its path starts after `unix://`, as `unix:///{host}{path}`"
                ));
            }
            if path.len() < 2 {
                return Err(
                    "a socket's URL needs the socket's path, as `unix:///run/redis/redis.sock`"
                        .to_string(),
                );
            }
            Endpoint::Socket(crate::postgres::decode_component(path))
        }
    };
    Ok(Url {
        endpoint,
        user,
        password,
        database,
    })
}

/// A database number.
fn number(text: &str) -> Result<u32, String> {
    if text.is_empty() || !text.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("`{text}` isn't a database number, such as `2`"));
    }
    text.parse()
        .map_err(|_| format!("`{text}` is too large for a database number"))
}

/// A host and its port, the scheme's own when none is written.
fn host_and_port(text: &str) -> Result<(String, u16), String> {
    let (host, port) = match text.rsplit_once(':') {
        Some((host, port)) if !host.starts_with('[') || host.ends_with(']') => (host, Some(port)),
        _ => (text, None),
    };
    let port = match port {
        None => skate_config::default_port("redis"),
        Some(port) => match port.parse::<u16>() {
            Ok(n) if n > 0 && !port.starts_with('0') => n,
            _ => return Err(format!("`{port}` isn't a port from 1 to 65535")),
        },
    };
    if host.is_empty() {
        return Err("the URL has a port but no host: write the host before `:`".to_string());
    }
    Ok((host.to_ascii_lowercase(), port))
}

/// A server's settings, by its handle's id. Read when connecting, and
/// what a connection is pooled by: equal settings share connections.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Settings {
    pub url: Url,
    /// Read when a `rediss://` connection is opened, through the `[files]` check.
    pub root_certificate: Option<String>,
    pub timeout: Duration,
    pub max_reply_bytes: u64,
}

fn servers() -> &'static Mutex<HashMap<u64, Arc<Settings>>> {
    static SERVERS: OnceLock<Mutex<HashMap<u64, Arc<Settings>>>> = OnceLock::new();
    SERVERS.get_or_init(|| Mutex::new(HashMap::new()))
}

static NEXT: AtomicU64 = AtomicU64::new(1);

/// Forgets the settings of the `Redis` handles `ids`, and gives them
/// back (see [`crate::end_run`]). Their pooled connections stay, for
/// the next handle configured with the same settings.
pub(crate) fn forget(ids: &[u64]) -> Vec<Arc<Settings>> {
    let mut servers = servers().lock().unwrap_or_else(|e| e.into_inner());
    ids.iter().filter_map(|id| servers.remove(id)).collect()
}

/// Forgets these `Redis` handles' settings and closes the idle
/// connections pooled for them (see [`crate::retire`]).
pub(crate) fn retire(resources: &[Resource]) {
    let ids: Vec<u64> = resources
        .iter()
        .filter(|r| r.kind == "Redis")
        .map(|r| r.id)
        .collect();
    connection::retire(&forget(&ids));
}

/// The `Redis` handles configured for the server `settings` (as a
/// handle shows its URL), and the idle connections pooled for it (see
/// [`crate::kept`]).
pub(crate) fn kept_for(settings: &str) -> crate::Kept {
    let handles = servers()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .filter(|server| server.url.shown() == settings)
        .count();
    crate::Kept {
        handles,
        idle: connection::idle(settings),
    }
}

/// `Redis.configure(url, password, rootCertificate, timeout,
/// maxReplyBytes)`: the settings read and checked, no I/O.
fn configure(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = vm.arg(args, 0).as_str().to_string();
    let password = match vm.arg(args, 1) {
        Value::Secret(hidden) => Some(hidden.0.as_str().to_string()),
        _ => None,
    };
    let root = match vm.arg(args, 2) {
        Value::Str(path) => Some(path.to_string()),
        _ => None,
    };
    let timeout = vm.arg(args, 3).as_int();
    let max = vm.arg(args, 4).as_int();
    match settle(&text, password, root, timeout, max) {
        Ok(settings) => {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let shown = settings.url.shown();
            servers()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, Arc::new(settings));
            crate::configured("Redis", id);
            Ok(Value::Resource(Rc::new(Resource {
                id,
                kind: "Redis".to_string(),
                settings: shown,
                ty: None,
            })))
        }
        Err(reason) => {
            let error = vm.std_record("ConfigurationError", &[("reason", Value::str(reason))]);
            Ok(Value::failure(error, Vec::new()))
        }
    }
}

/// The settings `Redis.configure` was given, checked, or why they can't
/// be used here.
fn settle(
    text: &str,
    password: Option<String>,
    root: Option<String>,
    timeout: i64,
    max: i64,
) -> Result<Settings, String> {
    let mut url = parse(text)?;
    if url.password.is_some() && password.is_some() {
        return Err(
            "the password is given twice, in the URL and as `password`: give it once, as `password`"
                .to_string(),
        );
    }
    if let Some(password) = password {
        if password.is_empty() {
            return Err(
                "`password` is empty: give the server's password, or leave `password` out"
                    .to_string(),
            );
        }
        url.password = Some(password);
    }
    let tls = matches!(url.endpoint, Endpoint::Tcp { tls: true, .. });
    if let Some(root) = &root {
        if !tls {
            let what = match url.endpoint {
                Endpoint::Socket(_) => "a socket",
                Endpoint::Tcp { .. } => "`redis://`",
            };
            return Err(format!(
                "`rootCertificate` is for a TLS connection, and {what} isn't one: write `rediss://`, or leave `rootCertificate` out"
            ));
        }
        if let Err(files::Refused(reason)) = files::check(root, Access::Read) {
            return Err(format!("`rootCertificate`'s file {reason}"));
        }
    }
    let Ok(micros) = u64::try_from(timeout) else {
        return Err(
            "`timeout` must be more than zero, such as `Duration.fromSeconds(5)`".to_string(),
        );
    };
    if micros == 0 {
        return Err(
            "`timeout` must be more than zero, such as `Duration.fromSeconds(5)`".to_string(),
        );
    }
    let max_reply_bytes = match u64::try_from(max) {
        Ok(n) if n > 0 => n,
        _ => {
            return Err(
                "`maxReplyBytes` must be more than zero, such as `8_388_608` (8 MB)".to_string(),
            );
        }
    };
    // A socket is checked against the grants here and against the disk
    // when it's connected to, as Postgres's is.
    match &url.endpoint {
        Endpoint::Tcp { tls, host, port } => {
            let scheme = if *tls { "rediss" } else { "redis" };
            if !crate::client::allowed(scheme, host, *port) {
                let shown = if *port == skate_config::default_port(scheme) {
                    format!("{scheme}://{host}")
                } else {
                    format!("{scheme}://{host}:{port}")
                };
                if let Some(reason) =
                    files::refuse_unclaimed_destination(&format!("connect to `{shown}`"), &shown)
                {
                    return Err(reason);
                }
                return Err(format!(
                    "`{shown}` isn't in `skate.toml`'s `[network] destinations`, so the program may not connect to it: add `'{shown}'` there"
                ));
            }
        }
        Endpoint::Socket(path) => match files::check(path, Access::Write) {
            Ok((_, Access::Write)) => {}
            Ok((_, Access::Read)) => {
                return Err(format!(
                    "the socket `{path}` is in `skate.toml`'s `[files] read`, but connecting to a socket writes to it: move `'{path}'` to `[files] write`"
                ));
            }
            Err(files::Refused(reason)) => {
                if files::is_unclaimed() {
                    return Err(reason);
                }
                return Err(format!(
                    "the socket `{path}` isn't in `skate.toml`'s `[files] write`, so the program may not connect to it: add `'{path}'` there"
                ));
            }
        },
    }
    Ok(Settings {
        url,
        root_certificate: root,
        timeout: Duration::from_micros(micros),
        max_reply_bytes,
    })
}

/// The handle a call is on, and its settings.
fn handle(vm: &Vm<'_>, args: Args) -> Result<(Rc<Resource>, Arc<Settings>), Trap> {
    let Value::Resource(resource) = vm.arg(args, 0) else {
        return Err(wrong("a Redis server that isn't a `Redis`"));
    };
    let settings = servers()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&resource.id)
        .cloned()
        .ok_or_else(|| wrong("a `Redis` with no settings"))?;
    Ok((Rc::clone(resource), settings))
}

/// The settings of the `Redis` handle `id`, while the process keeps them.
pub(crate) fn settings_of(id: u64) -> Option<Arc<Settings>> {
    servers()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .cloned()
}

/// The run ran out of time waiting for the server.
fn run_timeout() -> Trap {
    Trap::new(
        TrapKind::Timeout,
        "the request ran out of time during a Redis command",
    )
}

/// A `Duration` as a message shows it: `5s`, `250ms`.
fn shown_duration(duration: Duration) -> String {
    let millis = duration.as_millis();
    if millis.is_multiple_of(1000) {
        format!("{}s", millis / 1000)
    } else {
        format!("{millis}ms")
    }
}

/// Why no connection could be had, as a `ConnectError`'s reason; the
/// run's own timeout and memory limit are traps.
fn unreached(
    settings: &Settings,
    unreached: Unreached,
    deadline: Deadline,
) -> Result<String, Trap> {
    match unreached {
        Unreached::Refused(reason) => Ok(reason),
        Unreached::Late | Unreached::LateTls if deadline.run_ends_first => Err(run_timeout()),
        Unreached::LateTls => Ok(format!(
            "the server didn't answer the TLS handshake within the `timeout` of {}: check that the port is one where it speaks TLS",
            shown_duration(settings.timeout)
        )),
        Unreached::Late => Ok(format!(
            "the server didn't answer within the `timeout` of {}",
            shown_duration(settings.timeout)
        )),
        Unreached::Room(trap) => Err(trap),
    }
}

fn connect_error(vm: &Vm<'_>, settings: &Settings, reason: String) -> Value {
    let error = vm.std_record(
        "ConnectError",
        &[
            ("target", Value::str(settings.url.shown())),
            ("reason", Value::str(reason)),
        ],
    );
    Value::failure(error, Vec::new())
}

/// `redis.connect()`: the run's connection, opened now if it isn't yet.
fn connect(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (resource, settings) = handle(vm, args)?;
    let deadline = Deadline::new(settings.timeout, vm.deadline());
    let vm_ref: &Vm<'_> = vm;
    let mut room = |bytes| vm_ref.room_for(bytes);
    match connection::with(
        resource.id,
        &settings,
        deadline,
        &mut room,
        |_, _, _| Ok(()),
    ) {
        Ok(()) => Ok(Value::Null),
        Err(Failed::Unreached(why)) => {
            let reason = unreached(&settings, why, deadline)?;
            Ok(connect_error(vm, &settings, reason))
        }
        Err(Failed::Broke(_)) => Err(wrong("connecting broke an exchange it didn't make")),
    }
}

/// An error reply's code and reason: its first word when that's in
/// capitals, as Redis's are (`WRONGTYPE`, `NOSCRIPT`), else `ERR`.
fn server_error(text: &[u8]) -> (String, String) {
    let text = String::from_utf8_lossy(text);
    let text = without_arguments(&text);
    let (first, rest) = text.split_once(' ').unwrap_or((text, ""));
    let is_code = first.starts_with(|c: char| c.is_ascii_uppercase())
        && first
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if is_code && !rest.trim().is_empty() {
        (first.to_string(), rest.trim().to_string())
    } else {
        ("ERR".to_string(), text.trim().to_string())
    }
}

/// An error's text without the arguments Redis repeats after an unknown
/// command (`…, with args beginning with: 'key' 'value'`): a key or a
/// value must not reach an error or a log.
fn without_arguments(text: &str) -> &str {
    match text.find(", with args beginning with:") {
        Some(at) => &text[..at],
        None => text,
    }
}

fn command_error(vm: &Vm<'_>, code: Option<String>, reason: String, shown: &str) -> Value {
    let error = vm.std_record(
        "CommandError",
        &[
            ("code", code.map_or(Value::Null, Value::str)),
            ("reason", Value::str(reason)),
            ("command", Value::str(shown)),
        ],
    );
    Value::failure(error, Vec::new())
}

/// `command`'s text form, with its arguments encoded onto `out`.
fn encoded(vm: &Vm<'_>, command: &Value, out: &mut Vec<u8>) -> Result<String, Trap> {
    let shown = vm.field(command, "shown").as_str().to_string();
    let Value::Array(arguments) = vm.field(command, "arguments") else {
        return Err(wrong("a command without its arguments"));
    };
    let mut parts: Vec<&[u8]> = Vec::with_capacity(arguments.len());
    for argument in arguments.iter() {
        match argument {
            Value::Secret(hidden) => match &hidden.0 {
                Value::Bytes(data) => parts.push(data),
                _ => return Err(wrong("a command's argument that isn't bytes")),
            },
            _ => return Err(wrong("a command's argument that isn't kept secret")),
        }
    }
    skate_resp::encode(&parts, out);
    Ok(shown)
}

/// A command's name and nothing after it, for a log line: a later word
/// may be a key.
fn name(shown: &str) -> &str {
    shown.split(' ').next().unwrap_or_default()
}

/// What a failed exchange gives the program: a `ConnectError` when no
/// connection could be had, else a `CommandError` for `shown` with no
/// code, saying whether the commands ran. The run's own timeout and
/// memory limit are traps. `logged` is what the log line names.
fn exchange_failed(
    vm: &mut Vm<'_>,
    settings: &Settings,
    failed: Failed,
    deadline: Deadline,
    (logged, elapsed): (&str, u128),
    shown: &str,
    several: bool,
) -> Result<Value, Trap> {
    let destination = settings.url.shown();
    let broke = match failed {
        Failed::Unreached(why) => {
            let reason = unreached(settings, why, deadline)?;
            vm.log(
                Level::Warning,
                &format!("{logged} {destination} failed {elapsed}ms: couldn't connect: {reason}"),
            );
            return Ok(connect_error(vm, settings, reason));
        }
        Failed::Broke(broke) => broke,
    };
    let reason = match &broke {
        Broke::Late if deadline.run_ends_first => return Err(run_timeout()),
        Broke::Room(trap) => return Err(trap.clone()),
        Broke::Late if several => format!(
            "not every reply arrived within the `timeout` of {}",
            shown_duration(settings.timeout)
        ),
        Broke::Late => format!(
            "there was no reply within the `timeout` of {}",
            shown_duration(settings.timeout)
        ),
        Broke::TooLarge(limit) if several => {
            format!("the replies, counted together, are longer than `maxReplyBytes`, {limit} bytes")
        }
        other => connection::describe(other),
    };
    // A reply that arrived whole shows the command ran; anything short
    // of one can't say, and of a pipeline's replies, those not read
    // can't say for theirs.
    let outcome = match (broke, several) {
        (_, true) => "the commands may have run",
        (Broke::TooLarge(_) | Broke::Closed { partway: true }, false) => "the command ran",
        _ => "the command may have run",
    };
    vm.log(
        Level::Warning,
        &format!("{logged} {destination} failed {elapsed}ms: {reason}"),
    );
    Ok(command_error(
        vm,
        None,
        format!("{reason}, so {outcome}"),
        shown,
    ))
}

/// `reply` read as a `ty`, or the `DecodeError` saying where it doesn't
/// fit.
fn read_reply(vm: &mut Vm<'_>, ty: &TypeDesc, reply: &Frame) -> Result<Value, Trap> {
    match reply::read(vm, ty, reply) {
        Ok(value) => crate::json::run_setters(vm, ty, value),
        Err(issues) => Ok(crate::json::issues_failure(vm, "DecodeError", issues)),
    }
}

/// `redis.call(Reply, command)`: the command sent on the run's
/// connection, and its reply read as a `Reply`.
fn call(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (resource, settings) = handle(vm, args)?;
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("a reply type that isn't a type"));
    };
    let command = vm.arg(args, 2).clone();
    let mut out = Vec::new();
    let shown = encoded(vm, &command, &mut out)?;
    let name = name(&shown);
    let destination = settings.url.shown();
    let started = Instant::now();
    let deadline = Deadline::new(settings.timeout, vm.deadline());
    let exchanged = {
        let vm_ref: &Vm<'_> = vm;
        let mut room = |bytes| vm_ref.room_for(bytes);
        connection::with(
            resource.id,
            &settings,
            deadline,
            &mut room,
            |connection, deadline, room| connection.exchange(&out, 1, deadline, room),
        )
    };
    let elapsed = started.elapsed().as_millis();
    let reply = match exchanged {
        Ok(mut replies) => replies.pop().unwrap_or(Frame::Null),
        Err(failed) => {
            let logged = (name, elapsed);
            return exchange_failed(vm, &settings, failed, deadline, logged, &shown, false);
        }
    };
    if let Some(text) = reply::first_error(&reply) {
        let (code, reason) = server_error(text);
        vm.log(
            Level::Warning,
            &format!("{name} {destination} {code} {elapsed}ms"),
        );
        return Ok(command_error(vm, Some(code), reason, &shown));
    }
    vm.log(Level::Debug, &format!("{name} {destination} {elapsed}ms"));
    read_reply(vm, &ty, &reply)
}

/// `PUBLISH channel text` on the run's connection to the `Redis` `id`,
/// for `@skate.channel`'s `publish`: `None` once the server has taken
/// it, or why it didn't, for a `PublishError`. The subscriber count
/// Redis answers with is dropped. The run's own timeout and memory
/// limit are traps.
pub(crate) fn publish(
    vm: &mut Vm<'_>,
    id: u64,
    settings: &Arc<Settings>,
    channel: &str,
    text: &str,
) -> Result<Option<String>, Trap> {
    let mut out = Vec::new();
    skate_resp::encode::<&[u8]>(&[b"PUBLISH", channel.as_bytes(), text.as_bytes()], &mut out);
    let destination = settings.url.shown();
    let started = Instant::now();
    let deadline = Deadline::new(settings.timeout, vm.deadline());
    let exchanged = {
        let vm_ref: &Vm<'_> = vm;
        let mut room = |bytes| vm_ref.room_for(bytes);
        connection::with(
            id,
            settings,
            deadline,
            &mut room,
            |connection, deadline, room| connection.exchange(&out, 1, deadline, room),
        )
    };
    let elapsed = started.elapsed().as_millis();
    let reply = match exchanged {
        Ok(mut replies) => replies.pop().unwrap_or(Frame::Null),
        Err(Failed::Unreached(why)) => {
            let reason = unreached(settings, why, deadline)?;
            vm.log(
                Level::Warning,
                &format!("PUBLISH {destination} failed {elapsed}ms: couldn't connect: {reason}"),
            );
            return Ok(Some(format!("couldn't connect to {destination}: {reason}")));
        }
        Err(Failed::Broke(broke)) => {
            let reason = match &broke {
                Broke::Late if deadline.run_ends_first => return Err(run_timeout()),
                Broke::Room(trap) => return Err(trap.clone()),
                Broke::Late => format!(
                    "there was no reply within the `timeout` of {}",
                    shown_duration(settings.timeout)
                ),
                other => connection::describe(other),
            };
            vm.log(
                Level::Warning,
                &format!("PUBLISH {destination} failed {elapsed}ms: {reason}"),
            );
            return Ok(Some(format!(
                "{reason}, so it may or may not have been sent"
            )));
        }
    };
    if let Some(text) = reply::first_error(&reply) {
        let (code, reason) = server_error(text);
        vm.log(
            Level::Warning,
            &format!("PUBLISH {destination} {code} {elapsed}ms"),
        );
        return Ok(Some(format!("Redis refused it: {code} {reason}")));
    }
    vm.log(Level::Debug, &format!("PUBLISH {destination} {elapsed}ms"));
    Ok(None)
}

/// What became of a pipeline's other commands when one failed.
#[derive(Clone, Copy)]
enum Others {
    Ran,
    /// They ran, in a transaction, which Redis doesn't undo.
    RanAtomic,
    /// The server refused the command as it was queued, before running
    /// any (an unknown command, the wrong number of arguments), and
    /// discarded the transaction.
    Discarded,
}

/// "1st", "2nd", "3rd", "11th": a command's place in a pipeline.
fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// What a pipeline's error says after the server's reason: which
/// command it was, and what became of the others.
fn which(at: usize, of: usize, others: Others) -> String {
    let place = format!("it was the {} of {of} commands", ordinal(at + 1));
    match others {
        Others::Ran => format!("{place}, and the others ran"),
        Others::RanAtomic => format!(
            "{place}, and the others still ran: `atomic` stops other clients' commands from running between them, but undoes nothing when one fails"
        ),
        Others::Discarded => {
            format!("{place}, and Redis refused it before running any, so none of them ran")
        }
    }
}

/// `redis.sendPipeline(Replies, commands, atomic)`: every command sent
/// in one write (between `MULTI` and `EXEC` when `atomic`), and their
/// replies read, in order, as one `Replies`, an array.
fn send_pipeline(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Array(commands) = vm.arg(args, 2).clone() else {
        return Err(wrong("a pipeline's commands that aren't an array"));
    };
    let atomic = matches!(vm.arg(args, 3), Value::Bool(true));
    pipeline(vm, args, &commands, None, atomic)
}

/// `redis.sendPipeline(Replies, { name: command, … }, atomic)` as the
/// checker lowers it: the commands in the order they're written, and
/// their names, so each reply is read into the field of `Replies` with
/// its command's name.
fn send_named_pipeline(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Array(commands) = vm.arg(args, 2).clone() else {
        return Err(wrong("a pipeline's commands that aren't an array"));
    };
    let Value::Array(names) = vm.arg(args, 3).clone() else {
        return Err(wrong("a pipeline's names that aren't an array"));
    };
    let names: Vec<String> = names.iter().map(|name| name.as_str().to_string()).collect();
    if names.len() != commands.len() {
        return Err(wrong("a pipeline without a name for each command"));
    }
    let atomic = matches!(vm.arg(args, 4), Value::Bool(true));
    pipeline(vm, args, &commands, Some(names), atomic)
}

/// Sends a pipeline and reads its replies: as an array, or with
/// `fields`, as a map from each command's name to its reply, which a
/// record reads by name.
fn pipeline(
    vm: &mut Vm<'_>,
    args: Args,
    commands: &[Value],
    fields: Option<Vec<String>>,
    atomic: bool,
) -> Result<Value, Trap> {
    let (resource, settings) = handle(vm, args)?;
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("a reply type that isn't a type"));
    };
    if commands.is_empty() {
        return Err(crate::panic(
            "`sendPipeline` was given no commands, so there's nothing to send: check that `commands` has at least one before calling it",
        ));
    }
    // A record is filled by name, so commands without names can't fill
    // one: refused before anything is sent, so nothing runs whose reply
    // the program couldn't read.
    if fields.is_none()
        && let Some(issues) = reply::unnamed_into_record(vm, &ty)
    {
        return Ok(crate::json::issues_failure(vm, "DecodeError", issues));
    }
    let mut out = Vec::new();
    if atomic {
        skate_resp::encode::<&[u8]>(&[b"MULTI"], &mut out);
    }
    let mut shown = Vec::with_capacity(commands.len());
    for command in commands.iter() {
        shown.push(encoded(vm, command, &mut out)?);
    }
    if atomic {
        skate_resp::encode::<&[u8]>(&[b"EXEC"], &mut out);
    }
    let names: Vec<&str> = shown.iter().map(|shown| name(shown)).collect();
    let logged = if atomic {
        format!("MULTI,{},EXEC", names.join(","))
    } else {
        names.join(",")
    };
    let destination = settings.url.shown();
    let count = commands.len() + if atomic { 2 } else { 0 };
    let started = Instant::now();
    let deadline = Deadline::new(settings.timeout, vm.deadline());
    let exchanged = {
        let vm_ref: &Vm<'_> = vm;
        let mut room = |bytes| vm_ref.room_for(bytes);
        connection::with(
            resource.id,
            &settings,
            deadline,
            &mut room,
            |connection, deadline, room| connection.exchange(&out, count, deadline, room),
        )
    };
    let elapsed = started.elapsed().as_millis();
    let replies = match exchanged {
        Ok(replies) => replies,
        Err(failed) => {
            let all = shown.join("; ");
            let logged = (logged.as_str(), elapsed);
            return exchange_failed(vm, &settings, failed, deadline, logged, &all, true);
        }
    };
    let refused = |vm: &mut Vm<'_>, text: &[u8], shown: &str, why: String| {
        let (code, reason) = server_error(text);
        vm.log(
            Level::Warning,
            &format!("{logged} {destination} {code} {elapsed}ms"),
        );
        command_error(vm, Some(code), format!("{reason}; {why}"), shown)
    };
    let of = shown.len();
    let (replies, others) = if atomic {
        let mut replies = replies.into_iter();
        let multi = replies.next().unwrap_or(Frame::Null);
        let exec = replies.next_back().unwrap_or(Frame::Null);
        if let Frame::Error(text) = &multi {
            let why = "Redis refused to start the transaction, so none of the commands ran";
            return Ok(refused(vm, text, "MULTI", why.to_string()));
        }
        // A command refused as it was queued fails the transaction
        // before any of it runs, and `EXEC` then says only `EXECABORT`.
        for (at, queued) in replies.enumerate() {
            if let Frame::Error(text) = &queued {
                let why = which(at, of, Others::Discarded);
                return Ok(refused(vm, text, &shown[at], why));
            }
        }
        match exec {
            Frame::Array(results) if results.len() == of => (results, Others::RanAtomic),
            Frame::Error(text) => {
                let why = "so none of the commands ran".to_string();
                return Ok(refused(vm, &text, "EXEC", why));
            }
            other => {
                let reason = format!(
                    "the server's answer to `EXEC` should be the {of} commands' replies, but it's {}, so the commands may have run",
                    reply::found(&other)
                );
                return Ok(command_error(vm, None, reason, &shown.join("; ")));
            }
        }
    } else {
        (replies, Others::Ran)
    };
    for (at, reply) in replies.iter().enumerate() {
        if let Some(text) = reply::first_error(reply) {
            return Ok(refused(vm, text, &shown[at], which(at, of, others)));
        }
    }
    vm.log(Level::Debug, &format!("{logged} {destination} {elapsed}ms"));
    let replies = match fields {
        None => Frame::Array(replies),
        Some(fields) => Frame::Map(
            fields
                .into_iter()
                .map(|name| Frame::Bulk(name.into_bytes()))
                .zip(replies)
                .collect(),
        ),
    };
    read_reply(vm, &ty, &replies)
}

/// A `CommandError`'s message: the command, and what went wrong.
fn command_error_message(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    let command = vm.field(error, "command").as_str().to_string();
    let reason = vm.field(error, "reason").as_str().to_string();
    Ok(Value::str(match vm.field(error, "code") {
        Value::Null => format!("`{command}` failed: {reason}"),
        code => format!("`{command}` failed: {} {reason}", code.as_str()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    fn refused(text: &str) -> String {
        parse(text).expect_err(text)
    }

    #[test]
    fn a_url_gives_its_host_port_user_password_and_database() {
        let read = url("redis://app:s%40cret@Cache.Internal:6380/2");
        assert_eq!(
            read,
            Url {
                endpoint: Endpoint::Tcp {
                    tls: false,
                    host: "cache.internal".to_string(),
                    port: 6380
                },
                user: Some("app".to_string()),
                password: Some("s@cret".to_string()),
                database: 2,
            }
        );
        // The handle's text: never the password.
        assert_eq!(read.shown(), "redis://app@cache.internal:6380/2");
        let plain = url("rediss://cache.example.com");
        assert_eq!(
            plain.endpoint,
            Endpoint::Tcp {
                tls: true,
                host: "cache.example.com".to_string(),
                port: 6379
            }
        );
        assert_eq!(
            (plain.user, plain.password, plain.database),
            (None, None, 0)
        );
        // A password with no user name is the `default` user's.
        let anonymous = url("redis://:hunter2@localhost/");
        assert_eq!(anonymous.user, None);
        assert_eq!(anonymous.password.as_deref(), Some("hunter2"));
        assert_eq!(anonymous.shown(), "redis://localhost");
        let v6 = url("redis://[::1]:7000");
        assert_eq!(
            v6.endpoint,
            Endpoint::Tcp {
                tls: false,
                host: "[::1]".to_string(),
                port: 7000
            }
        );
    }

    #[test]
    fn a_socket_is_a_unix_url_with_its_database_as_db() {
        let socket = url("unix:///run/redis/redis.sock?db=3");
        assert_eq!(
            socket.endpoint,
            Endpoint::Socket("/run/redis/redis.sock".to_string())
        );
        assert_eq!(socket.database, 3);
        assert_eq!(socket.shown(), "unix:///run/redis/redis.sock?db=3");
        let user = url("unix://app:pw@/run/redis.sock");
        assert_eq!(user.user.as_deref(), Some("app"));
        assert_eq!(user.password.as_deref(), Some("pw"));
        assert_eq!(user.shown(), "unix://app@/run/redis.sock");
    }

    #[test]
    fn each_other_form_is_refused_with_the_one_to_write() {
        for (text, says) in [
            ("valkey://cache", "write `redis://` for `valkey://`"),
            ("valkeys://cache", "write `rediss://` for `valkeys://`"),
            (
                "redis+unix:///run/redis.sock",
                "write `unix://` for `redis+unix://`",
            ),
            (
                "redis-socket:///run/redis.sock",
                "write `unix://` for `redis-socket://`",
            ),
            ("memcached://cache", "`memcached` isn't a Redis scheme"),
            ("cache.internal:6379", "isn't a Redis URL"),
            ("redis://cache/two", "`/two` isn't a database number"),
            ("redis://cache/2/x", "`/2/x` isn't a database number"),
            (
                "redis://cache?db=2",
                "write the database number after the host, as `/2`",
            ),
            (
                "redis://cache?password=x",
                "give the password as `Redis.configure`'s `password`",
            ),
            ("redis://cache?ssl=true", "TLS is the `rediss://` scheme"),
            (
                "redis://cache?timeout=5",
                "`timeout` isn't a setting a Redis URL takes",
            ),
            ("unix:///run/redis.sock?database=1", "write `?db=1`"),
            ("unix:///run/redis.sock?db=x", "`x` isn't a database number"),
            ("unix://run/redis.sock", "as `unix:///run/redis.sock`"),
            ("unix://", "needs the socket's path"),
            ("redis://", "has no host"),
            ("redis://cache:0", "`0` isn't a port"),
            ("redis://cache:70000", "`70000` isn't a port"),
            ("redis://app:@cache", "the URL's password is empty"),
            ("redis://cache#x", "has a `#`"),
        ] {
            let reason = refused(text);
            assert!(reason.contains(says), "{text}: {reason}");
        }
    }

    /// The password, from either place, is in the settings and never in
    /// what the handle shows; given in both places it's refused.
    #[test]
    fn the_password_is_kept_apart_from_the_handles_text() {
        let destination = skate_config::Destination {
            scheme: "redis".to_string(),
            host: "cache.internal".to_string(),
            port: 6379,
            at: 0..0,
        };
        crate::client::set_destinations(vec![destination], true);
        let second = 5_000_000;
        let given = settle(
            "redis://app@cache.internal/1",
            Some("hunter2".to_string()),
            None,
            second,
            1,
        )
        .expect("listed");
        assert_eq!(given.url.password.as_deref(), Some("hunter2"));
        assert_eq!(given.url.shown(), "redis://app@cache.internal/1");
        let inside =
            settle("redis://app:hunter2@cache.internal", None, None, second, 1).expect("listed");
        assert_eq!(inside.url.password.as_deref(), Some("hunter2"));
        assert!(!inside.url.shown().contains("hunter2"));
        let both = settle(
            "redis://app:a@cache.internal",
            Some("b".to_string()),
            None,
            second,
            1,
        )
        .expect_err("twice");
        assert!(both.contains("given twice"), "{both}");
        // TLS isn't plain text: the `redis://` entry doesn't allow it.
        let tls = settle("rediss://cache.internal", None, None, second, 1).expect_err("unlisted");
        assert!(
            tls.contains("add `'rediss://cache.internal'` there"),
            "{tls}"
        );
        crate::client::set_destinations(Vec::new(), true);
    }

    /// A program no project claims may connect nowhere: an unlisted
    /// destination, or a socket, is refused with how to give it a
    /// project, as a file's refusal says, rather than a line for a
    /// `skate.toml` it doesn't have.
    // describes: "tools/run"
    #[test]
    fn a_program_in_no_project_is_told_to_move_into_one() {
        let dir = tempfile::tempdir().expect("a folder");
        let mut files = files::Files::new(&skate_config::FileGrants::default(), dir.path());
        files.set_unclaimed(files::Unclaimed {
            file: "bin/cache.sk8".to_string(),
            nearest: Some(("./skate.toml".to_string(), "src/".to_string())),
        });
        files::set_files(files, true);
        crate::client::set_destinations(Vec::new(), true);
        let second = 5_000_000;
        assert_eq!(
            settle("redis://cache.internal", None, None, second, 1).expect_err("unlisted"),
            "`bin/cache.sk8` is outside `src/`, the source folder of `./skate.toml`, so it's in no project and may connect nowhere: to let it connect to `redis://cache.internal`, move it under `src/` and add `'redis://cache.internal'` to `[network] destinations` in `./skate.toml`"
        );
        let socket = settle("unix:///run/redis.sock", None, None, second, 1).expect_err("a socket");
        assert!(
            socket.starts_with("`bin/cache.sk8` is outside `src/`")
                && socket.contains("to `[files] write` in `./skate.toml`"),
            "{socket}"
        );
        files::set_files(
            files::Files::new(&skate_config::FileGrants::default(), dir.path()),
            true,
        );
        assert_eq!(
            settle("redis://cache.internal", None, None, second, 1).expect_err("unlisted"),
            "`redis://cache.internal` isn't in `skate.toml`'s `[network] destinations`, so the program may not connect to it: add `'redis://cache.internal'` there"
        );
    }

    /// An error reply's code is its first word when that's in capitals,
    /// and `ERR` otherwise; the arguments Redis repeats after an unknown
    /// command are dropped, since one may be a key or a value.
    #[test]
    fn an_error_replys_code_is_its_first_word_in_capitals() {
        let said = |text: &str| {
            let (code, reason) = server_error(text.as_bytes());
            format!("{code}|{reason}")
        };
        assert_eq!(
            said("WRONGTYPE Operation against a key holding the wrong kind of value"),
            "WRONGTYPE|Operation against a key holding the wrong kind of value"
        );
        assert_eq!(
            said("ERR unknown command 'FOO', with args beginning with: 'secretkey' 'v' "),
            "ERR|unknown command 'FOO'"
        );
        assert_eq!(said("Wrongtype not a code"), "ERR|Wrongtype not a code");
        assert_eq!(said("no code at all"), "ERR|no code at all");
        assert_eq!(said("NOSCRIPT"), "ERR|NOSCRIPT");
    }

    /// A number in an interpolation is written as Skate writes it in text,
    /// by its own width: the largest `u64` isn't `-1`, and an `f32` isn't
    /// widened to a long `f64` expansion.
    #[test]
    fn a_interpolation_is_one_argument_of_its_bytes() {
        let bytes = |values: Vec<Value>| -> Vec<Vec<u8>> {
            values
                .into_iter()
                .map(|value| match value {
                    Value::Secret(hidden) => match &hidden.0 {
                        Value::Bytes(data) => data.to_vec(),
                        other => panic!("not bytes: {other:?}"),
                    },
                    other => panic!("not kept secret: {other:?}"),
                })
                .collect()
        };
        let binary = vec![0x00, 0xff, 0x7f, 0x80, 0x0a, 0x0d, 0x20];
        assert_eq!(
            bytes(spread(&Value::bytes(binary.clone()), &TypeDesc::Bytes).unwrap()),
            vec![binary]
        );
        assert_eq!(
            bytes(spread(&Value::str("a key\nwith a line"), &TypeDesc::String).unwrap()),
            vec![b"a key\nwith a line".to_vec()]
        );
        assert_eq!(
            bytes(spread(&Value::Int(-1), &TypeDesc::Int(Width::U64)).unwrap()),
            vec![b"18446744073709551615".to_vec()]
        );
        assert_eq!(
            bytes(spread(&Value::Int(-1), &TypeDesc::Int(Width::S64)).unwrap()),
            vec![b"-1".to_vec()]
        );
        assert_eq!(
            bytes(
                spread(
                    &Value::Float(f64::from(0.1f32)),
                    &TypeDesc::Float(Width::F32)
                )
                .unwrap()
            ),
            vec![b"0.1".to_vec()]
        );
        let secret = Value::secret(Value::str("hunter2"));
        assert_eq!(
            bytes(spread(&secret, &TypeDesc::Secret(Box::new(TypeDesc::String))).unwrap()),
            vec![b"hunter2".to_vec()]
        );
        let ids = Value::array(vec![Value::Int(7), Value::Int(-8)]);
        assert_eq!(
            bytes(spread(&ids, &TypeDesc::Array(Box::new(TypeDesc::Int(Width::S32)))).unwrap()),
            vec![b"7".to_vec(), b"-8".to_vec()]
        );
        let none = Value::array(Vec::new());
        assert!(
            spread(&none, &TypeDesc::Array(Box::new(TypeDesc::String)))
                .unwrap()
                .is_empty()
        );
    }
}
