//! `@skate.http`: responses, the `Output` handle `main` sends through,
//! and the `Request` value the server builds. `@skate.test`'s
//! `mockOutput` and `sentResponse` are here too: they're the same
//! handle without a connection.

use indexmap::IndexMap;
use skate_vm::{Args, Key, Location, Trap, Value, Vm};

use crate::{Natives, panic, wrong};

/// The methods `Method` allows; the server answers any other with 501.
pub const METHODS: &[&str] = &[
    "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "QUERY",
];

pub(crate) const NATIVES: Natives = &[
    ("@skate.http.Headers.get", headers_get),
    ("@skate.http.Headers.all", headers_all),
    ("@skate.http.Headers.has", headers_has),
    ("@skate.http.Headers.names", headers_names),
    ("@skate.http.Headers.from", headers_from),
    ("@skate.http.Query.get", query_get),
    ("@skate.http.Query.all", query_all),
    ("@skate.http.Query.has", query_has),
    ("@skate.http.Query.names", query_names),
    ("@skate.http.Query.from", query_from),
    ("@skate.http.Response.html", response_html),
    ("@skate.http.Response.json", response_json),
    ("@skate.http.Response.status", response_status),
    ("@skate.http.Response.redirect", response_redirect),
    ("@skate.http.Output.send", send),
    ("@skate.http.Request.json", request_json),
    (
        "@skate.http.UnsupportedMediaType.message",
        unsupported_media_type_message,
    ),
    ("@skate.test.mockOutput", mock_output),
    ("@skate.test.sentResponse", sent_response),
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

fn each_name(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Value::Map(by_name) = vm.arg(args, 0) else {
        return Err(wrong("read the names of something that isn't a multi-map"));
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

fn headers_all(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    every(vm, args, Fields::Headers)
}

fn headers_has(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    present(vm, args, Fields::Headers)
}

fn headers_names(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    each_name(vm, args)
}

fn headers_from(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    from_map(vm, args, Fields::Headers)
}

fn query_get(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    first(vm, args, Fields::Query)
}

fn query_all(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    every(vm, args, Fields::Query)
}

fn query_has(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    present(vm, args, Fields::Query)
}

fn query_names(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    each_name(vm, args)
}

fn query_from(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    from_map(vm, args, Fields::Query)
}

/// A response `main` sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// Where a sent response goes: the connection, or nowhere for a test.
pub type Sink = Box<dyn FnMut(Sent)>;

/// An `Output` handle's state.
struct OutputState {
    /// The response, and where it was sent from.
    sent: Option<(Sent, Location)>,
    sink: Option<Sink>,
}

/// A new `Output` handle; `send` gives the response to `sink` at once.
pub fn output(sink: Option<Sink>) -> Value {
    Value::handle(OutputState { sent: None, sink })
}

/// The response sent through an `Output`, if any.
pub fn sent(output: &Value) -> Option<Sent> {
    let Value::Handle(handle) = output else {
        return None;
    };
    let state = handle.state.borrow();
    let state = state.downcast_ref::<OutputState>()?;
    state.sent.as_ref().map(|(sent, _)| sent.clone())
}

/// A `Request` value: `target` is the path with its query string.
/// Header names are lowercase; one sent twice keeps both values, joined
/// by `, `.
pub fn request(
    vm: &Vm<'_>,
    method: &str,
    target: &str,
    headers: &[(String, String)],
    body: &str,
) -> Value {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut parameters: IndexMap<Key, Value> = IndexMap::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        parameters.insert(
            Key(Value::str(query_decode(name))),
            Value::str(query_decode(value)),
        );
    }
    let mut by_name: IndexMap<Key, Value> = IndexMap::new();
    for (name, value) in headers {
        let key = Key(Value::str(name.to_ascii_lowercase()));
        let joined = match by_name.get(&key) {
            Some(earlier) => format!("{}, {value}", earlier.as_str()),
            None => value.clone(),
        };
        by_name.insert(key, Value::str(joined));
    }
    vm.std_record(
        "Request",
        &[
            ("method", Value::str(method)),
            ("path", Value::str(path)),
            ("query", Value::map(parameters)),
            ("headers", Value::map(by_name)),
            ("body", Value::str(body)),
        ],
    )
}

/// A query string part decoded: `+` is a space and `%XX` a byte; a
/// broken escape stays as written.
fn query_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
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

fn response(vm: &Vm<'_>, status: i64, headers: &[(&str, &str)], body: String) -> Value {
    let headers: IndexMap<Key, Value> = headers
        .iter()
        .map(|(name, value)| (Key(Value::str(*name)), Value::str(*value)))
        .collect();
    vm.std_record(
        "Response",
        &[
            ("status", Value::Int(status)),
            ("headers", Value::map(headers)),
            ("body", Value::str(body)),
        ],
    )
}

fn response_html(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let body = vm.arg(args, 0).as_str().to_string();
    Ok(response(
        vm,
        200,
        &[("content-type", "text/html; charset=utf-8")],
        body,
    ))
}

fn response_json(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let mut body = String::new();
    crate::json::encode(vm, vm.arg(args, 0), &mut body)?;
    let status = vm.arg(args, 1).as_int();
    check_status(status)?;
    Ok(response(
        vm,
        status,
        &[("content-type", "application/json")],
        body,
    ))
}

fn response_status(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let status = vm.arg(args, 0).as_int();
    check_status(status)?;
    Ok(response(vm, status, &[], String::new()))
}

fn response_redirect(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (url, status) = (
        vm.arg(args, 0).as_str().to_string(),
        vm.arg(args, 1).as_int(),
    );
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Err(panic(format!(
            "{status} isn't a redirect status: use `Status.seeOther` (303, after a form), `Status.temporaryRedirect` (307) or `Status.permanentRedirect` (308)"
        )));
    }
    if url.is_empty() || url.contains(['\r', '\n']) {
        return Err(panic(format!(
            "can't redirect to {url:?}: a redirect needs a URL on one line"
        )));
    }
    Ok(response(vm, status, &[("location", &url)], String::new()))
}

fn check_status(status: i64) -> Result<u16, Trap> {
    match u16::try_from(status) {
        Ok(code @ 100..=599) => Ok(code),
        _ => Err(panic(format!(
            "{status} isn't an HTTP status: statuses are 100 to 599"
        ))),
    }
}

fn request_json(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let request = vm.arg(args, 0).clone();
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("`request.json` without a type"));
    };
    let content_type = match vm.field(&request, "headers") {
        Value::Map(headers) => headers
            .get(&Key(Value::str("content-type")))
            .map(|v| v.as_str().to_string()),
        _ => None,
    };
    if !content_type.as_deref().is_some_and(is_json) {
        let error = vm.std_record(
            "UnsupportedMediaType",
            &[
                ("expected", Value::str("application/json")),
                ("contentType", content_type.map_or(Value::Null, Value::str)),
            ],
        );
        return Ok(Value::failure(error, Vec::new()));
    }
    let body = vm.field(&request, "body").as_str().to_string();
    Ok(crate::json::decode_text(vm, &ty, &body))
}

/// Whether a content type is JSON: `application/json` or a `+json`
/// type, in any case, with any parameters.
fn is_json(content_type: &str) -> bool {
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let Some((kind, subtype)) = essence.split_once('/') else {
        return false;
    };
    (kind == "application" && subtype == "json")
        || (!kind.is_empty() && subtype.len() > "+json".len() && subtype.ends_with("+json"))
}

fn unsupported_media_type_message(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let error = vm.arg(args, 0);
    let expected = vm.field(error, "expected").as_str().to_string();
    Ok(Value::str(match vm.field(error, "contentType") {
        Value::Str(found) => format!(
            "the request's body should be `{expected}`, but its content type is `{}`",
            found.as_str()
        ),
        _ => format!("the request's body should be `{expected}`, but it has no content type"),
    }))
}

fn send(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let response = vm.arg(args, 1).clone();
    let status = check_status(vm.field(&response, "status").as_int())?;
    let headers = match vm.field(&response, "headers") {
        Value::Map(map) => map
            .iter()
            .map(|(name, value)| (name.0.as_str().to_string(), value.as_str().to_string()))
            .collect(),
        _ => Vec::new(),
    };
    let sent = Sent {
        status,
        headers,
        body: vm.field(&response, "body").as_str().to_string(),
    };
    let here = vm.caller();
    let Value::Handle(handle) = vm.arg(args, 0) else {
        return Err(wrong("`send` on a value that isn't an `Output`"));
    };
    let mut state = handle.state.borrow_mut();
    let Some(state) = state.downcast_mut::<OutputState>() else {
        return Err(wrong("`send` on a handle that isn't an `Output`"));
    };
    if let Some((_, first)) = &state.sent {
        return Err(panic(format!(
            "the response was already sent, at {}:{}:{} (in `{}`); a request gets one response",
            first.file, first.line, first.column, first.function
        )));
    }
    if let Some(sink) = &mut state.sink {
        sink(sent.clone());
    }
    state.sent = Some((sent, here));
    Ok(Value::Null)
}

fn mock_output(_: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
    Ok(output(None))
}

fn sent_response(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let Some(sent) = sent(vm.arg(args, 0)) else {
        return Ok(Value::Null);
    };
    let headers = sent
        .headers
        .iter()
        .map(|(name, value)| (Key(Value::str(name.as_str())), Value::str(value.as_str())))
        .collect();
    Ok(vm.std_record(
        "Response",
        &[
            ("status", Value::Int(i64::from(sent.status))),
            ("headers", Value::map(headers)),
            ("body", Value::str(sent.body)),
        ],
    ))
}
