//! A trap as JSON: the shape `skate test --format=json` and the dev
//! error responses share.

use serde_json::{Value as Json, json};
use skate_vm::{Location, Trap};

pub fn trap(trap: &Trap) -> Json {
    json!({
        "kind": format!("{:?}", trap.kind),
        "message": trap.message,
        "stack": trap.stack.iter().map(location).collect::<Vec<_>>(),
        "failure": trap.failure.as_ref().map(|failure| json!({
            "errorType": failure.error_type,
            "message": failure.message,
            "rendered": failure.rendered,
            "trace": failure.trace.iter().map(location).collect::<Vec<_>>(),
        })),
    })
}

pub fn location(location: &Location) -> Json {
    json!({
        "file": location.file,
        "line": location.line,
        "column": location.column,
        "function": location.function,
    })
}
