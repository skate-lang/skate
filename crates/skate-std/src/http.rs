//! `@skate.http`: the `Request` value the server builds and the response
//! the app's `onRequest` returns. `@skate.test`'s `request` and `response` are here too:
//! a test builds them the way the server does.

use std::net::IpAddr;
use std::rc::Rc;

use bytes::Bytes;
use indexmap::IndexMap;
use skate_hub::headers::{Fault, check_name, check_value};
use skate_vm::{Args, Blob, Json, Key, Shared, Trap, Value, Vm};

use crate::{Natives, panic, wrong};

/// The methods `Method` allows; the server answers any other with 501.
pub const METHODS: &[&str] = &[
    "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "QUERY",
];

pub(crate) const NATIVES: Natives = &[
    ("@skate.http.Headers.get", headers_get),
    ("@skate.http.Headers.getAll", headers_get_all),
    ("@skate.http.Headers.has", headers_has),
    ("@skate.http.Headers.keys", headers_keys),
    ("@skate.http.Headers.from", headers_from),
    ("@skate.http.Query.get", query_get),
    ("@skate.http.Query.getAll", query_get_all),
    ("@skate.http.Query.has", query_has),
    ("@skate.http.Query.keys", query_keys),
    ("@skate.http.Query.from", query_from),
    ("@skate.http.Query.decode", query_into),
    // A hook's symbol carries no type name, so one std file holds one
    // `@toString`.
    ("@skate.http.@toString", url_to_string),
    ("@skate.http.Url.encodeComponent", url_encode_component),
    ("@skate.http.Url.decodeComponent", url_decode_component),
    ("@skate.http.readCookies", read_cookies),
    ("@skate.http.Url.parse", url_parse),
    ("@skate.http.Url.destination", url_destination),
    // Declared once for every message type, so the symbol carries the
    // generic `self` as the compiler writes it, as `@skate.array`'s do.
    ("@skate.http.$M extends Message.setHeader", set_header),
    ("@skate.http.$M extends Message.addHeader", add_header),
    ("@skate.http.$M extends Message.removeHeader", remove_header),
    ("@skate.http.Response.setHtml", response_html),
    ("@skate.http.$M extends Message.setJson", message_set_json),
    ("@skate.http.$M extends Message.setText", message_set_text),
    ("@skate.http.$M extends Message.setForm", message_set_form),
    ("@skate.http.Response.setBody", response_body),
    ("@skate.http.attachBody", attach_body),
    ("@skate.http.Response.setStatus", response_set_status),
    ("@skate.http.Response.redirect", response_redirect),
    ("@skate.http.Message.bodyFormat", message_body_format),
    ("@skate.http.Request.decodeJson", message_json),
    ("@skate.http.Request.decodeForm", message_form),
    ("@skate.http.InvalidForm.message", invalid_form_message),
    ("@skate.http.findReasonPhrase", find_reason_phrase),
    (
        "@skate.http.UnsupportedMediaType.message",
        unsupported_media_type_message,
    ),
    ("@skate.http.Request.create", request_create),
    ("@skate.test.createResponse", test_response),
];

/// `Headers` and `Query` are multi-maps: a name may repeat, and the
/// order values arrived in is the order they are given back. Both are
/// `native` types in Skate, so the representation here is private: a
/// `Map` from the name to the array of its values. The two differ only
/// in how a name is read -- header names fold to lowercase, query names
/// are taken as they are, less a trailing `[]`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fields {
    Headers,
    Query,
}

impl Fields {
    /// The name as it is stored and looked up.
    fn name(self, name: &str) -> String {
        match self {
            // RFC 9110: header names are case-insensitive.
            Fields::Headers => name.to_ascii_lowercase(),
            // `?filter[]=a` and `?filter=a` are the same name, so the
            // client's syntax never reaches the handler's key. Nested
            // `filter[x]` stays literal.
            Fields::Query => name.strip_suffix("[]").unwrap_or(name).to_string(),
        }
    }
}

/// A multi-map value from name/value pairs, in order.
pub(crate) fn fields(pairs: impl IntoIterator<Item = (String, String)>, kind: Fields) -> Value {
    let mut by_name: IndexMap<Key, Value> = IndexMap::new();
    for (name, value) in pairs {
        let key = Key(Value::str(kind.name(&name)));
        match by_name.get_mut(&key) {
            Some(Value::Array(values)) => {
                skate_vm::heap::edit(values).push(Value::str(value));
            }
            _ => {
                by_name.insert(key, Value::array(vec![Value::str(value)]));
            }
        }
    }
    Value::map(by_name)
}

/// The values stored under the name a native was given.
fn under(vm: &Vm<'_>, args: Args, kind: Fields) -> Vec<String> {
    let name = kind.name(vm.arg(args, 1).as_str());
    let Value::Map(by_name) = vm.arg(args, 0) else {
        return Vec::new();
    };
    match by_name.get(&Key(Value::str(name))) {
        Some(Value::Array(values)) => values.iter().map(|v| v.as_str().to_string()).collect(),
        _ => Vec::new(),
    }
}

fn first(vm: &mut Vm<'_>, args: Args, kind: Fields) -> Result<Value, Trap> {
    Ok(match under(vm, args, kind).first() {
        Some(value) => Value::str(value.as_str()),
        None => Value::Null,
    })
}

fn every(vm: &mut Vm<'_>, args: Args, kind: Fields) -> Result<Value, Trap> {
    let values = under(vm, args, kind);
    Ok(Value::array(values.iter().map(Value::str).collect()))
}

fn present(vm: &mut Vm<'_>, args: Args, kind: Fields) -> Result<Value, Trap> {
    Ok(Value::Bool(!under(vm, args, kind).is_empty()))
}

fn each_key(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Map(by_name) = vm.arg(args, 0) else {
        return Err(wrong("read the keys of something that isn't a multi-map"));
    };
    Ok(Value::array(
        by_name.keys().map(|key| key.0.clone()).collect(),
    ))
}

/// `Headers({ … })` and `Query({ … })`: one value per name, the record's
/// fields having become a `Map` on the way in.
fn from_map(vm: &mut Vm<'_>, args: Args, kind: Fields) -> Result<Value, Trap> {
    let Value::Map(entries) = vm.arg(args, 0) else {
        return Err(wrong("built a multi-map from something that isn't a map"));
    };
    let pairs: Vec<(String, String)> = entries
        .iter()
        .map(|(name, value)| (name.0.as_str().to_string(), value.as_str().to_string()))
        .collect();
    Ok(fields(pairs, kind))
}

fn headers_get(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    first(vm, args, Fields::Headers)
}

fn headers_get_all(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    every(vm, args, Fields::Headers)
}

fn headers_has(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    present(vm, args, Fields::Headers)
}

fn headers_keys(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    each_key(vm, args)
}

/// `Headers({ … })`: each name and value checked as `setHeader` checks
/// them, but for the headers only a response can't set, since the
/// value doesn't know which message it's for. The server checks those
/// before it writes a response.
fn headers_from(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    if let Value::Map(entries) = vm.arg(args, 0) {
        for (name, value) in entries.iter() {
            let name = name.0.as_str().to_ascii_lowercase();
            check_name(&name)
                .and_then(|()| check_value(value.as_str()))
                .map_err(|fault| refuse_header(&name, &fault))?;
        }
    }
    from_map(vm, args, Fields::Headers)
}

/// The panic for a header that can't be sent, naming it and the rule.
fn refuse_header(name: &str, fault: &Fault) -> Trap {
    panic(fault.describe(name))
}

/// Checks a header a message is given: a name and value the server can
/// write, and on a response, not one the server writes itself
/// ([`skate_hub::headers::SERVER_OWNED`]). A request a client sends
/// leaves those out itself.
fn check_header(vm: &Vm<'_>, message: &Value, name: &str, value: &str) -> Result<(), Trap> {
    let checked = if vm.is_std_record(message, "Response") {
        skate_hub::headers::check_response_header(name, value)
    } else {
        check_name(name).and_then(|()| check_value(value))
    };
    checked.map_err(|fault| refuse_header(name, &fault))
}

fn query_get(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    first(vm, args, Fields::Query)
}

fn query_get_all(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    every(vm, args, Fields::Query)
}

fn query_has(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    present(vm, args, Fields::Query)
}

fn query_keys(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    each_key(vm, args)
}

fn query_from(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    from_map(vm, args, Fields::Query)
}

/// `query.decode(Type)`: the query's parameters as a form's are read,
/// one value as text and several as an array, then decoded with every
/// issue named by its parameter. A query of more than `maxFields`
/// fields, counted as a urlencoded body's are, is refused first.
fn query_into(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Map(by_name) = vm.arg(args, 0).clone() else {
        return Err(wrong("decoded a query that isn't a multi-map"));
    };
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("`query.decode` without a type"));
    };
    // Checked first, so a mistaken limit panics whatever the query.
    let max_fields = read_max_fields(vm.arg(args, 4))?;
    let max = crate::json::max_issues(vm.arg(args, 2))?;
    let rules = vm.arg(args, 3).clone();
    // The query was split into pairs as it was read, empty ones left
    // out, so its fields are its values.
    let fields: usize = by_name
        .iter()
        .map(|(_, values)| match values {
            Value::Array(items) => items.len(),
            _ => 1,
        })
        .sum();
    if fields > max_fields {
        let mut issues = crate::json::Issues::new(max);
        issues.push(
            "",
            format!("is a query with {}", describe_fields_over(max_fields)),
        );
        return Ok(crate::json::issues_failure(vm, "InvalidQuery", issues));
    }
    let object = by_name
        .iter()
        .map(|(name, values)| {
            let texts: Vec<Value> = match values {
                Value::Array(items) => items
                    .iter()
                    .map(|v| Value::json(Json::String(v.as_str().to_string())))
                    .collect(),
                other => vec![Value::json(Json::String(other.as_str().to_string()))],
            };
            let value = match texts.as_slice() {
                [only] => only.clone(),
                _ => Value::json(Json::Array(texts)),
            };
            (name.0.as_str().to_string(), value)
        })
        .collect();
    let shape = Value::json(Json::Object(object));
    match crate::json::decode_query(vm, &ty, &shape, max)? {
        Err(issues) => Ok(crate::json::issues_failure(vm, "InvalidQuery", issues)),
        Ok(value) => {
            let value = crate::json::run_setters(vm, &ty, value)?;
            crate::json::checked(vm, value, &rules, max, "InvalidQuery")
        }
    }
}

/// A response a handler returned, as the runtime sends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
}

/// The `Response` a handler returned, read out for the runtime. A
/// status outside 100..=599 can only come from a native that checked
/// it, so it is clamped rather than refused here.
pub fn sent(vm: &Vm<'_>, mut response: Value) -> Sent {
    let status = u16::try_from(vm.field(&response, "status").as_int()).unwrap_or(500);
    let headers = headers_of(vm, &response);
    let body = match vm.take_field(&mut response, "body") {
        Value::Bytes(body) => sent_body(body),
        _ => Bytes::new(),
    };
    Sent {
        status: status.clamp(100, 599),
        headers,
        body,
    }
}

/// A body for the runtime, copied only when it must be: a constant's
/// bytes are shared with it, and bytes only the response holds are
/// moved. Bytes the program still holds elsewhere are copied.
fn sent_body(body: Shared<Blob>) -> Bytes {
    match Rc::try_unwrap(body) {
        Ok(unique) => match unique.into_inner() {
            Blob::Own(data) => Bytes::from(data),
            Blob::Frozen(data) => Bytes::from_owner(data),
        },
        Err(shared) => match &**shared {
            Blob::Own(data) => Bytes::copy_from_slice(data),
            Blob::Frozen(data) => Bytes::from_owner(data.clone()),
        },
    }
}

/// Who sent a request, as the server worked it out from the peer and
/// any trusted proxy's headers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Arrival {
    /// `request.clientAddress`.
    pub client: Option<IpAddr>,
    /// A trusted proxy said the client used HTTPS: `url.scheme` is
    /// `https`.
    pub https: bool,
    /// The host a trusted proxy said the client asked for, which
    /// `url.host` and `url.port` are read from in place of `Host`.
    pub host: Option<String>,
}

/// A `Request` value: `target` is the path with its query string, as
/// it arrived. Header names are lowercased and a repeat keeps both
/// values, which is what `Headers` is for. The body becomes the
/// request's `bytes` as it is, uncopied.
pub fn request(
    vm: &Vm<'_>,
    method: &str,
    target: &str,
    headers: &[(String, String)],
    body: Vec<u8>,
    arrival: Arrival,
) -> Value {
    let client = arrival.client.map_or(Value::Null, crate::network::to_value);
    request_value(
        vm,
        method,
        target,
        headers,
        body,
        client,
        arrival.https,
        arrival.host.as_deref(),
    )
}

/// A `Request` whose `clientAddress` is `client`, an `IpAddress` value
/// or `null`, and whose URL's host is `forwarded`, if a trusted proxy
/// said one, or its `Host` header's.
#[allow(clippy::too_many_arguments)]
fn request_value(
    vm: &Vm<'_>,
    method: &str,
    target: &str,
    headers: &[(String, String)],
    body: Vec<u8>,
    client: Value,
    https: bool,
    forwarded: Option<&str>,
) -> Value {
    let host = forwarded.unwrap_or_else(|| {
        headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("host"))
            .map(|(_, value)| value.as_str())
            .unwrap_or("")
    });
    vm.std_record(
        "Request",
        &[
            ("method", Value::str(method)),
            ("url", url(vm, target, host, https)),
            ("headers", fields(headers.iter().cloned(), Fields::Headers)),
            ("body", Value::bytes(body)),
            // No route has matched it yet.
            ("params", vm.empty_record()),
            ("clientAddress", client),
        ],
    )
}

/// A `Url` value from the request target and the host the request
/// names. The server speaks HTTP without TLS (a proxy terminates it),
/// so the scheme is `http` unless a trusted proxy said the client used
/// HTTPS, and the port without one in the host is that scheme's. The
/// server has refused a request whose `Host` isn't a host and a port; a
/// request the program built (`Request.create`) may name anything, and
/// one that isn't keeps it whole as the host.
fn url(vm: &Vm<'_>, target: &str, named: &str, https: bool) -> Value {
    let (raw_path, raw_query) = target.split_once('?').unwrap_or((target, ""));
    let (scheme, default_port) = if https { ("https", 443) } else { ("http", 80) };
    let (host, port) = match skate_hub::host::parse_authority(named) {
        Ok(authority) => (
            authority.host,
            authority.port.map_or(default_port, i64::from),
        ),
        Err(_) => (named, default_port),
    };
    let parameters = raw_query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (query_decode(name), query_decode(value))
        });
    vm.std_record(
        "Url",
        &[
            ("scheme", Value::str(scheme)),
            ("host", Value::str(host)),
            ("port", Value::Int(port)),
            ("path", Value::str(path_decode(raw_path))),
            ("rawPath", Value::str(raw_path)),
            ("query", fields(parameters, Fields::Query)),
            ("rawQuery", Value::str(raw_query)),
        ],
    )
}

/// `Url.parse(text)`: an absolute `http` or `https` URL taken apart, or
/// an `InvalidUrl` saying why not.
fn url_parse(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = vm.arg(args, 0).as_str().to_string();
    match parse_absolute(&text) {
        Ok(parts) => Ok(url_value(vm, &parts)),
        Err((reason, at)) => {
            let error = vm.std_record(
                "InvalidUrl",
                &[
                    ("reason", Value::str(reason)),
                    ("at", Value::Int(i64::try_from(at).unwrap_or(i64::MAX))),
                ],
            );
            Ok(Value::failure(error, Vec::new()))
        }
    }
}

/// An absolute URL's parts, as `Url.parse` reads them.
pub struct UrlParts {
    pub scheme: String,
    pub host: String,
    pub port: i64,
    pub raw_path: String,
    pub raw_query: String,
}

/// Reads `scheme://host[:port][/path][?query]`; `Err((reason, at))`.
pub fn parse_absolute(text: &str) -> Result<UrlParts, (String, usize)> {
    let Some((scheme, rest)) = text.split_once("://") else {
        return Err(("it has no `scheme://`".to_string(), 0));
    };
    let scheme = scheme.to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        _ => return Err((format!("`{scheme}` isn't `http` or `https`"), 0)),
    };
    let start = scheme.len() + 3;
    if let Some(at) = text.find('#') {
        return Err(("a fragment (`#…`) isn't sent to a server".to_string(), at));
    }
    if let Some(at) = text.find(char::is_whitespace) {
        return Err(("it has a space in it".to_string(), at));
    }
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if let Some(at) = authority.find('@') {
        return Err((
            "a user name or password belongs in a header, not the URL".to_string(),
            start + at,
        ));
    }
    if authority.is_empty() {
        return Err(("it has no host".to_string(), start));
    }
    // The host and port read as a request's `Host` is: a name of
    // letters, digits, `-`, `.` and `_`, or an IPv6 address in
    // brackets, and a port of 1 to 65535 with no sign or leading zero.
    let parsed = skate_hub::host::parse_authority(authority).map_err(|why| {
        // `why` ends a sentence about the host and port; a port's comes
        // with where the port starts.
        if why.contains("port isn't") {
            let at = start + authority.rfind(':').map_or(0, |colon| colon + 1);
            return ("the port isn't a number from 1 to 65535".to_string(), at);
        }
        let reason = if why.contains("no host") {
            "it has no host".to_string()
        } else {
            format!("the host isn't one a URL can name: {why}")
        };
        (reason, start)
    })?;
    let host = parsed.host;
    // A name's labels each hold something: `a..b` and `.a` name nothing.
    if !host.starts_with('[')
        && let Some(at) = find_empty_label(host)
    {
        return Err((
            "the host has an empty part between its dots".to_string(),
            start + at,
        ));
    }
    let port = parsed.port.map_or(default_port, i64::from);
    let tail = &rest[end..];
    let (raw_path, raw_query) = tail.split_once('?').unwrap_or((tail, ""));
    let raw_path = if raw_path.is_empty() { "/" } else { raw_path };
    Ok(UrlParts {
        scheme,
        host: host.to_ascii_lowercase(),
        port,
        raw_path: raw_path.to_string(),
        raw_query: raw_query.to_string(),
    })
}

/// Where `name` has an empty label: at its start, or between two dots.
/// One dot at the end (`example.com.`, the root's own) is a name.
fn find_empty_label(name: &str) -> Option<usize> {
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.is_empty() || name.starts_with('.') {
        return Some(0);
    }
    name.find("..").map(|at| at + 1)
}

/// A `Url` value from an absolute URL's parts.
pub(crate) fn url_value(vm: &Vm<'_>, parts: &UrlParts) -> Value {
    let parameters = parts
        .raw_query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (query_decode(name), query_decode(value))
        });
    vm.std_record(
        "Url",
        &[
            ("scheme", Value::str(parts.scheme.as_str())),
            ("host", Value::str(parts.host.as_str())),
            ("port", Value::Int(parts.port)),
            ("path", Value::str(path_decode(&parts.raw_path))),
            ("rawPath", Value::str(parts.raw_path.as_str())),
            ("query", fields(parameters, Fields::Query)),
            ("rawQuery", Value::str(parts.raw_query.as_str())),
        ],
    )
}

/// `scheme://host[:port]`, the port left out when it's the scheme's own.
pub(crate) fn destination_text(scheme: &str, host: &str, port: i64) -> String {
    if matches!((scheme, port), ("http", 80) | ("https", 443)) {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}:{port}")
    }
}

/// `url.destination`.
fn url_destination(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let url = vm.arg(args, 0).clone();
    let scheme = vm.field(&url, "scheme").as_str().to_string();
    let host = vm.field(&url, "host").as_str().to_string();
    let port = vm.field(&url, "port").as_int();
    Ok(Value::str(destination_text(&scheme, &host, port)))
}

/// `scheme://host[:port]path[?query]`, as it would be written.
fn url_to_string(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let url = vm.arg(args, 0).clone();
    let text = |name: &str| vm.field(&url, name).as_str().to_string();
    let (scheme, host, port) = (
        text("scheme"),
        text("host"),
        vm.field(&url, "port").as_int(),
    );
    let mut out = format!("{scheme}://{host}");
    // The scheme's own port is left out, as every URL writer leaves it.
    if !matches!((scheme.as_str(), port), ("http", 80) | ("https", 443)) {
        out.push_str(&format!(":{port}"));
    }
    out.push_str(&text("rawPath"));
    let query = text("rawQuery");
    if !query.is_empty() {
        out.push('?');
        out.push_str(&query);
    }
    Ok(Value::str(out))
}

/// `Url.encodeComponent(text)`: RFC 3986's unreserved characters stay,
/// every other byte of the UTF-8 is `%XX`. Safe in a path segment, a
/// query value and a cookie value alike.
fn url_encode_component(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = vm.arg(args, 0).as_str().to_string();
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    Ok(Value::str(out))
}

/// `Url.decodeComponent(text)`: `%XX` is a byte and `+` stays itself;
/// `null` when an escape is broken or the bytes aren't UTF-8, so text
/// that wasn't encoded by the rules is never half-read.
fn url_decode_component(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = vm.arg(args, 0).as_str().to_string();
    Ok(decode_component(&text).map_or(Value::Null, Value::str))
}

/// `text` with each `%XX` read as the byte it names, or `None` for an
/// escape that isn't `%` and two hexadecimal digits, or bytes that
/// aren't UTF-8 once decoded.
fn decode_component(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3)?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            let hex = std::str::from_utf8(hex).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// `readCookies(headers)`: every `cookie` header's `name=value` pairs,
/// by name, values percent-decoded. The first of a name decides: when
/// its value doesn't decode, the name is left out, and no later one of
/// the same name takes its place. A name `setCookie` couldn't write is
/// left out. Read once for the same headers: a request's `cookies` is a
/// getter, which a handler may ask for many times.
fn read_cookies(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let headers: Vec<String> = multi_map_pairs(vm.arg(args, 0))
        .into_iter()
        .filter(|(name, _)| name == "cookie")
        .map(|(_, value)| value)
        .collect();
    if let Some(cookies) = vm.find_cookies(&headers) {
        return Ok(cookies);
    }
    let mut seen = std::collections::HashSet::new();
    let mut found: IndexMap<Key, Value> = IndexMap::new();
    for pair in headers.iter().flat_map(|header| header.split(';')) {
        let Some((name, raw)) = pair.trim().split_once('=') else {
            continue;
        };
        if !is_cookie_name(name) || !seen.insert(name) {
            continue;
        }
        if let Some(value) = decode_component(raw) {
            found.insert(Key(Value::str(name)), Value::str(value));
        }
    }
    let cookies = Value::map(found);
    vm.keep_cookies(headers, cookies.clone());
    Ok(cookies)
}

/// A name `setCookie` writes: letters, digits, `-`, `_` and `.`.
fn is_cookie_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// A path decoded: `%XX` is a byte, and `+` is *not* a space (that is a
/// query-string rule only). The server has refused a request whose path
/// or query doesn't decode to UTF-8 (400); a URL the program parsed or
/// built may still hold one, whose bytes that aren't UTF-8 become
/// U+FFFD.
pub fn path_decode(text: &str) -> String {
    percent_decode(text, false)
}

/// A query string part decoded: `+` is a space and `%XX` a byte; a
/// broken escape stays as written (the server has refused a request
/// with one).
pub fn query_decode(text: &str) -> String {
    percent_decode(text, true)
}

fn percent_decode(text: &str, plus_is_space: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' if plus_is_space => out.push(b' '),
            b'%' if bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
                && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit) =>
            {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("00");
                out.push(u8::from_str_radix(hex, 16).unwrap_or(0));
                i += 2;
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The pairs a `Headers` or `Query` value holds, in order.
pub(crate) fn multi_map_pairs(value: &Value) -> Vec<(String, String)> {
    let Value::Map(by_name) = value else {
        return Vec::new();
    };
    let mut pairs = Vec::new();
    for (name, values) in by_name.iter() {
        if let Value::Array(values) = values {
            for value in values.iter() {
                pairs.push((name.0.as_str().to_string(), value.as_str().to_string()));
            }
        }
    }
    pairs
}

/// A message's headers as name/value pairs, in the order they are held.
pub(crate) fn headers_of(vm: &Vm<'_>, message: &Value) -> Vec<(String, String)> {
    multi_map_pairs(&vm.field(message, "headers"))
}

/// A copy of the message with its headers changed: `setHeader` replaces
/// every value under the name, `addHeader` adds one after them, and
/// `removeHeader` drops the name. The message type is whatever came in,
/// so the copy keeps its tag and its other fields.
fn with_headers(
    vm: &mut Vm<'_>,
    args: Args,
    change: impl FnOnce(&mut Vec<(String, String)>, &str),
) -> Result<Value, Trap> {
    let message = vm.arg(args, 0).clone();
    let name = vm.arg(args, 1).as_str().to_ascii_lowercase();
    let mut pairs = headers_of(vm, &message);
    change(&mut pairs, &name);
    let headers = fields(pairs, Fields::Headers);
    Ok(vm.with_field(&message, "headers", headers))
}

fn set_header(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let value = vm.arg(args, 2).as_str().to_string();
    let name = vm.arg(args, 1).as_str().to_ascii_lowercase();
    check_header(vm, vm.arg(args, 0), &name, &value)?;
    with_headers(vm, args, |pairs, name| {
        // In place of the ones it had, where the first of them was.
        let at = pairs.iter().position(|(held, _)| held == name);
        pairs.retain(|(held, _)| held != name);
        let entry = (name.to_string(), value);
        match at.filter(|&at| at <= pairs.len()) {
            Some(at) => pairs.insert(at, entry),
            None => pairs.push(entry),
        }
    })
}

fn add_header(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let value = vm.arg(args, 2).as_str().to_string();
    let name = vm.arg(args, 1).as_str().to_ascii_lowercase();
    check_header(vm, vm.arg(args, 0), &name, &value)?;
    with_headers(vm, args, |pairs, name| {
        pairs.push((name.to_string(), value));
    })
}

fn remove_header(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    with_headers(vm, args, |pairs, name| {
        pairs.retain(|(held, _)| held != name);
    })
}

/// `Request.create(method, path, query, headers, body, params,
/// clientAddress)`: a request
/// the program builds, taken apart as the server takes one apart. The
/// path before any `?` is a URL Pattern filled from `params`, each value
/// escaped for its segment, as `route.fill` does. A path that doesn't
/// start with `/`, or holds a fragment or a space, is a bug in the
/// program, not data to report.
fn request_create(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let method = vm.arg(args, 0).as_str().to_string();
    let written = vm.arg(args, 1).as_str().to_string();
    let params = vm.arg(args, 5).clone();
    let (pattern, rest) = match written.split_once('?') {
        Some((pattern, query)) => (pattern.to_string(), format!("?{query}")),
        None => (written.clone(), String::new()),
    };
    let mut target = crate::route::fill_pattern(vm, &pattern, &params)? + &rest;
    if !target.starts_with('/') {
        return Err(panic(format!(
            "a request's path starts with `/`, and `{target}` doesn't: give the path, and configure the client with the destination"
        )));
    }
    if target.contains('#') || target.contains(char::is_whitespace) {
        return Err(panic(format!(
            "`{target}` can't be a request's path: it has a fragment or a space"
        )));
    }
    let added = multi_map_pairs(vm.arg(args, 2));
    if !added.is_empty() {
        let encoded: Vec<String> = added
            .iter()
            .map(|(name, value)| format!("{}={}", query_encode(name), query_encode(value)))
            .collect();
        target.push(if target.contains('?') { '&' } else { '?' });
        target.push_str(&encoded.join("&"));
    }
    let headers = multi_map_pairs(vm.arg(args, 3));
    let Value::Bytes(body) = vm.arg(args, 4) else {
        return Err(wrong("a request's body isn't `bytes`"));
    };
    let body = body.to_vec();
    let client = vm.arg(args, 6).clone();
    Ok(request_value(
        vm, &method, &target, &headers, body, client, false, None,
    ))
}

/// A query name or value written for a URL: `+` for a space, every byte
/// outside the unreserved set as `%XX`.
fn query_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(char::from(byte));
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The header every response starts with: a browser takes the
/// `content-type` it's given rather than guessing one from the body, so
/// an upload served back as `text/plain` can't be run as a script.
pub const NO_SNIFF: (&str, &str) = ("x-content-type-options", "nosniff");

/// The initial response the server hands `onRequest`: 200, no body, and
/// [`NO_SNIFF`], which a handler sees and can remove like any header.
/// The project's own defaults will join it here.
pub fn initial_response(vm: &Vm<'_>) -> Value {
    let (name, value) = NO_SNIFF;
    vm.std_record(
        "Response",
        &[
            ("status", Value::Int(200)),
            (
                "headers",
                fields([(name.to_string(), value.to_string())], Fields::Headers),
            ),
            ("body", Value::bytes(Vec::new())),
        ],
    )
}

/// A response derived from the one a helper was called on: the body, the
/// content type that goes with it, and a status. The receiver's other
/// headers are kept, so the initial response's defaults survive.
fn derived(
    vm: &mut Vm<'_>,
    args: Args,
    status: i64,
    content_type: Option<&str>,
    body: Value,
) -> Result<Value, Trap> {
    check_status(status)?;
    let response = vm.arg(args, 0).clone();
    let mut pairs = headers_of(vm, &response);
    if let Some(value) = content_type {
        // Replaces any the response already carried: the body decides
        // what the content type is.
        pairs.retain(|(name, _)| name != "content-type");
        pairs.push((String::from("content-type"), value.to_string()));
    }
    let headers = fields(pairs, Fields::Headers);
    let response = vm.with_field(&response, "headers", headers);
    let response = vm.with_field(&response, "body", body);
    Ok(vm.with_field(&response, "status", Value::Int(status)))
}

fn response_html(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    // A page only this call holds becomes the body as it is, uncopied.
    let body = match vm.take_arg(args, 1) {
        Value::Str(page) => skate_vm::unshare(page),
        _ => String::new(),
    };
    let status = vm.field(vm.arg(args, 0), "status").as_int();
    derived(
        vm,
        args,
        status,
        Some("text/html; charset=utf-8"),
        Value::bytes(body.into_bytes()),
    )
}

/// A message (a request or a response) with a new body and the content
/// type that goes with it; its other headers, and a response's status,
/// are kept.
fn with_body(vm: &mut Vm<'_>, args: Args, content_type: &str, body: Vec<u8>) -> Value {
    let message = vm.arg(args, 0).clone();
    let mut pairs = headers_of(vm, &message);
    pairs.retain(|(name, _)| name != "content-type");
    pairs.push((String::from("content-type"), content_type.to_string()));
    let headers = fields(pairs, Fields::Headers);
    let message = vm.with_field(&message, "headers", headers);
    vm.with_field(&message, "body", Value::bytes(body))
}

/// `message.setJson(Type, value)`.
fn message_set_json(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("`setJson` without a type"));
    };
    let mut body = String::new();
    crate::json::encode(vm, Some(&ty), vm.arg(args, 2), &mut body)?;
    Ok(with_body(vm, args, "application/json", body.into_bytes()))
}

/// `message.setText(content)`.
fn message_set_text(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let body = vm.arg(args, 1).as_str().to_string();
    Ok(with_body(
        vm,
        args,
        "text/plain; charset=utf-8",
        body.into_bytes(),
    ))
}

/// `message.setForm(Type, value)`: the record written as JSON would
/// write it, then flattened into name/value pairs, `card[number]` for a
/// nested record's field and the name repeated for an array's items.
fn message_set_form(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("`setForm` without a type"));
    };
    let value = vm.arg(args, 2).clone();
    if let Some(file_tag) = crate::json::form_file_tag(vm)
        && holds_file(&value, file_tag)
    {
        let (body, content_type) = crate::multipart::write(&form_parts(vm, &ty, &value, file_tag)?);
        return Ok(with_body(vm, args, &content_type, body));
    }
    let mut text = String::new();
    crate::json::encode(vm, Some(&ty), &value, &mut text)?;
    let tree = crate::json::parse(&text)
        .map_err(|_| wrong("`setForm`'s value didn't read back as JSON"))?;
    if !matches!(crate::json::node(&tree), Json::Object(_)) {
        return Err(panic(
            "a form is a record's fields: `setForm` takes a record",
        ));
    }
    let mut pairs = Vec::new();
    flatten_form(&tree, "", &mut pairs);
    let body: Vec<String> = pairs
        .iter()
        .map(|(name, value)| format!("{}={}", query_encode(name), query_encode(value)))
        .collect();
    Ok(with_body(
        vm,
        args,
        "application/x-www-form-urlencoded",
        body.join("&").into_bytes(),
    ))
}

/// Whether a value holds a `FormFile` anywhere in it: over a worklist,
/// since a value can nest deeper than the stack goes, looking at a part
/// the value holds more than once only once (`a = [a, a]` forty times
/// is 41 arrays with 2^40 paths through them).
fn holds_file(value: &Value, file_tag: u16) -> bool {
    let mut pending = vec![value];
    let mut seen = std::collections::HashSet::new();
    while let Some(value) = pending.pop() {
        if let Some(address) = value.find_shared()
            && !seen.insert(address)
        {
            continue;
        }
        match value {
            Value::Record(record) if record.tag == file_tag => return true,
            Value::Record(record) => pending.extend(record.fields.iter()),
            Value::Array(items) => pending.extend(items.iter()),
            _ => {}
        }
    }
    false
}

/// A record holding a file, as the parts of a multipart form: each
/// field's text as a urlencoded form would write it, a file (or each
/// file of an array) as a part of its own, and a `null` left out. A
/// file deeper in it has no name a form gives it, so it's refused.
fn form_parts(
    vm: &Vm<'_>,
    ty: &skate_bytecode::TypeDesc,
    value: &Value,
    file_tag: u16,
) -> Result<Vec<crate::multipart::Part>, Trap> {
    use crate::multipart::Part;
    let Value::Record(record) = value else {
        return Err(panic(
            "a form is a record's fields: `setForm` takes a record",
        ));
    };
    let code = vm.code();
    // The fields the call's type lists, by name: a value with more
    // fields than that type sends only those, as JSON writes it.
    let fields = skate_vm::written_fields(code, Some(ty), record, skate_vm::Narrowing::Every)
        .ok_or_else(|| wrong("`setForm` of a record without a field its type lists"))?;
    let mut parts = Vec::new();
    for (field, field_ty, field_value) in fields {
        let name = code.fields[usize::from(field.0)].clone();
        let file = |value: &Value| Part::File {
            name: name.clone(),
            file_name: vm.field(value, "clientName").as_str().to_string(),
            content_type: vm.field(value, "clientType").as_str().to_string(),
            contents: match vm.field(value, "contents") {
                Value::Bytes(data) => data.to_vec(),
                _ => Vec::new(),
            },
        };
        let is_file = |value: &Value| matches!(value, Value::Record(r) if r.tag == file_tag);
        match field_value {
            Value::Null => {}
            value if is_file(value) => parts.push(file(value)),
            Value::Array(items) if items.iter().any(is_file) => {
                for item in items.iter() {
                    if !is_file(item) {
                        return Err(panic(format!(
                            "`setForm`'s field `{name}` mixes files with other values, and a form sends a field as one or the other"
                        )));
                    }
                    parts.push(file(item));
                }
            }
            value if holds_file(value, file_tag) => {
                return Err(panic(format!(
                    "`setForm`'s field `{name}` holds a file inside it, and a form sends a file only as a field of its own (or an array of them): move it to the top"
                )));
            }
            value => {
                let mut text = String::new();
                crate::json::encode(vm, Some(&field_ty), value, &mut text)?;
                let tree = crate::json::parse(&text)
                    .map_err(|_| wrong("`setForm`'s field didn't read back as JSON"))?;
                let mut pairs = Vec::new();
                flatten_form(&tree, &name, &mut pairs);
                parts.extend(
                    pairs
                        .into_iter()
                        .map(|(name, text)| Part::Text { name, text }),
                );
            }
        }
    }
    Ok(parts)
}

fn flatten_form(value: &Value, name: &str, out: &mut Vec<(String, String)>) {
    match crate::json::node(value) {
        Json::Null => {}
        Json::Bool(b) => out.push((name.to_string(), b.to_string())),
        Json::Number(text) | Json::String(text) => out.push((name.to_string(), text.clone())),
        Json::Array(items) => {
            for item in items {
                flatten_form(item, name, out);
            }
        }
        Json::Object(members) => {
            for (member, value) in members {
                let nested = if name.is_empty() {
                    member.clone()
                } else {
                    format!("{name}[{member}]")
                };
                flatten_form(value, &nested, out);
            }
        }
    }
}

/// `response.setBody(data, contentType)`: binary content with the type
/// given, status kept, as the other body helpers do. A type a browser
/// would open as a document that runs script is sandboxed: the bytes
/// may be a visitor's upload sent back with the type the visitor
/// claimed for it.
fn response_body(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let content_type = vm.arg(args, 2).as_str().to_string();
    let response = body_with_type(vm, args, &content_type)?;
    let media = media_type(&content_type);
    if media == "text/html" {
        vm.note_html_body();
    }
    if !runs_as_document(&media) {
        return Ok(response);
    }
    let mut pairs = headers_of(vm, &response);
    let sandbox = (
        String::from("content-security-policy"),
        String::from("sandbox"),
    );
    // Beside any policy the response already has, which a browser
    // enforces as well: the sandbox can only make it stricter.
    if !pairs.contains(&sandbox) {
        pairs.push(sandbox);
    }
    let headers = fields(pairs, Fields::Headers);
    Ok(vm.with_field(&response, "headers", headers))
}

/// `attachBody(response, data, contentType)`: `setBody` without the
/// sandbox, for `setFile`, whose bytes the program embedded itself.
fn attach_body(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let content_type = vm.arg(args, 2).as_str().to_string();
    body_with_type(vm, args, &content_type)
}

fn body_with_type(vm: &mut Vm<'_>, args: Args, content_type: &str) -> Result<Value, Trap> {
    // The bytes themselves, shared rather than copied: a large file's
    // body costs nothing to set.
    let body = vm.arg(args, 1).clone();
    if !matches!(body, Value::Bytes(_)) {
        return Err(wrong("`setBody` without bytes"));
    }
    check_value(content_type).map_err(|fault| refuse_header("content-type", &fault))?;
    let status = vm.field(vm.arg(args, 0), "status").as_int();
    derived(vm, args, status, Some(content_type), body)
}

/// A content type's media type, without its parameters, in lowercase.
fn media_type(content_type: &str) -> String {
    let essence = content_type.split(';').next().unwrap_or("");
    essence.trim().to_ascii_lowercase()
}

/// Whether a browser shown a body of `media` type opens it as a
/// document that can run script: HTML, and XML in every form, SVG
/// among them.
fn runs_as_document(media: &str) -> bool {
    matches!(
        media,
        "text/html" | "application/xhtml+xml" | "image/svg+xml" | "application/xml" | "text/xml"
    ) || media.ends_with("+xml")
}

/// `response.setStatus(code)`: the status alone, body and headers kept.
fn response_set_status(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let status = vm.arg(args, 1).as_int();
    check_status(status)?;
    let response = vm.arg(args, 0).clone();
    Ok(vm.with_field(&response, "status", Value::Int(status)))
}

fn response_redirect(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (url, status) = (
        vm.arg(args, 1).as_str().to_string(),
        vm.arg(args, 2).as_int(),
    );
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Err(panic(format!(
            "{status} isn't a redirect status: use `Status.seeOther` (303, after a form), `Status.temporaryRedirect` (307), or `Status.permanentRedirect` (308)"
        )));
    }
    if url.is_empty() {
        return Err(panic(
            "can't redirect to \"\": a redirect needs a URL, such as `/`",
        ));
    }
    // A control character can't go in the `location` header. It's
    // refused rather than encoded: a line break in a URL is a bug in
    // how it was built, not text to pass on.
    if let Some(c) = url
        .chars()
        .find(|&c| skate_hub::headers::is_forbidden_in_value(c))
    {
        return Err(panic(format!(
            "can't redirect to {url:?}: a URL can't hold {}; encode text that goes in one with `Url.encodeComponent`, or fill a route with it",
            skate_hub::headers::describe_char(c)
        )));
    }
    // Another site only when the call says so, and never a scheme but
    // HTTP's: `?next=https://evil.example` must not make this site send
    // its visitors there, and `javascript:` is never a place to go.
    if let Some(scheme) = skate_html::url_scheme(&url)
        && scheme != "http"
        && scheme != "https"
    {
        return Err(panic(format!(
            "can't redirect to {url:?}: `redirect` takes only `http:` and `https:` URLs, even with `otherSite = true`; check a URL from a request before passing it to `redirect`"
        )));
    }
    if skate_html::names_other_site(&url) && !vm.arg(args, 3).as_bool() {
        return Err(panic(format!(
            "can't redirect to {url:?}: it's on another site, and `otherSite` is `false`; check that a URL from a request is a path on this site (`/…`, not `//…`) before passing it to `redirect`, or pass `otherSite = true` when another site is meant"
        )));
    }
    let response = vm.arg(args, 0).clone();
    let mut pairs = headers_of(vm, &response);
    pairs.retain(|(name, _)| name != "location");
    pairs.push((String::from("location"), url));
    let headers = fields(pairs, Fields::Headers);
    let response = vm.with_field(&response, "headers", headers);
    let response = vm.with_field(&response, "body", Value::bytes(Vec::new()));
    Ok(vm.with_field(&response, "status", Value::Int(status)))
}

/// `@skate.test`'s `createResponse()`: the initial response, as the server
/// builds it.
fn test_response(vm: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
    Ok(initial_response(vm))
}

/// `findReasonPhrase(code)`: RFC 9110's name for a status, as the
/// `Status` constants are named (and 429 from RFC 6585).
fn find_reason_phrase(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let phrase = match vm.arg(args, 0).as_int() {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Content Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        417 => "Expectation Failed",
        421 => "Misdirected Request",
        422 => "Unprocessable Content",
        426 => "Upgrade Required",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        _ => "Unknown Status",
    };
    Ok(Value::str(phrase))
}

fn check_status(status: i64) -> Result<u16, Trap> {
    match u16::try_from(status) {
        Ok(code @ 100..=599) => Ok(code),
        _ => Err(panic(format!(
            "{status} isn't an HTTP status: statuses are 100 to 599"
        ))),
    }
}

/// The 415 a body reader answers when the request's body isn't one it
/// reads: another content type, none, or a body sent compressed. A
/// compressed body is never decompressed here, out of the app's sight:
/// a few kilobytes can decompress to gigabytes, so the app does it by
/// name, with its own limit. `identity` is no compression at all.
fn unreadable_body(
    vm: &mut Vm<'_>,
    request: &Value,
    expected: &str,
    reads: fn(&str) -> bool,
) -> Option<Value> {
    let content_type = header(vm, request, "content-type");
    let encoding = header(vm, request, "content-encoding").filter(|coding| {
        !coding.trim().is_empty() && !coding.trim().eq_ignore_ascii_case("identity")
    });
    let readable = content_type.as_deref().is_some_and(reads);
    if readable && encoding.is_none() {
        return None;
    }
    match (&encoding, readable) {
        (Some(coding), true) => {
            vm.refuse_body(expected, Some(&format!("content-encoding: {coding}")));
        }
        _ => vm.refuse_body(expected, content_type.as_deref()),
    }
    let error = vm.std_record(
        "UnsupportedMediaType",
        &[
            ("expected", Value::str(expected)),
            ("contentType", content_type.map_or(Value::Null, Value::str)),
            ("contentEncoding", encoding.map_or(Value::Null, Value::str)),
        ],
    );
    Some(Value::failure(error, Vec::new()))
}

fn message_json(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let request = vm.arg(args, 0).clone();
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("`request.json` without a type"));
    };
    if let Some(refused) = unreadable_body(vm, &request, "application/json", is_json) {
        return Ok(refused);
    }
    let Value::Bytes(body) = vm.field(&request, "body") else {
        return Err(wrong("read JSON from a body that isn't bytes"));
    };
    // JSON is text, so a body that isn't UTF-8 can't be JSON. The
    // reader says where it stops, which is what `InvalidJson` carries.
    let Ok(body) = std::str::from_utf8(&body) else {
        let error = vm.std_record(
            "InvalidJsonBody",
            &[
                ("line", Value::Int(1)),
                ("column", Value::Int(1)),
                ("reason", Value::str("the body isn't UTF-8 text")),
            ],
        );
        return Ok(Value::failure(error, Vec::new()));
    };
    let body = body.to_string();
    let max = crate::json::max_issues(vm.arg(args, 2))?;
    let rules = vm.arg(args, 3).clone();
    match crate::json::decode_text(vm, &ty, &body, max)? {
        // Text that isn't JSON, from a request: the client's mistake.
        Err(crate::json::Failed::Invalid(failure)) => Ok(as_json_body(vm, failure)),
        Err(crate::json::Failed::Issues(issues)) => {
            Ok(crate::json::issues_failure(vm, "InvalidBody", issues))
        }
        Ok(value) => {
            let value = crate::json::run_setters(vm, &ty, value)?;
            crate::json::checked(vm, value, &rules, max, "InvalidBody")
        }
    }
}

/// `Json.decode`'s `InvalidJson`, read from a request's body: the same
/// fields as an `InvalidJsonBody`, which answers 400.
fn as_json_body(vm: &Vm<'_>, failure: Value) -> Value {
    let Value::Failure(failed) = &failure else {
        return failure;
    };
    if !vm.is_std_record(&failed.error, "InvalidJson") {
        return failure;
    }
    let fields = ["line", "column", "reason"].map(|name| (name, vm.field(&failed.error, name)));
    Value::failure(
        vm.std_record("InvalidJsonBody", &fields),
        failed.trace.clone(),
    )
}

/// The first value of a message's header, or `None`.
fn header(vm: &Vm<'_>, message: &Value, name: &str) -> Option<String> {
    let Value::Map(by_name) = vm.field(message, "headers") else {
        return None;
    };
    match by_name.get(&Key(Value::str(name))) {
        Some(Value::Array(values)) => values.first().map(|v| v.as_str().to_string()),
        _ => None,
    }
}

/// `message.form(Type)`: a urlencoded body read into a record type.
/// Form values are text, so each is read into its field's type the way
/// `Json.decode` reads text into one -- which is what `form_shape`
/// below arranges before the JSON decoder checks it.
fn message_form(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let message = vm.arg(args, 0).clone();
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("`message.form` without a type"));
    };
    // Checked first, so a mistaken limit panics whatever the body.
    let max_fields = read_max_fields(vm.arg(args, 4))?;
    const URLENCODED: &str = "application/x-www-form-urlencoded";
    let is_form = |content_type: &str| is_urlencoded(content_type) || is_multipart(content_type);
    if let Some(refused) = unreadable_body(vm, &message, URLENCODED, is_form) {
        return Ok(refused);
    }
    let Value::Bytes(body) = vm.field(&message, "body") else {
        return Err(wrong("read a form from a body that isn't bytes"));
    };
    let content_type = header(vm, &message, "content-type").unwrap_or_default();
    let multipart = is_multipart(&content_type);
    // Either reader copies at most the body's bytes into its fields and
    // files, outside the run's count until they're made into values.
    vm.room_for(body.len())?;
    let fields = if multipart {
        multipart_fields(vm, &content_type, &body, max_fields)
    } else {
        form_pairs(&body, max_fields).map(|pairs| {
            pairs
                .into_iter()
                .map(|(name, value)| (name, Value::json(Json::String(value))))
                .collect()
        })
    };
    let fields = match fields {
        Ok(fields) => fields,
        Err((reason, at)) => {
            let error = vm.std_record(
                "InvalidForm",
                &[
                    ("reason", Value::str(reason)),
                    ("at", Value::Int(i64::try_from(at).unwrap_or(i64::MAX))),
                ],
            );
            return Ok(Value::failure(error, Vec::new()));
        }
    };
    let shape = form_shape(fields);
    let max = crate::json::max_issues(vm.arg(args, 2))?;
    let rules = vm.arg(args, 3).clone();
    match crate::json::decode_form(vm, &ty, &shape, multipart, max)? {
        Err(issues) => Ok(crate::json::issues_failure(vm, "InvalidBody", issues)),
        Ok(value) => {
            let value = crate::json::run_setters(vm, &ty, value)?;
            crate::json::checked(vm, value, &rules, max, "InvalidBody")
        }
    }
}

/// `decodeForm`'s and `query.decode`'s `maxFields`: the most fields a
/// form may have, a urlencoded body's or a query's pairs, or a multipart
/// body's parts. A field costs little to send but takes memory to keep,
/// so a body of nothing but `a&a&a` is refused rather than read.
fn read_max_fields(value: &Value) -> Result<usize, Trap> {
    match value {
        Value::Int(n) if *n >= 1 => Ok(usize::try_from(*n).unwrap_or(usize::MAX)),
        Value::Int(n) => Err(panic(format!(
            "`maxFields` is {n}: a form reads at least one field, so give it 1 or more"
        ))),
        _ => Err(wrong("`maxFields` that isn't an integer")),
    }
}

/// Why a form with more than `max` fields, or multipart parts, is
/// refused, and how an app reads a form that sends more.
pub(crate) fn describe_too_many_fields(max: usize) -> String {
    format!("it has {}", describe_fields_over(max))
}

/// The limit a form passed, and how to raise it: the end of a sentence
/// a body's refusal and a query's each begin their own way.
fn describe_fields_over(max: usize) -> String {
    format!(
        "more than {max} fields, the `maxFields` it was read with (for a form that sends more, raise it: `maxFields = {}`)",
        max.saturating_mul(2)
    )
}

/// A urlencoded body's name/value pairs, escapes undone. Strict on
/// purpose: a `%` that isn't followed by two hex digits, or bytes that
/// aren't UTF-8 once decoded, are refused rather than passed through
/// mangled, which is what a lenient reader does; so is a body with more
/// than `max_fields` fields.
pub fn form_pairs(
    body: &[u8],
    max_fields: usize,
) -> Result<Vec<(String, String)>, (String, usize)> {
    let mut pairs = Vec::new();
    let mut at = 0;
    for part in body.split(|&byte| byte == b'&') {
        let start = at;
        at += part.len() + 1;
        if part.is_empty() {
            continue;
        }
        if pairs.len() == max_fields {
            return Err((describe_too_many_fields(max_fields), start));
        }
        let (name, value) = match part.iter().position(|&byte| byte == b'=') {
            Some(i) => (&part[..i], &part[i + 1..]),
            None => (part, &part[part.len()..]),
        };
        let refused = |(reason, at): (&str, usize)| (reason.to_string(), at);
        let name = form_decode(name, start).map_err(refused)?;
        let value = form_decode(value, start + part.len() - value.len()).map_err(refused)?;
        pairs.push((name, value));
    }
    Ok(pairs)
}

/// One name or value: `+` is a space and `%XX` a byte.
fn form_decode(part: &[u8], start: usize) -> Result<String, (&'static str, usize)> {
    let mut out = Vec::with_capacity(part.len());
    let mut i = 0;
    while i < part.len() {
        match part[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = part
                    .get(i + 1..i + 3)
                    .filter(|pair| pair.iter().all(u8::is_ascii_hexdigit))
                    .ok_or((
                        "a `%` escape needs two hexadecimal digits after it",
                        start + i,
                    ))?;
                let hex = std::str::from_utf8(hex).unwrap_or("00");
                out.push(u8::from_str_radix(hex, 16).unwrap_or(0));
                i += 2;
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8(out).map_err(|error| {
        (
            "the form's bytes aren't UTF-8 text",
            start + error.utf8_error().valid_up_to(),
        )
    })
}

/// A multipart body's fields, in the order sent: each text as a JSON
/// string, each file as the `FormFile` it fills. An input left empty
/// sends a part with no file name and no bytes, which is no file, so
/// it's left out: the field is then `null`, or missing, and never a
/// file of no bytes. Why the body can't be read, and where, otherwise.
fn multipart_fields(
    vm: &Vm<'_>,
    content_type: &str,
    body: &[u8],
    max_fields: usize,
) -> Result<Vec<(String, Value)>, (String, usize)> {
    let Some(boundary) = crate::multipart::boundary(content_type) else {
        return Err((
            "its content type, `multipart/form-data`, names no `boundary` to tell its parts apart"
                .to_string(),
            0,
        ));
    };
    let parts =
        crate::multipart::parse(body, &boundary, max_fields).map_err(|e| (e.reason, e.at))?;
    Ok(parts
        .into_iter()
        .filter_map(|part| match part {
            crate::multipart::Part::Text { name, text } => {
                Some((name, Value::json(Json::String(text))))
            }
            crate::multipart::Part::File {
                file_name,
                contents,
                ..
            } if file_name.is_empty() && contents.is_empty() => None,
            crate::multipart::Part::File {
                name,
                file_name,
                content_type,
                contents,
            } => Some((
                name,
                vm.std_record(
                    "FormFile",
                    &[
                        ("clientName", Value::str(file_name)),
                        ("clientType", Value::str(content_type)),
                        ("contents", Value::bytes(contents)),
                    ],
                ),
            )),
        })
        .collect())
}

/// The form's fields as the JSON the decoder expects: a member per name,
/// its text as a string (or its file as a `FormFile`) -- or an array
/// where the name was given more than once, or where the field it fills
/// is an array. A trailing `[]` is stripped from a name, as it is from a
/// query parameter.
fn form_shape(fields: Vec<(String, Value)>) -> Value {
    let mut members: IndexMap<String, Vec<Value>> = IndexMap::new();
    for (name, value) in fields {
        let name = name.strip_suffix("[]").unwrap_or(&name).to_string();
        members.entry(name).or_default().push(value);
    }
    let object = members
        .into_iter()
        .map(|(name, mut values)| {
            let value = if values.len() == 1 {
                values.remove(0)
            } else {
                Value::json(Json::Array(values))
            };
            (name, value)
        })
        .collect();
    Value::json(Json::Object(object))
}

fn invalid_form_message(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    let reason = vm.field(error, "reason").as_str().to_string();
    let at = vm.field(error, "at").as_int();
    Ok(Value::str(format!(
        "the body isn't a form that can be read: {reason}, at byte {at}"
    )))
}

/// `message.bodyFormat`: which reader the body is for, or `null`.
///
/// A form is either encoding a browser sends, urlencoded or
/// `multipart/form-data`, and `decodeForm` reads both.
fn message_body_format(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let message = vm.arg(args, 0).clone();
    let Some(content_type) = header(vm, &message, "content-type") else {
        return Ok(Value::Null);
    };
    if is_json(&content_type) {
        Ok(Value::str("json"))
    } else if is_urlencoded(&content_type) || is_multipart(&content_type) {
        Ok(Value::str("form"))
    } else {
        Ok(Value::Null)
    }
}

/// The media type alone, lowercase, without its parameters.
fn essence(content_type: &str) -> String {
    content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

/// Whether a content type is a multipart form -- what a browser sends
/// when the form has a file input.
fn is_multipart(content_type: &str) -> bool {
    essence(content_type) == "multipart/form-data"
}

/// Whether a content type is a urlencoded form, in any case, with any
/// parameters.
fn is_urlencoded(content_type: &str) -> bool {
    essence(content_type) == "application/x-www-form-urlencoded"
}

/// Whether a content type is JSON: `application/json` or a `+json`
/// type, in any case, with any parameters.
fn is_json(content_type: &str) -> bool {
    let media = essence(content_type);
    let Some((kind, subtype)) = media.split_once('/') else {
        return false;
    };
    (kind == "application" && subtype == "json")
        || (!kind.is_empty() && subtype.len() > "+json".len() && subtype.ends_with("+json"))
}

fn unsupported_media_type_message(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    let expected = vm.field(error, "expected").as_str().to_string();
    // A body of the right type, but compressed: what to send instead,
    // since the client chose to compress it. With the wrong type too,
    // the type is what's said, as without compression.
    let reads: fn(&str) -> bool = if expected == "application/json" {
        is_json
    } else {
        is_urlencoded
    };
    let right_type =
        matches!(vm.field(error, "contentType"), Value::Str(found) if reads(found.as_str()));
    if let (Value::Str(coding), true) = (vm.field(error, "contentEncoding"), right_type) {
        return Ok(Value::str(format!(
            "the request's body is compressed (`content-encoding: {}`), but the server reads it as `{expected}` while it arrives: send it uncompressed",
            coding.as_str()
        )));
    }
    Ok(Value::str(match vm.field(error, "contentType") {
        Value::Str(found) => format!(
            "the request's body should be `{expected}`, but its content type is `{}`",
            found.as_str()
        ),
        _ => format!("the request's body should be `{expected}`, but it has no content type"),
    }))
}

#[cfg(test)]
mod tests {
    use super::{essence, form_pairs, is_json, is_multipart, is_urlencoded};

    /// `decodeForm`'s default `maxFields`.
    const FIELDS: usize = 1000;

    /// A urlencoded body is read with up to `max_fields` fields and
    /// refused with one more, at the byte where the one too many starts.
    /// Empty fields (`a&&b`) send nothing and aren't counted. A raised
    /// limit reads the body refused, and a lowered one refuses the body
    /// read.
    #[test]
    fn a_form_holds_at_most_max_fields_fields() {
        let exactly = vec!["a=1"; FIELDS].join("&");
        assert_eq!(
            form_pairs(exactly.as_bytes(), FIELDS).map(|p| p.len()),
            Ok(FIELDS)
        );
        let with_gaps = vec!["a=1"; FIELDS].join("&&");
        assert_eq!(
            form_pairs(with_gaps.as_bytes(), FIELDS).map(|p| p.len()),
            Ok(FIELDS)
        );
        let many = vec!["a=1"; FIELDS + 1].join("&");
        assert_eq!(
            form_pairs(many.as_bytes(), FIELDS),
            Err((
                "it has more than 1000 fields, the `maxFields` it was read with (for a form that sends more, raise it: `maxFields = 2000`)".to_string(),
                4000
            ))
        );
        assert_eq!(
            form_pairs(many.as_bytes(), FIELDS + 1).map(|p| p.len()),
            Ok(FIELDS + 1)
        );
        assert_eq!(
            form_pairs(exactly.as_bytes(), FIELDS - 1),
            Err((
                "it has more than 999 fields, the `maxFields` it was read with (for a form that sends more, raise it: `maxFields = 1998`)".to_string(),
                3996
            ))
        );
    }

    /// The three predicates behind `bodyFormat`, each against the
    /// nearest wrong answer: a prefix of the right type, the right type
    /// with parameters, and the right type in the wrong case.
    #[test]
    fn a_media_type_is_matched_whole_without_case() {
        assert!(is_json("application/json"));
        assert!(is_json("APPLICATION/JSON"));
        assert!(is_json("application/json; charset=utf-8"));
        // A vendor type that still holds JSON text.
        assert!(is_json("application/vnd.api+json"));
        // Not a prefix match: somebody else's format.
        assert!(!is_json("application/jsonish"));
        // `+json` needs something before it.
        assert!(!is_json("application/+json"));

        assert!(is_urlencoded("application/x-www-form-urlencoded"));
        assert!(is_urlencoded(
            "APPLICATION/X-WWW-FORM-URLENCODED; charset=utf-8"
        ));
        assert!(!is_urlencoded("application/x-www-form-urlencoded-ish"));

        assert!(is_multipart("multipart/form-data; boundary=abc"));
        assert!(is_multipart("Multipart/Form-Data"));
        // Another multipart type: not a form, so not a `'form'`.
        assert!(!is_multipart("multipart/byteranges"));
    }

    /// A header with no media type at all can't match anything, and
    /// mustn't panic on the way to saying so.
    #[test]
    fn a_header_without_a_media_type_matches_nothing() {
        for header in ["", "   ", ";", "; charset=utf-8", "json"] {
            assert!(!is_json(header), "{header:?}");
            assert!(!is_urlencoded(header), "{header:?}");
            assert!(!is_multipart(header), "{header:?}");
        }
        assert_eq!(essence("  TEXT/Plain ; q=1 "), "text/plain");
    }

    /// `setForm` looks for a file anywhere in a field's value, which
    /// can nest deeper than the stack goes: 100,000 records, each holding
    /// the next, with a file in the last or not. (Run on a thread with a
    /// worker's stack, which a walk that recursed overflowed.)
    #[test]
    fn a_file_is_found_however_deep_it_is() {
        const FILE: u16 = 1;
        let found = std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                [FILE, 0].map(|last| {
                    let mut value = skate_vm::Value::record(last, Vec::new());
                    for _ in 0..100_000 {
                        value = skate_vm::Value::record(0, vec![value]);
                    }
                    super::holds_file(&value, FILE)
                })
            })
            .expect("a thread")
            .join()
            .expect("the walk finished");
        assert_eq!(found, [true, false]);
    }

    /// A part the value holds many times over is looked at once: a
    /// record whose two fields are one record, 40 levels of it, has 2^40
    /// paths to its innermost, which a walk once per path took hours
    /// over. A file there is still found.
    #[test]
    fn a_shared_part_is_looked_at_once() {
        const FILE: u16 = 1;
        let started = std::time::Instant::now();
        let found = [FILE, 0].map(|last| {
            let mut value = skate_vm::Value::record(last, Vec::new());
            for _ in 0..40 {
                value = skate_vm::Value::record(0, vec![value.clone(), value]);
            }
            super::holds_file(&value, FILE)
        });
        let took = started.elapsed();
        assert_eq!(found, [true, false]);
        // Microseconds; once per path took hours.
        assert!(took < std::time::Duration::from_secs(1), "took {took:?}");
    }
}
