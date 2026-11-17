//! `@skate.http`'s event streams (server-sent events; decisions:
//! *WebSockets and pub/sub*, 30, with the `on*` names): `setEventStream`,
//! which answers with one, the `EventStream` a handler's function is
//! given, and the runs a stream's events are; and `@skate.test`'s
//! `connectEventStream`, which drives them with no server.
//!
//! An event stream is a WebSocket with nothing coming in, so this file
//! follows `websocket.rs`: **a stream keeps what `setEventStream` was
//! given, frozen** ([`Kept`]), and each event's run thaws it; the state
//! is held to `websockets.state`, as a socket's is (the decision row
//! gives `[eventStreams]` only `maximum`, `buffer` and `ping`).
//!
//! **How a stream reaches the server.** `setEventStream` returns an
//! ordinary `Response` (200, `text/event-stream`, an empty body) and
//! leaves what the stream keeps with the run that made it, beside that
//! body: the body is the stream's place in the response, so the host
//! takes it back with [`take_stream`] when the response `onRequest`
//! returned still has it. A response whose body was replaced afterwards
//! is a plain response. What's left at the run's end is forgotten.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use skate_config::{EventStreamSettings, show_size};
use skate_hub::event_stream::{Reader, event as frame, preamble};
use skate_hub::{Outbound, Outgoing};
use skate_log::Level;
use skate_vm::{Args, FrozenValue, Trap, TrapKind, Value, Vm};

use crate::http::{Fields, fields, headers_of};
use crate::timers::{Held, held_by_run};
use crate::websocket::keep_state;
use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.http.Response.setEventStream", set_event_stream),
    ("@skate.http.EventStream.sendText", send_text),
    ("@skate.http.EventStream.sendJson", send_json),
    ("@skate.http.EventStream.close", close),
    ("@skate.http.EventStream.request", request),
    ("@skate.http.EventStream.id", id),
    ("@skate.test.connectEventStream", connect),
    ("@skate.test.EventStreamClient.response", client_response),
    ("@skate.test.EventStreamClient.received", client_received),
    ("@skate.test.EventStreamClient.close", client_close),
    ("@skate.test.EventStreamClient.closed", client_closed),
];

/// The headers an event stream is answered with: the format, nothing
/// cached, and nothing buffered by a proxy in front (nginx reads
/// `x-accel-buffering`). The server writes them again whatever the
/// response says.
const HEADERS: [(&str, &str); 3] = [
    ("content-type", "text/event-stream"),
    ("cache-control", "no-store"),
    ("x-accel-buffering", "no"),
];

// ---- the settings ----

static PROCESS_SETTINGS: Mutex<Option<EventStreamSettings>> = Mutex::new(None);

thread_local! {
    static THREAD_SETTINGS: Cell<Option<EventStreamSettings>> = const { Cell::new(None) };
    /// What `setEventStream` made in this thread's run, beside the body
    /// it answered with, until the host takes it or the run ends.
    static STREAMS: RefCell<Vec<(Value, Kept)>> = const { RefCell::new(Vec::new()) };
}

/// Sets `[profiles.<name>.eventStreams]`: for the process, or (`thread`)
/// for this thread only, as a harness running several projects at once
/// does.
pub fn set_settings(settings: EventStreamSettings, thread: bool) {
    if thread {
        THREAD_SETTINGS.with(|s| s.set(Some(settings)));
    } else {
        *PROCESS_SETTINGS.lock().unwrap_or_else(|e| e.into_inner()) = Some(settings);
    }
}

fn settings() -> EventStreamSettings {
    THREAD_SETTINGS.with(Cell::get).unwrap_or_else(|| {
        PROCESS_SETTINGS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or_else(|| skate_config::Config::default().profiles[0].event_streams)
    })
}

// ---- what a stream keeps ----

/// What a stream keeps between its runs, frozen, so any worker can run
/// its next event.
#[derive(Clone)]
pub struct Kept {
    handler: Arc<FrozenValue>,
    context: Arc<FrozenValue>,
    request: Arc<FrozenValue>,
    state: Arc<FrozenValue>,
    /// The request as its log entries name it: `GET /progress`.
    pub line: String,
}

/// The body `response` carries, if it's a `bytes` value: its address,
/// which names it while something holds it.
fn body_of(vm: &Vm<'_>, response: &Value) -> Option<usize> {
    match vm.field(response, "body") {
        Value::Bytes(body) => Some(Rc::as_ptr(&body) as usize),
        _ => None,
    }
}

/// The stream `response` hands over, if `setEventStream` made it in
/// this thread's run and its body is still the one it was answered
/// with: what the host holds the stream with. Taken before the response
/// is read out, which takes its body.
pub fn take_stream(vm: &Vm<'_>, response: &Value) -> Option<Kept> {
    let body = body_of(vm, response)?;
    STREAMS.with(|streams| {
        let mut streams = streams.borrow_mut();
        let at = streams.iter().position(|(held, _)| match held {
            Value::Bytes(held) => Rc::as_ptr(held) as usize == body,
            _ => false,
        })?;
        Some(streams.swap_remove(at).1)
    })
}

/// The run has ended: what it answered with and didn't return is
/// forgotten.
pub(crate) fn forget_streams() {
    STREAMS.with(|streams| streams.borrow_mut().clear());
}

// ---- answering with one ----

/// `response.setEventStream(request, handler, context, state)`.
fn set_event_stream(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let response = vm.arg(args, 0).clone();
    let request = vm.arg(args, 1).clone();
    let handler = vm.arg(args, 2).clone();
    let context = vm.arg(args, 3).clone();
    let state = vm.arg(args, 4).clone();
    for (value, root) in [(&context, "context"), (&handler, "handler")] {
        if let Some((path, held)) = held_by_run(vm, value, root) {
            let (what, fix) = match held {
                Held::Lock => (
                    "a `Lock` this run holds",
                    "take the lock in the handler's function instead, since this run gives it back as it ends, before the stream opens",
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
                "an event stream can't keep `{path}`, {what}: {fix}"
            )));
        }
    }
    let method = vm.field(&request, "method").as_str().to_string();
    let path = vm.field(&vm.field(&request, "url"), "path");
    let kept = Kept {
        handler: Arc::new(FrozenValue::freeze(&handler)?),
        context: Arc::new(FrozenValue::freeze(&context)?),
        request: Arc::new(FrozenValue::freeze(&request)?),
        state: keep_state(&state, "`setEventStream` was given")?,
        line: format!("{method} {}", path.as_str()),
    };
    let mut pairs = headers_of(vm, &response);
    pairs.retain(|(name, _)| {
        name != "content-length" && !HEADERS.iter().any(|(own, _)| name.as_str() == *own)
    });
    pairs.extend(
        HEADERS
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string())),
    );
    let body = Value::bytes(Vec::new());
    let response = vm.with_field(&response, "headers", fields(pairs, Fields::Headers));
    let response = vm.with_field(&response, "body", body.clone());
    let response = vm.with_field(&response, "status", Value::Int(200));
    STREAMS.with(|streams| streams.borrow_mut().push((body, kept)));
    Ok(response)
}

// ---- the stream a function is given ----

/// What an `EventStream` value holds: where its messages go, and what
/// the stream is.
struct Stream {
    outbound: Arc<Outbound>,
    id: String,
    request: Value,
}

/// The outbound queue of the stream `value` is, or `None` for anything
/// else: what a group holds of a member.
pub(crate) fn outbound_of(value: &Value) -> Option<Arc<Outbound>> {
    let Value::Handle(handle) = value else {
        return None;
    };
    let state = handle.state.borrow();
    state
        .downcast_ref::<Stream>()
        .map(|stream| Arc::clone(&stream.outbound))
}

fn with_stream<T>(vm: &Vm<'_>, args: Args, f: impl FnOnce(&Stream) -> T) -> Result<T, Trap> {
    let Value::Handle(handle) = vm.arg(args, 0) else {
        return Err(wrong("an `EventStream` function given something else"));
    };
    let state = handle.state.borrow();
    let stream = state
        .downcast_ref::<Stream>()
        .ok_or_else(|| wrong("an `EventStream` function given another handle"))?;
    Ok(f(stream))
}

/// The `Result` of a send: `ok`, or `EventStreamClosed`.
fn sent(vm: &Vm<'_>, outbound: &Outbound, message: Outgoing) -> Value {
    match outbound.send(message) {
        Ok(()) => Value::Null,
        Err(_) => Value::failure(vm.std_record("EventStreamClosed", &[]), Vec::new()),
    }
}

fn send_text(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let outbound = with_stream(vm, args, |s| Arc::clone(&s.outbound))?;
    let text = vm.arg(args, 1).as_str().to_string();
    Ok(sent(vm, &outbound, Outgoing::Text(text.into())))
}

/// `stream.sendJson(value)`, written as `setJson` writes a body.
fn send_json(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let outbound = with_stream(vm, args, |s| Arc::clone(&s.outbound))?;
    // After `value`, the compiler passes its type (`wire_types`).
    let Value::Type(ty) = vm.arg(args, 2).clone() else {
        return Err(wrong("`sendJson` without a type"));
    };
    let mut text = String::new();
    crate::json::encode(vm, Some(&ty), vm.arg(args, 1), &mut text)?;
    Ok(sent(vm, &outbound, Outgoing::Text(text.into())))
}

/// `stream.close()`: the stream ends once what was sent has gone. The
/// code is the queue's, never written: a stream has none.
fn close(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let outbound = with_stream(vm, args, |s| Arc::clone(&s.outbound))?;
    outbound.close(1000, "");
    Ok(Value::Null)
}

fn request(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    with_stream(vm, args, |s| s.request.clone())
}

fn id(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    with_stream(vm, args, |s| Value::str(s.id.clone()))
}

// ---- an event's run ----

/// Something that happened to a stream, for its handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Happened {
    /// The client has its head.
    Opened,
    Closed,
}

impl Happened {
    /// The handler's function for it.
    fn function(self) -> &'static str {
        match self {
            Happened::Opened => "onOpen",
            Happened::Closed => "onClose",
        }
    }
}

/// Runs `happened` on a stream: the handler's function for it, with the
/// context, an `EventStream` sending to `outbound`, and the state.
/// `separate` runs it as a run of its own inside the one running (a
/// test's); otherwise it's the whole run (a worker's). Returns what the
/// stream keeps for its next event.
///
/// A failure (an error the function returned, a panic, a limit) comes
/// back as a trap saying which function failed, as does a state over
/// `websockets.state`; the stream is then ended.
pub fn event(
    vm: &mut Vm<'_>,
    kept: &Kept,
    happened: Happened,
    outbound: &Arc<Outbound>,
    id: &str,
    separate: bool,
) -> Result<Kept, Trap> {
    let function = happened.function();
    let handler = kept.handler.thaw();
    let callee = vm.field(&handler, function);
    if matches!(callee, Value::Null) {
        return Ok(kept.clone());
    }
    let stream = Value::handle(Stream {
        outbound: Arc::clone(outbound),
        id: id.to_string(),
        request: kept.request.thaw(),
    });
    let args = vec![kept.context.thaw(), stream, kept.state.thaw()];
    let called = if separate {
        vm.call_value_as_run(&callee, args)
    } else {
        vm.call_closure(&callee, args)
    };
    let value = called.map_err(|mut trap| {
        if trap.kind != TrapKind::Internal {
            trap.message = format!("the event stream's `{function}` failed: {}", trap.message);
        }
        trap
    })?;
    if let Some(failure) = vm.failure(&value) {
        let said = failure.message.clone().unwrap_or(failure.rendered.clone());
        let mut trap = Trap::new(
            TrapKind::HandlerFailure,
            format!("the event stream's `{function}` failed: {said}"),
        );
        trap.failure = Some(Box::new(failure));
        return Err(trap);
    }
    if happened == Happened::Closed {
        return Ok(kept.clone());
    }
    let state = keep_state(&value, &format!("the event stream's `{function}` returned"))?;
    Ok(Kept {
        state,
        ..kept.clone()
    })
}

// ---- the test client ----

static NEXT_CLIENT: AtomicU64 = AtomicU64::new(1);

/// What an `EventStreamClient` holds.
struct Client {
    /// What the app answered with.
    response: Value,
    /// The stream, if the app answered with one.
    open: Option<Open>,
    /// What the client has read, as a browser reads it.
    reader: Reader,
    closed: bool,
}

struct Open {
    kept: Kept,
    outbound: Arc<Outbound>,
    id: String,
}

fn with_client<T>(client: &Value, f: impl FnOnce(&mut Client) -> T) -> Result<T, Trap> {
    let Value::Handle(handle) = client else {
        return Err(wrong("an `EventStreamClient` that isn't a handle"));
    };
    let mut state = handle.state.borrow_mut();
    let client = state
        .downcast_mut::<Client>()
        .ok_or_else(|| wrong("an `EventStreamClient` of another handle"))?;
    Ok(f(client))
}

/// `connectEventStream(application, request)`: `request` sent to the
/// app, as a browser's `EventSource` sends it, and the stream opened if
/// the app answered with one, its `onOpen` run, as the server would.
fn connect(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let app = vm.arg(args, 0).clone();
    let request = vm.arg(args, 1).clone();
    let number = NEXT_CLIENT.fetch_add(1, Ordering::Relaxed);
    let mut pairs = headers_of(vm, &request);
    if !pairs.iter().any(|(name, _)| name == "accept") {
        pairs.push(("accept".to_string(), "text/event-stream".to_string()));
    }
    let request = vm.with_field(&request, "headers", fields(pairs, Fields::Headers));
    let on_request = vm.field(&app, "onRequest");
    let context = vm.field(&app, "context");
    let seed = crate::http::seed(vm);
    let response = vm.call_value_as_run(&on_request, vec![context, request, seed])?;
    let kept = take_stream(vm, &response);
    let mut reader = Reader::new();
    if kept.is_some() {
        reader.read(&preamble(number));
    }
    let client = Value::handle(Client {
        response,
        open: kept.map(|kept| Open {
            kept,
            outbound: Arc::new(Outbound::new(settings().buffer)),
            id: format!("test-{number}"),
        }),
        reader,
        closed: false,
    });
    let opened = with_client(&client, |c| {
        c.open
            .as_ref()
            .map(|o| (o.kept.clone(), Arc::clone(&o.outbound), o.id.clone()))
    })?;
    if let Some((kept, outbound, id)) = opened {
        match event(vm, &kept, Happened::Opened, &outbound, &id, true) {
            Ok(kept) => with_client(&client, |c| {
                if let Some(open) = &mut c.open {
                    open.kept = kept;
                }
            })?,
            Err(trap) if trap.kind == TrapKind::Internal => return Err(trap),
            Err(trap) => {
                vm.log(Level::Error, &trap.message);
                outbound.close(1011, "");
            }
        }
        deliver(vm, &client)?;
    }
    Ok(client)
}

/// Reads what the server has queued for the client since the test last
/// looked, written in the stream's format and read back as a browser
/// reads it; then a close it asked for, which ends the stream and runs
/// `onClose`. A client the test doesn't use isn't reading, and falls
/// behind as a slow one would.
fn deliver(vm: &mut Vm<'_>, client: &Value) -> Result<(), Trap> {
    let Some((kept, outbound)) = with_client(client, |c| {
        if c.closed {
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
    let mut written = String::new();
    for message in &taken.messages {
        if let Outgoing::Text(text) = message {
            frame(text, &mut written);
        }
    }
    with_client(client, |c| c.reader.read(&written))?;
    if let Some(close) = taken.close {
        if close.overflowed {
            vm.log(
                Level::Warning,
                &format!(
                    "{} closed: the client fell more than eventStreams.buffer ({}) behind",
                    kept.line,
                    show_size(settings().buffer)
                ),
            );
        }
        end(vm, client)?;
    }
    Ok(())
}

/// The stream has ended: `onClose` runs, with the last state, on a
/// stream that sends nothing more.
fn end(vm: &mut Vm<'_>, client: &Value) -> Result<(), Trap> {
    let open = with_client(client, |c| {
        c.closed = true;
        c.open
            .as_ref()
            .map(|o| (o.kept.clone(), Arc::clone(&o.outbound), o.id.clone()))
    })?;
    let Some((kept, outbound, id)) = open else {
        return Ok(());
    };
    outbound.end();
    match event(vm, &kept, Happened::Closed, &outbound, &id, true) {
        Ok(_) => Ok(()),
        Err(trap) if trap.kind == TrapKind::Internal => Err(trap),
        Err(trap) => {
            vm.log(Level::Error, &trap.message);
            Ok(())
        }
    }
}

/// Whether the app answered with a stream: a test that reads one it
/// didn't has a mistake in it.
fn opened(vm: &Vm<'_>, client: &Value, what: &str) -> Result<(), Trap> {
    let (status, open) = with_client(client, |c| {
        (vm.field(&c.response, "status").as_int(), c.open.is_some())
    })?;
    if !open {
        return Err(panic(format!(
            "the app answered with {status}, not an event stream, so there's nothing to {what}: `client.response` is what it answered"
        )));
    }
    Ok(())
}

fn client_response(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    with_client(vm.arg(args, 0), |c| c.response.clone())
}

fn client_received(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let client = vm.arg(args, 0).clone();
    opened(vm, &client, "read")?;
    deliver(vm, &client)?;
    with_client(&client, |c| {
        Value::array(
            c.reader
                .messages
                .iter()
                .map(|t| Value::str(t.clone()))
                .collect(),
        )
    })
}

/// `client.close()`: the client goes, as a browser's tab closing, and
/// the handler's `onClose` runs. Closing again does nothing.
fn client_close(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let client = vm.arg(args, 0).clone();
    opened(vm, &client, "close")?;
    deliver(vm, &client)?;
    if with_client(&client, |c| c.closed)? {
        return Ok(Value::Null);
    }
    end(vm, &client)?;
    Ok(Value::Null)
}

fn client_closed(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let client = vm.arg(args, 0).clone();
    deliver(vm, &client)?;
    with_client(&client, |c| Value::Bool(c.closed))
}
