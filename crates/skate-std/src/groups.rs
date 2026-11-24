//! `@skate.http.websocket`'s `ConnectionGroups`: named groups of this process's
//! open connections, for sending one message to many with no run per
//! recipient (decisions: *WebSockets and pub/sub*, 13 and 29).
//!
//! A `ConnectionGroups` is a resource handle naming one
//! [`skate_hub::Groups`], which this file keeps by id. Sending appends
//! the text to each member's outbound queue on the caller's thread, and
//! the server's I/O threads write it; the test client reads its queue
//! when the test next uses it. A member is a WebSocket or an event
//! stream; one that falls past its buffer (`websockets.buffer`,
//! `eventStreams.buffer`) is closed and the send still returns.
//!
//! One belongs to the version of the program that made it: a top-level
//! one is kept until that version is released ([`retire`]), and one a
//! run made goes when the run ends ([`forget`]), as a `Shared` value
//! does. A connection leaves its groups when it closes, so a released
//! version's groups are empty by then; letting go of them is tidying.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, RwLock};

use skate_hub::{Groups, Outbound, Outgoing};
use skate_vm::{Args, Resource, Trap, Value, Vm};

use crate::websocket::{closing, outbound_of};
use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.http.websocket.ConnectionGroups.create", create),
    ("@skate.http.websocket.ConnectionGroups.add", add),
    ("@skate.http.websocket.ConnectionGroups.remove", remove),
    ("@skate.http.websocket.ConnectionGroups.sendText", send_text),
    ("@skate.http.websocket.ConnectionGroups.sendJson", send_json),
    ("@skate.http.websocket.ConnectionGroups.close", close),
    ("@skate.http.websocket.ConnectionGroups.closeAll", close_all),
    ("@skate.http.websocket.ConnectionGroups.count", count),
];

/// The longest a group's name may be, in bytes of UTF-8.
pub const NAME_BYTES: usize = 255;

const KIND: &str = "ConnectionGroups";

/// Every `ConnectionGroups` kept, by id. Read on every call, written only
/// when one is made or let go of.
static KEPT: LazyLock<RwLock<HashMap<u64, Arc<Groups>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Lets go of these `ConnectionGroups` (see [`crate::end_run`]).
pub(crate) fn forget(ids: &[u64]) {
    if ids.is_empty() {
        return;
    }
    KEPT.write()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|id, _| !ids.contains(id));
}

/// How many groups have members, and how many members, across every
/// `ConnectionGroups` the process keeps, for `skate serve status`.
pub fn tally() -> skate_hub::Tally {
    let kept: Vec<Arc<Groups>> = KEPT
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .cloned()
        .collect();
    let mut tally = skate_hub::Tally::default();
    for groups in kept {
        tally += groups.tally();
    }
    tally
}

/// Lets go of the `ConnectionGroups` among a released version's
/// top-level handles (see [`crate::retire`]).
pub(crate) fn retire(resources: &[Resource]) {
    let ids: Vec<u64> = resources
        .iter()
        .filter(|r| r.kind == KIND)
        .map(|r| r.id)
        .collect();
    forget(&ids);
}

/// The groups `self` names, or a panic for one whose run has ended.
fn groups(vm: &Vm<'_>, args: Args) -> Result<Arc<Groups>, Trap> {
    let Value::Resource(resource) = vm.arg(args, 0) else {
        return Err(wrong("a `ConnectionGroups` function given something else"));
    };
    if resource.kind != KIND {
        return Err(wrong("a `ConnectionGroups` function given another handle"));
    }
    let kept = KEPT.read().unwrap_or_else(|e| e.into_inner());
    kept.get(&resource.id).cloned().ok_or_else(|| {
        panic(
            "these `ConnectionGroups` were made by a run that has ended, or by a version of the program that has been released: make them at the top level and pass them in the context, where every run reaches the same ones",
        )
    })
}

/// The group's name at `i`, unless it's longer than a name may be.
fn name(vm: &Vm<'_>, args: Args, i: usize) -> Result<String, Trap> {
    let name = vm.arg(args, i).as_str();
    if name.len() > NAME_BYTES {
        return Err(panic(format!(
            "a group's name is at most {NAME_BYTES} bytes of UTF-8, and this one takes {}: name the group by an id (`user:{{id}}`) rather than by what it's about",
            name.len()
        )));
    }
    Ok(name.to_string())
}

/// The connection at `i`'s outbound queue.
fn connection(vm: &Vm<'_>, args: Args, i: usize) -> Result<Arc<Outbound>, Trap> {
    outbound_of(vm.arg(args, i)).ok_or_else(|| {
        wrong("a `ConnectionGroups` function given something other than a connection")
    })
}

/// `ConnectionGroups.create()`.
fn create(_vm: &mut Vm<'_>, _args: Args) -> Result<Value, Trap> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    KEPT.write()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, Groups::new());
    // Forgotten when this run ends, unless the program keeps it as a
    // top-level constant.
    crate::configured(KIND, id);
    Ok(Value::Resource(Rc::new(Resource {
        id,
        kind: KIND.to_string(),
        settings: String::new(),
        ty: None,
    })))
}

/// `groups.add(connection, name)`.
fn add(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let groups = groups(vm, args)?;
    let connection = connection(vm, args, 1)?;
    let name = name(vm, args, 2)?;
    groups.add(&connection, &name);
    Ok(Value::Null)
}

/// `groups.remove(connection, name)`.
fn remove(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let groups = groups(vm, args)?;
    let connection = connection(vm, args, 1)?;
    let name = name(vm, args, 2)?;
    groups.remove(&connection, &name);
    Ok(Value::Null)
}

/// `groups.sendText(name, text)`.
fn send_text(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let groups = groups(vm, args)?;
    let name = name(vm, args, 1)?;
    let text = vm.arg(args, 2).as_str();
    groups.send(&name, &Outgoing::Text(text.into()));
    Ok(Value::Null)
}

/// `groups.sendJson(name, Type, value)`, written once as `setJson`
/// writes a body, and the one text sent to every member.
fn send_json(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let groups = groups(vm, args)?;
    let name = name(vm, args, 1)?;
    let Value::Type(ty) = vm.arg(args, 2).clone() else {
        return Err(wrong("`sendJson` without a type"));
    };
    let mut text = String::new();
    crate::json::encode(vm, Some(&ty), vm.arg(args, 3), &mut text)?;
    groups.send(&name, &Outgoing::Text(text.into()));
    Ok(Value::Null)
}

/// `groups.close(name, code, reason)`.
fn close(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let groups = groups(vm, args)?;
    let name = name(vm, args, 1)?;
    let reason = vm.arg(args, 3).as_str().to_string();
    let code = closing(vm.arg(args, 2).as_int(), &reason)?;
    groups.close(&name, code, &reason);
    Ok(Value::Null)
}

/// `groups.closeAll(code, reason)`.
fn close_all(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let groups = groups(vm, args)?;
    let reason = vm.arg(args, 2).as_str().to_string();
    let code = closing(vm.arg(args, 1).as_int(), &reason)?;
    groups.close_all(code, &reason);
    Ok(Value::Null)
}

/// `groups.count(name)`.
fn count(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let groups = groups(vm, args)?;
    let name = name(vm, args, 1)?;
    Ok(Value::Int(
        i64::try_from(groups.count(&name)).unwrap_or(i64::MAX),
    ))
}
