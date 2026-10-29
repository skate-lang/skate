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
