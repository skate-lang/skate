//! `@skate.http.websocket`'s WebSockets (decisions: *WebSockets and pub/sub*, 1 to
//! 6, 11 to 15, and the `on*` names): `upgrade`, which accepts one, the
//! `WebSocket` a handler's function is given, and the runs a connection's
//! events are; and `@skate.test`'s `connectWebSocket`, which drives them
//! with no server.
//!
//! **A connection keeps what `upgrade` was given, frozen** ([`Kept`]): the
//! handler, the context, the handshake request and the state, which each
//! event's run thaws and the run's result replaces. The server keeps it
//! with the connection it holds and hands it to [`event`] on whichever
//! worker runs the event; the test client keeps it in its handle and runs
//! each event there and then, inside the test's run.
//!
//! **How a 101 reaches the server.** `upgrade` returns an ordinary
//! `Response`, the 101 with the handshake's headers, and leaves what the
//! connection keeps with the run that made it, under the response's
//! `sec-websocket-accept`. The host takes it back with [`take_upgrade`]
//! when that response is the one `onRequest` returned. What's left at the
//! run's end is forgotten.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use skate_config::{WebSocketSettings, show_bytes_up, show_size};
use skate_log::Level;
use skate_vm::{Args, Blob, FrozenValue, Trap, TrapKind, Value, Vm};

pub use skate_hub::Outbound;
use skate_hub::Outgoing;

use crate::http::{Fields, fields, headers_of};
use crate::timers::{Held, held_by_run};
use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.http.websocket.checkHandshake", check_handshake),
    ("@skate.http.websocket.accept", accept),
    ("@skate.http.websocket.WebSocket.sendText", send_text),
    ("@skate.http.websocket.WebSocket.sendJson", send_json),
    ("@skate.http.websocket.WebSocket.sendBytes", send_bytes),
    ("@skate.http.websocket.WebSocket.close", close),
    ("@skate.http.websocket.WebSocket.protocol", protocol),
    ("@skate.http.websocket.WebSocket.request", request),
    ("@skate.http.websocket.WebSocket.id", id),
    ("@skate.test.connectWebSocket", connect),
    ("@skate.test.WebSocketClient.response", client_response),
    ("@skate.test.WebSocketClient.sendText", client_send_text),
    ("@skate.test.WebSocketClient.sendBytes", client_send_bytes),
    ("@skate.test.WebSocketClient.received", client_received),
    (
        "@skate.test.WebSocketClient.receivedBytes",
        client_received_bytes,
    ),
    ("@skate.test.WebSocketClient.close", client_close),
    ("@skate.test.WebSocketClient.closed", client_closed),
];

/// The most a close frame's reason may take, in bytes of UTF-8: the
/// control frame's 125 less the code's two.
pub const REASON_BYTES: usize = 123;

// ---- the settings ----

static PROCESS_SETTINGS: Mutex<Option<WebSocketSettings>> = Mutex::new(None);

thread_local! {
    static THREAD_SETTINGS: Cell<Option<WebSocketSettings>> = const { Cell::new(None) };
    /// What `upgrade` made in this thread's run, by the 101's
    /// `sec-websocket-accept`, until the host takes it or the run ends.
    static UPGRADES: RefCell<Vec<(String, Kept)>> = const { RefCell::new(Vec::new()) };
}

/// Sets `[profiles.<name>.websockets]`: for the process, or (`thread`)
/// for this thread only, as a harness running several projects at once
/// does.
pub fn set_settings(settings: WebSocketSettings, thread: bool) {
    if thread {
        THREAD_SETTINGS.with(|s| s.set(Some(settings)));
    } else {
        *PROCESS_SETTINGS.lock().unwrap_or_else(|e| e.into_inner()) = Some(settings);
    }
}

fn settings() -> WebSocketSettings {
    THREAD_SETTINGS.with(Cell::get).unwrap_or_else(|| {
        PROCESS_SETTINGS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or_else(|| skate_config::Config::default().profiles[0].websockets)
    })
}

// ---- what a connection keeps ----

/// What a connection keeps between its runs, frozen, so any worker can
/// run its next event.
#[derive(Clone)]
pub struct Kept {
    handler: Arc<FrozenValue>,
    context: Arc<FrozenValue>,
    request: Arc<FrozenValue>,
    protocol: Option<String>,
    state: Arc<FrozenValue>,
    /// The handshake as its log entries name it: `GET /chat`.
    pub line: String,
}

/// The connection a 101 response hands over, if `upgrade` made that
/// response in this thread's run: what the host holds the connection
/// with. A 101 `upgrade` didn't make has none.
pub fn take_upgrade(headers: &[(String, String)]) -> Option<Kept> {
    let accept = headers
        .iter()
        .find(|(name, _)| name == "sec-websocket-accept")
        .map(|(_, value)| value.clone())?;
    UPGRADES.with(|upgrades| {
        let mut upgrades = upgrades.borrow_mut();
        let at = upgrades.iter().position(|(key, _)| *key == accept)?;
        Some(upgrades.swap_remove(at).1)
    })
}

/// The run has ended: what it accepted and didn't return is forgotten.
pub(crate) fn forget_upgrades() {
    UPGRADES.with(|upgrades| upgrades.borrow_mut().clear());
}

/// Bytes a frozen state takes once thawed, as a `Shared` value is
/// counted: its copy, and the `bytes` it holds.
fn size(frozen: &FrozenValue) -> u64 {
    let mut bytes = 0u64;
    let copy = frozen.thawed_size(&mut |data| bytes += data.len() as u64);
    copy as u64 + bytes
}

/// What `value` would count as a connection's state against
/// `websockets.state`: for a test that puts a state exactly at the limit.
#[doc(hidden)]
pub fn state_size(value: &Value) -> Result<u64, Trap> {
    Ok(size(&FrozenValue::freeze(value)?))
}

/// The state frozen to keep, unless it takes more than
/// `websockets.state` allows: then what to say, naming the setting.
pub(crate) fn keep_state(value: &Value, returned: &str) -> Result<Arc<FrozenValue>, Trap> {
    let frozen = FrozenValue::freeze(value)?;
    let limit = settings().state;
    let took = size(&frozen);
    if took > limit {
        return Err(Trap::new(
            TrapKind::HandlerFailure,
            format!(
                "{returned} a state of {}, more than `websockets.state` allows ({}): keep less in it (what must outlive the connection belongs in a database), or raise `state` under `[profiles.{}.websockets]` in `skate.toml`",
                show_bytes_up(took),
                show_size(limit),
                crate::process::profile(),
            ),
        ));
    }
    Ok(Arc::new(frozen))
}

// ---- accepting ----

/// An `UpgradeRequired` failure saying `reason`.
fn upgrade_required(vm: &Vm<'_>, reason: String) -> Value {
    let error = vm.std_record("UpgradeRequired", &[("reason", Value::str(reason))]);
    Value::failure(error, Vec::new())
}

/// `checkHandshake(request)`: the checks the runtime makes of a request
/// before it holds the connection (RFC 6455 §4.2.1).
fn check_handshake(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let request = vm.arg(args, 0).clone();
    let method = vm.field(&request, "method").as_str().to_string();
    match skate_hub::handshake(&method, &headers_of(vm, &request)) {
        Ok(_) => Ok(Value::Null),
        Err(refusal) => Ok(upgrade_required(
            vm,
            format!("not a WebSocket handshake: {}", refusal.reason()),
        )),
    }
}

/// `accept(response, request, handler, context, state, protocols)`: the
/// 101, once `upgrade` has checked the handshake and its origin.
fn accept(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let response = vm.arg(args, 0).clone();
    let request = vm.arg(args, 1).clone();
    let handler = vm.arg(args, 2).clone();
    let context = vm.arg(args, 3).clone();
    let state = vm.arg(args, 4).clone();
    let Value::Array(spoken) = vm.arg(args, 5).clone() else {
        return Err(wrong("`upgrade`'s protocols aren't an array"));
    };
    let headers = headers_of(vm, &request);
    let method = vm.field(&request, "method").as_str().to_string();
    let key = skate_hub::handshake(&method, &headers)
        .map_err(|_| wrong("`accept` without a handshake"))?;
    // The client's offer, in its `sec-websocket-protocol` headers.
    let offered: Vec<String> = headers
        .iter()
        .filter(|(name, _)| name == "sec-websocket-protocol")
        .flat_map(|(_, value)| value.split(','))
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty())
        .collect();
    let spoken: Vec<String> = spoken.iter().map(|p| p.as_str().to_string()).collect();
    let protocol = spoken.iter().find(|p| offered.contains(p)).cloned();
    if protocol.is_none() && !offered.is_empty() && !spoken.is_empty() {
        return Ok(upgrade_required(
            vm,
            format!(
                "the client offered the subprotocols {}, and this server speaks {}",
                offered.join(", "),
                spoken.join(", ")
            ),
        ));
    }
    for (value, root) in [(&context, "context"), (&handler, "handler")] {
        if let Some((path, held)) = held_by_run(vm, value, root) {
            let (what, fix) = match held {
                Held::Lock => (
                    "a `Lock` this run holds",
                    "take the lock in the handler's function instead, since this run gives it back as it ends, before the connection's first message",
                ),
                Held::Iterator => (
                    "an iterator",
                    "give it the values instead (`.toArray()`), since an iterator is used up by the run that reads it",
                ),
                Held::Handle => (
                    "a value only this run can use",
                    "give it what the handler needs to make its own",
                ),
            };
            return Err(panic(format!(
                "a WebSocket can't keep `{path}`, {what}: {fix}"
            )));
        }
    }
    let path = vm.field(&vm.field(&request, "url"), "path");
    let kept = Kept {
        handler: Arc::new(FrozenValue::freeze(&handler)?),
        context: Arc::new(FrozenValue::freeze(&context)?),
        request: Arc::new(FrozenValue::freeze(&request)?),
        protocol: protocol.clone(),
        state: keep_state(&state, "`upgrade` was given")?,
        line: format!("{method} {}", path.as_str()),
    };
    let accept = skate_hub::accept_key(&key);
    let mut pairs = headers_of(vm, &response);
    pairs.retain(|(name, _)| {
        !matches!(
            name.as_str(),
            "content-type"
                | "content-length"
                | "upgrade"
                | "connection"
                | "sec-websocket-accept"
                | "sec-websocket-protocol"
        )
    });
    pairs.push(("upgrade".to_string(), "websocket".to_string()));
    pairs.push(("connection".to_string(), "Upgrade".to_string()));
    pairs.push(("sec-websocket-accept".to_string(), accept.clone()));
    if let Some(protocol) = protocol {
        pairs.push(("sec-websocket-protocol".to_string(), protocol));
    }
    let response = vm.with_field(&response, "headers", fields(pairs, Fields::Headers));
    let response = vm.with_field(&response, "body", Value::bytes(Vec::new()));
    let response = vm.with_field(&response, "status", Value::Int(101));
    UPGRADES.with(|upgrades| {
        let mut upgrades = upgrades.borrow_mut();
        // Accepted twice: the later is the one that answers.
        upgrades.retain(|(held, _)| *held != accept);
        upgrades.push((accept, kept));
    });
    Ok(response)
}

// ---- the socket a function is given ----

/// What a `WebSocket` value holds: where its messages go, and what the
/// connection is.
struct Socket {
    outbound: Arc<Outbound>,
    id: String,
    protocol: Option<String>,
    request: Value,
}

/// The outbound queue of the connection `value` is: a `WebSocket` or an
/// `EventStream`, or `None` for anything else. What a group holds of a
/// member.
pub(crate) fn outbound_of(value: &Value) -> Option<Arc<Outbound>> {
    let Value::Handle(handle) = value else {
        return None;
    };
    let state = handle.state.borrow();
    state
        .downcast_ref::<Socket>()
        .map(|socket| Arc::clone(&socket.outbound))
        .or_else(|| crate::event_stream::outbound_of(value))
}

fn with_socket<T>(vm: &Vm<'_>, args: Args, f: impl FnOnce(&Socket) -> T) -> Result<T, Trap> {
    let Value::Handle(handle) = vm.arg(args, 0) else {
        return Err(wrong("a `WebSocket` function given something else"));
    };
    let state = handle.state.borrow();
    let socket = state
        .downcast_ref::<Socket>()
        .ok_or_else(|| wrong("a `WebSocket` function given another handle"))?;
    Ok(f(socket))
}

/// The `Result` of a send: `ok`, or `WebSocketClosed`.
fn sent(vm: &Vm<'_>, outbound: &Outbound, message: Outgoing) -> Value {
    match outbound.send(message) {
        Ok(()) => Value::Null,
        Err(_) => Value::failure(vm.std_record("WebSocketClosed", &[]), Vec::new()),
    }
}

fn send_text(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let outbound = with_socket(vm, args, |s| Arc::clone(&s.outbound))?;
    let text = vm.arg(args, 1).as_str().to_string();
    Ok(sent(vm, &outbound, Outgoing::Text(text.into())))
}

/// `socket.sendJson(Type, value)`, written as `setJson` writes a body.
fn send_json(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let outbound = with_socket(vm, args, |s| Arc::clone(&s.outbound))?;
    let Value::Type(ty) = vm.arg(args, 1).clone() else {
        return Err(wrong("`sendJson` without a type"));
    };
    let mut text = String::new();
    crate::json::encode(vm, Some(&ty), vm.arg(args, 2), &mut text)?;
    Ok(sent(vm, &outbound, Outgoing::Text(text.into())))
}

/// `socket.sendBytes(data)`: one binary message. Bytes the program holds
/// frozen (a constant, an embedded file) are shared with the queue, not
/// copied.
fn send_bytes(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let outbound = with_socket(vm, args, |s| Arc::clone(&s.outbound))?;
    let data = shared_bytes(vm.arg(args, 1))?;
    Ok(sent(vm, &outbound, Outgoing::Binary(data)))
}

/// What a `bytes` value holds, to queue: its own buffer when it's
/// frozen, a copy when it's the run's.
fn shared_bytes(value: &Value) -> Result<Arc<[u8]>, Trap> {
    let Value::Bytes(data) = value else {
        return Err(wrong("`sendBytes` given something other than `bytes`"));
    };
    Ok(match &***data {
        Blob::Frozen(data) => Arc::clone(data),
        Blob::Own(data) => Arc::from(data.as_slice()),
    })
}

/// Why `code` can't go in a close frame (RFC 6455 §7.4), if it can't.
/// The checker refuses the same codes written as literals.
pub fn unsendable(code: i64) -> Option<&'static str> {
    match code {
        1004 => Some("1004 is reserved, with no meaning"),
        1005 => Some("1005 means a close carried no code, so it's only ever read"),
        1006 => Some("1006 means the connection dropped without a close, so it's only ever read"),
        1015 => Some("1015 means a TLS handshake failed, so it's only ever read"),
        1016..=2999 => {
            Some("codes from 1016 to 2999 are kept for the protocol and have no meaning yet")
        }
        1000..=4999 => None,
        _ => Some("a close code is from 1000 to 4999"),
    }
}

/// The code and reason of a `close`, unless they can't be sent: a panic
/// saying why.
pub(crate) fn closing(code: i64, reason: &str) -> Result<u16, Trap> {
    if let Some(why) = unsendable(code) {
        return Err(panic(format!(
            "{code} can't be sent as a close code: {why}. Use a `CloseCode`, such as `CloseCode.normal` (1000), or one of your own from 4000 to 4999"
        )));
    }
    if reason.len() > REASON_BYTES {
        return Err(panic(format!(
            "a close's reason is at most {REASON_BYTES} bytes of UTF-8, and this one takes {}: shorten it, and send the detail as a message before closing",
            reason.len()
        )));
    }
    u16::try_from(code).map_err(|_| wrong("a close code outside 1000 to 4999"))
}

/// `socket.close(code, reason)`.
fn close(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let outbound = with_socket(vm, args, |s| Arc::clone(&s.outbound))?;
    let reason = vm.arg(args, 2).as_str().to_string();
    let code = closing(vm.arg(args, 1).as_int(), &reason)?;
    outbound.close(code, &reason);
    Ok(Value::Null)
}

fn protocol(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    with_socket(vm, args, |s| {
        s.protocol.clone().map_or(Value::Null, Value::str)
    })
}

fn request(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    with_socket(vm, args, |s| s.request.clone())
}

fn id(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    with_socket(vm, args, |s| Value::str(s.id.clone()))
}

// ---- an event's run ----

/// Something that happened to a connection, for its handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Happened {
    /// The client has its 101.
    Opened,
    Text(String),
    Binary(Vec<u8>),
    Closed {
        code: u16,
        reason: String,
    },
}

impl Happened {
    /// The handler's function for it.
    fn function(&self) -> &'static str {
        match self {
            Happened::Opened => "onOpen",
            Happened::Text(_) => "onTextMessage",
            Happened::Binary(_) => "onBinaryMessage",
            Happened::Closed { .. } => "onClose",
        }
    }
}

/// What an event's run came to, when it didn't fail.
pub enum Ran {
    /// What the connection keeps for its next event.
    Continue(Kept),
    /// A message of a kind its handler has no function for: the
    /// connection is to be closed with 1003 (unsupported data). Says
    /// which, for the log: `a text message`.
    Unhandled(&'static str),
}

/// Why the connection closed 1003, for the log: `GET /chat closed 1003:
/// a text message arrived, and its handler has no `onTextMessage``.
pub fn unhandled_line(kept: &Kept, what: &str) -> String {
    let function = if what == "a binary message" {
        "onBinaryMessage"
    } else {
        "onTextMessage"
    };
    format!(
        "{} closed 1003: {what} arrived, and its handler has no `{function}`",
        kept.line
    )
}

/// Runs `happened` on a connection: the handler's function for it, with
/// a `WebSocket` sending to `outbound`, the state, what the event
/// carries, and the context. `separate` runs it as a run of its own inside the
/// one running (a test's); otherwise it's the whole run (a worker's).
///
/// A failure (an error the function returned, a panic, a limit) comes
/// back as a trap saying which function failed, as does a state over
/// `websockets.state`; the connection is then closed with 1011.
pub fn event(
    vm: &mut Vm<'_>,
    kept: &Kept,
    happened: Happened,
    outbound: &Arc<Outbound>,
    id: &str,
    separate: bool,
) -> Result<Ran, Trap> {
    let function = happened.function();
    let handler = kept.handler.thaw();
    let callee = vm.field(&handler, function);
    if matches!(callee, Value::Null) {
        return Ok(match happened {
            Happened::Text(_) => Ran::Unhandled("a text message"),
            Happened::Binary(_) => Ran::Unhandled("a binary message"),
            _ => Ran::Continue(kept.clone()),
        });
    }
    let socket = Value::handle(Socket {
        outbound: Arc::clone(outbound),
        id: id.to_string(),
        protocol: kept.protocol.clone(),
        request: kept.request.thaw(),
    });
    let mut args = vec![socket, kept.state.thaw()];
    let closing = matches!(happened, Happened::Closed { .. });
    // A message is the run's to pay for, like a value it made: one the
    // connection's `websockets.message` allows can still be over the
    // run's `[limits] memory`.
    let before = skate_vm::heap::used();
    match happened {
        Happened::Text(text) => args.push(Value::str(text)),
        Happened::Binary(data) => args.push(Value::bytes(data)),
        Happened::Closed { code, reason } => args.push(vm.std_record(
            "Closed",
            &[
                ("code", Value::Int(i64::from(code))),
                ("reason", Value::str(reason)),
            ],
        )),
        Happened::Opened => {}
    }
    args.push(kept.context.thaw());
    vm.charge_next_run(skate_vm::heap::used().wrapping_sub(before));
    let called = if separate {
        vm.call_value_as_run(&callee, args)
    } else {
        vm.call_closure(&callee, args)
    };
    let value = called.map_err(|mut trap| {
        if trap.kind != TrapKind::Internal {
            trap.message = format!("the WebSocket's `{function}` failed: {}", trap.message);
        }
        trap
    })?;
    if let Some(failure) = vm.failure(&value) {
        let said = failure.message.clone().unwrap_or(failure.rendered.clone());
        let mut trap = Trap::new(
            TrapKind::HandlerFailure,
            format!("the WebSocket's `{function}` failed: {said}"),
        );
        trap.failure = Some(Box::new(failure));
        return Err(trap);
    }
    if closing {
        return Ok(Ran::Continue(kept.clone()));
    }
    let state = keep_state(&value, &format!("the WebSocket's `{function}` returned"))?;
    Ok(Ran::Continue(Kept {
        state,
        ..kept.clone()
    }))
}

// ---- the test client ----

/// The test client's handshake keys, one each: a key needn't be secret,
/// only well formed.
static NEXT_CLIENT: AtomicU64 = AtomicU64::new(1);

/// What a `WebSocketClient` holds.
struct Client {
    /// What the app answered the handshake with.
    response: Value,
    /// The connection, once the app upgraded.
    open: Option<Open>,
    /// Every text message the server sent, oldest first.
    received: Vec<String>,
    /// Every binary message the server sent, oldest first.
    received_bytes: Vec<Arc<[u8]>>,
    /// How it closed, once it has.
    closed: Option<(u16, String)>,
}

struct Open {
    kept: Kept,
    outbound: Arc<Outbound>,
    id: String,
}

fn with_client<T>(vm: &Vm<'_>, args: Args, f: impl FnOnce(&mut Client) -> T) -> Result<T, Trap> {
    let Value::Handle(handle) = vm.arg(args, 0) else {
        return Err(wrong("a `WebSocketClient` function given something else"));
    };
    let mut state = handle.state.borrow_mut();
    let client = state
        .downcast_mut::<Client>()
        .ok_or_else(|| wrong("a `WebSocketClient` function given another handle"))?;
    Ok(f(client))
}

/// `connectWebSocket(application, request)`: `request` sent to the app as
/// a handshake, and the connection opened if it upgrades, its `onOpen`
/// run, as the server would.
fn connect(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let app = vm.arg(args, 0).clone();
    let request = vm.arg(args, 1).clone();
    let number = NEXT_CLIENT.fetch_add(1, Ordering::Relaxed);
    let mut pairs = headers_of(vm, &request);
    let mut key = [0u8; 16];
    key[8..].copy_from_slice(&number.to_be_bytes());
    for (name, value) in [
        ("upgrade", "websocket".to_string()),
        ("connection", "Upgrade".to_string()),
        ("sec-websocket-version", "13".to_string()),
        ("sec-websocket-key", BASE64.encode(key)),
    ] {
        if !pairs.iter().any(|(held, _)| held == name) {
            pairs.push((name.to_string(), value));
        }
    }
    let request = vm.with_field(&request, "headers", fields(pairs, Fields::Headers));
    let on_request = vm.field(&app, "onRequest");
    let context = vm.field(&app, "context");
    let initial = crate::http::initial_response(vm);
    let response = vm.call_value_as_run(&on_request, vec![request, initial, context])?;
    let status = vm.field(&response, "status").as_int();
    let kept = (status == 101)
        .then(|| take_upgrade(&headers_of(vm, &response)))
        .flatten();
    let client = Value::handle(Client {
        response,
        open: kept.map(|kept| Open {
            kept,
            outbound: Arc::new(Outbound::new(settings().buffer)),
            id: format!("test-{number}"),
        }),
        received: Vec::new(),
        received_bytes: Vec::new(),
        closed: None,
    });
    if with_client_value(&client, |c| c.open.is_some())? {
        happen(vm, &client, Happened::Opened)?;
    }
    Ok(client)
}

fn with_client_value<T>(client: &Value, f: impl FnOnce(&mut Client) -> T) -> Result<T, Trap> {
    let Value::Handle(handle) = client else {
        return Err(wrong("a `WebSocketClient` that isn't a handle"));
    };
    let mut state = handle.state.borrow_mut();
    let client = state
        .downcast_mut::<Client>()
        .ok_or_else(|| wrong("a `WebSocketClient` of another handle"))?;
    Ok(f(client))
}

/// Runs `happened` on the client's connection, as a run of its own, then
/// takes what it sent; and closes the connection, running `onClose`, if
/// the server closed it. A failure is logged and closes with 1011, as
/// the server does; only a bug in Skate stops the test.
fn happen(vm: &mut Vm<'_>, client: &Value, happened: Happened) -> Result<(), Trap> {
    let Some((kept, outbound, id)) = with_client_value(client, |c| {
        c.open
            .as_ref()
            .map(|o| (o.kept.clone(), Arc::clone(&o.outbound), o.id.clone()))
    })?
    else {
        return Ok(());
    };
    match event(vm, &kept, happened, &outbound, &id, true) {
        Ok(Ran::Continue(kept)) => with_client_value(client, |c| {
            if let Some(open) = &mut c.open {
                open.kept = kept;
            }
        })?,
        Ok(Ran::Unhandled(what)) => {
            vm.log(Level::Warning, &unhandled_line(&kept, what));
            outbound.close(1003, "");
        }
        Err(trap) if trap.kind == TrapKind::Internal => return Err(trap),
        Err(trap) => {
            vm.log(Level::Error, &trap.message);
            outbound.close(1011, "");
        }
    }
    deliver(vm, client)
}

/// Reads what the server has queued for the client since the test last
/// looked: its messages, then a close it asked for, which closes the
/// connection and runs `onClose`. What a group or another connection's
/// run sent arrives this way too, when the test next uses the client: a
/// client the test doesn't use isn't reading, and falls behind as a
/// slow one would.
fn deliver(vm: &mut Vm<'_>, client: &Value) -> Result<(), Trap> {
    let Some((kept, outbound)) = with_client_value(client, |c| {
        if c.closed.is_some() {
            return None;
        }
        c.open
            .as_ref()
            .map(|o| (o.kept.clone(), Arc::clone(&o.outbound)))
    })?
    else {
        return Ok(());
    };
    let taken = outbound.take();
    outbound.written();
    with_client_value(client, |c| {
        for message in taken.messages {
            match message {
                Outgoing::Text(text) => c.received.push(String::from(&*text)),
                Outgoing::Binary(data) => c.received_bytes.push(data),
            }
        }
    })?;
    if let Some(close) = taken.close {
        if close.overflowed {
            vm.log(
                Level::Warning,
                &format!(
                    "{} closed 1013: the client fell more than websockets.buffer ({}) behind",
                    kept.line,
                    show_size(settings().buffer)
                ),
            );
        }
        end(vm, client, close.code, close.reason)?;
    }
    Ok(())
}

/// The connection has closed with `code`: `onClose` runs, with the last
/// state, on a connection that sends nothing more.
fn end(vm: &mut Vm<'_>, client: &Value, code: u16, reason: String) -> Result<(), Trap> {
    let open = with_client_value(client, |c| {
        c.closed = Some((code, reason.clone()));
        c.open
            .as_ref()
            .map(|o| (o.kept.clone(), Arc::clone(&o.outbound), o.id.clone()))
    })?;
    let Some((kept, outbound, id)) = open else {
        return Ok(());
    };
    outbound.end();
    match event(
        vm,
        &kept,
        Happened::Closed { code, reason },
        &outbound,
        &id,
        true,
    ) {
        Ok(_) => Ok(()),
        Err(trap) if trap.kind == TrapKind::Internal => Err(trap),
        Err(trap) => {
            vm.log(Level::Error, &trap.message);
            Ok(())
        }
    }
}

/// A panic unless the client can send: its connection opened, and hasn't
/// closed. A test that sends on any other has a mistake in it.
fn sendable(vm: &Vm<'_>, client: &Value, what: &str) -> Result<(), Trap> {
    let (status, open, closed) = with_client_value(client, |c| {
        (
            vm.field(&c.response, "status").as_int(),
            c.open.is_some(),
            c.closed.clone(),
        )
    })?;
    if !open {
        return Err(panic(format!(
            "the app answered the handshake with {status}, not an upgrade, so there's no connection to {what}: `client.response` is what it answered"
        )));
    }
    if let Some((code, _)) = closed {
        return Err(panic(format!(
            "the connection closed with {code}, so there's nothing to {what}: `client.closed` says how it ended"
        )));
    }
    Ok(())
}

fn client_response(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    with_client(vm, args, |c| c.response.clone())
}

/// `client.sendText(text)`: the handler's `onTextMessage` runs on it,
/// there and then.
fn client_send_text(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let client = vm.arg(args, 0).clone();
    let text = vm.arg(args, 1).as_str().to_string();
    client_send(vm, &client, Happened::Text(text))
}

/// `client.sendBytes(data)`: the handler's `onBinaryMessage` runs on it,
/// there and then.
fn client_send_bytes(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let client = vm.arg(args, 0).clone();
    let Value::Bytes(data) = vm.arg(args, 1) else {
        return Err(wrong("`sendBytes` given something other than `bytes`"));
    };
    let data = data.to_vec();
    client_send(vm, &client, Happened::Binary(data))
}

/// A message from the client, of either kind; one over
/// `websockets.message` closes with 1009, as the server does.
fn client_send(vm: &mut Vm<'_>, client: &Value, happened: Happened) -> Result<Value, Trap> {
    deliver(vm, client)?;
    sendable(vm, client, "send on")?;
    let limit = settings().message;
    let size = match &happened {
        Happened::Text(text) => text.len(),
        Happened::Binary(data) => data.len(),
        Happened::Opened | Happened::Closed { .. } => 0,
    };
    if size as u64 > limit {
        let line = with_client_value(client, |c| {
            c.open
                .as_ref()
                .map(|o| o.kept.line.clone())
                .unwrap_or_default()
        })?;
        vm.log(
            Level::Warning,
            &format!(
                "{line} closed 1009: a message was over websockets.message ({})",
                show_size(limit)
            ),
        );
        end(vm, client, 1009, "message too big".to_string())?;
        return Ok(Value::Null);
    }
    happen(vm, client, happened)?;
    Ok(Value::Null)
}

fn client_received(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let client = vm.arg(args, 0).clone();
    deliver(vm, &client)?;
    with_client(vm, args, |c| {
        Value::array(c.received.iter().map(|t| Value::str(t.clone())).collect())
    })
}

fn client_received_bytes(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let client = vm.arg(args, 0).clone();
    deliver(vm, &client)?;
    with_client(vm, args, |c| {
        Value::array(
            c.received_bytes
                .iter()
                .map(|data| Value::bytes(data.to_vec()))
                .collect(),
        )
    })
}

/// `client.close(code, reason)`: the client closes, and the handler's
/// `onClose` is told so. Closing again does nothing.
fn client_close(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let client = vm.arg(args, 0).clone();
    let reason = vm.arg(args, 2).as_str().to_string();
    let code = closing(vm.arg(args, 1).as_int(), &reason)?;
    deliver(vm, &client)?;
    if with_client_value(&client, |c| c.closed.is_some())? {
        return Ok(Value::Null);
    }
    sendable(vm, &client, "close")?;
    end(vm, &client, code, reason)?;
    Ok(Value::Null)
}

fn client_closed(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let client = vm.arg(args, 0).clone();
    deliver(vm, &client)?;
    let closed = with_client(vm, args, |c| c.closed.clone())?;
    Ok(match closed {
        None => Value::Null,
        Some((code, reason)) => vm.std_record(
            "Closed",
            &[
                ("code", Value::Int(i64::from(code))),
                ("reason", Value::str(reason)),
            ],
        ),
    })
}
