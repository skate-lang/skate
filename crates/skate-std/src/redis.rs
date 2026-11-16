//! `@skate.redis`: commands built from `redis` templates, and the
//! settings of a server to send them to.
//!
//! The checker has split a template into words and checked each hole's
//! type, so the natives here only assemble: a command is a `RedisParts`
//! record, its text form with `?` for each value and its arguments as
//! bytes, each in a `Secret` so no rendering, log or codec shows one.
//!
//! `Redis.configure` reads a URL and checks it against `skate.toml`
//! without any I/O. The password, from the URL or the parameter, is kept
//! here by the handle's id and never in the handle itself, so the
//! handle's text can't show it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use skate_bytecode::{TypeDesc, Width};
use skate_vm::{Args, Resource, Trap, Value, Vm};

use crate::files::{self, Access};
use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.redis.Redis.configure", configure),
    ("@skate.redis.words", words),
    ("@skate.redis.argument", argument),
    ("@skate.redis.command", command),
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

/// A hole: one argument, or one per item of an array, each shown `?`.
fn argument(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("a hole in a command without its type"));
    };
    let arguments = spread(vm.arg(args, 0), &ty)?;
    let shown = vec!["?"; arguments.len()].join(" ");
    Ok(parts(vm, shown, arguments))
}

/// The arguments a hole's value of type `ty` makes.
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
        _ => return Err(wrong("a hole in a command of a type it can't hold")),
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
fn command(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Endpoint {
    /// A host and port, over TLS when `tls`.
    Tcp { tls: bool, host: String, port: u16 },
    /// A Unix socket's path.
    Socket(String),
}

/// A Redis URL, read.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// A server's settings, by its handle's id. Read when connecting.
#[derive(Debug)]
#[allow(dead_code, reason = "read when connecting, which isn't built yet")]
pub(crate) struct Settings {
    pub url: Url,
    /// The socket as the gate resolved it, for a socket.
    pub socket: Option<PathBuf>,
    pub root_certificate: Option<String>,
    pub timeout: Duration,
    pub max_reply_bytes: u64,
}

fn servers() -> &'static Mutex<HashMap<u64, Arc<Settings>>> {
    static SERVERS: OnceLock<Mutex<HashMap<u64, Arc<Settings>>>> = OnceLock::new();
    SERVERS.get_or_init(|| Mutex::new(HashMap::new()))
}

static NEXT: AtomicU64 = AtomicU64::new(1);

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
    let socket = match &url.endpoint {
        Endpoint::Tcp { tls, host, port } => {
            let scheme = if *tls { "rediss" } else { "redis" };
            if !crate::client::allowed(scheme, host, *port) {
                let shown = if *port == skate_config::default_port(scheme) {
                    format!("{scheme}://{host}")
                } else {
                    format!("{scheme}://{host}:{port}")
                };
                return Err(format!(
                    "`{shown}` isn't in `skate.toml`'s `[network] destinations`, so the program may not connect to it: add `'{shown}'` there"
                ));
            }
            None
        }
        Endpoint::Socket(path) => match files::check(path, Access::Write) {
            Ok((resolved, Access::Write)) => Some(resolved),
            Ok((_, Access::Read)) => {
                return Err(format!(
                    "the socket `{path}` is in `skate.toml`'s `[files] read`, but connecting to a socket writes to it: move `'{path}'` to `[files] write`"
                ));
            }
            Err(files::Refused(_)) => {
                return Err(format!(
                    "the socket `{path}` isn't in `skate.toml`'s `[files] write`, so the program may not connect to it: add `'{path}'` there"
                ));
            }
        },
    };
    Ok(Settings {
        url,
        socket,
        root_certificate: root,
        timeout: Duration::from_micros(micros),
        max_reply_bytes,
    })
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

    /// A number in a hole is written as Skate writes it in text, by its
    /// own width: the largest `u64` isn't `-1`, and an `f32` isn't
    /// widened to a long `f64` expansion.
    #[test]
    fn a_hole_is_one_argument_of_its_bytes() {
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
