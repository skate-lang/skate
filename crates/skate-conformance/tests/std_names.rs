//! Every function the standard library exports is named for what it
//! does, so its name starts with a verb: `fetchOne`, `readAs`,
//! `isEqualInConstantTime`. Nouns belong to types, fields and
//! properties, which are exempt (`length`, `keys`, `closed`).
//!
//! The check is a heuristic: a name's first word, up to its first
//! capital, has to be in `VERBS`. A conversion is a verb by convention,
//! as Rust's API guidelines treat `to_` and `from_`: `to` or `from`
//! followed by what it converts to or from (`toHex`, `fromSeconds`),
//! never alone. Anything else needs the owner's approval, recorded in
//! `EXCEPTIONS` with its reason.
//!
//! A new verb is added to `VERBS`; a name that isn't one is renamed, or
//! goes to the owner. An exception the library no longer exports fails
//! too, so the list never outlives what it excuses.

use std::path::PathBuf;

/// Words a function's name may start with. A word belongs here only
/// when it is a verb: what the function does, not what it gives back.
const VERBS: &[&str] = &[
    "accept",
    "acquire",
    "add",
    "advance",
    "answer",
    "assert",
    "begin",
    "build",
    "call",
    "cancel",
    "check",
    "clamp",
    "close",
    "commit",
    "compare",
    "compress",
    "compute",
    "configure",
    "connect",
    "contains",
    "convert",
    "copy",
    "count",
    "create",
    "decode",
    "decompress",
    "decrypt",
    "delete",
    "describe",
    "disconnect",
    "dispatch",
    "divide",
    "embed",
    "encode",
    "encrypt",
    "ends",
    "enumerate",
    "escape",
    "execute",
    "fetch",
    "fill",
    "filter",
    "find",
    "finish",
    "flush",
    "format",
    "generate",
    "get",
    "guard",
    "has",
    "hash",
    "insert",
    "inspect",
    "intercept",
    "is",
    "join",
    "list",
    "load",
    "lock",
    "log",
    "lose",
    "make",
    "map",
    "match",
    "matches",
    "merge",
    "move",
    "open",
    "pad",
    "parse",
    "pop",
    "preview",
    "print",
    "publish",
    "push",
    "read",
    "redirect",
    "reduce",
    "refuse",
    "release",
    "remove",
    "render",
    "replace",
    "require",
    "reset",
    "resize",
    "reveal",
    "rollback",
    "round",
    "run",
    "save",
    "send",
    "set",
    "shift",
    "sign",
    "slice",
    "sort",
    "split",
    "starts",
    "subscribe",
    "take",
    "test",
    "trim",
    "try",
    "unsubscribe",
    "update",
    "upgrade",
    "verify",
    "write",
];

/// Names the owner approved although they don't start with a verb, each
/// with its reason. `Type.name` for an associated function, the bare
/// name for a `self` or top-level function, whatever type has it.
const EXCEPTIONS: &[(&str, &str)] = &[
    (
        "Timestamp.now",
        "seven of eight surveyed languages say `now`; `readClock` describes the mechanism, not the answer",
    ),
    (
        "indexOf",
        "JavaScript's name, which no verb-first name reads better than",
    ),
    (
        "lastIndexOf",
        "JavaScript's name, which no verb-first name reads better than",
    ),
    (
        "some",
        "JavaScript's name; no surveyed language has a verb-first `some`/`every` pair",
    ),
    (
        "every",
        "JavaScript's name; no surveyed language has a verb-first `some`/`every` pair",
    ),
    (
        "union",
        "set algebra's term, as JavaScript's `Set` (ES2025), Rust and Python name it; `unite` reads oddly",
    ),
    (
        "intersection",
        "set algebra's term, as JavaScript's `Set` (ES2025), Rust and Python name it",
    ),
    (
        "difference",
        "set algebra's term, as JavaScript's `Set` (ES2025), Rust and Python name it",
    ),
];

/// Every exported function in the standard library's files: the name as
/// declared (`Timestamp.now`, `fetchOne`) and the file it's in. A
/// constant counts when its value is a lambda: `=>` comes before the
/// `;` that would end a plain value.
fn exported_functions() -> Vec<(String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/skate");
    let mut found = Vec::new();
    let mut files = Vec::new();
    let mut folders = vec![dir.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("the standard library's files") {
            let path = entry.expect("a file").path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "sk8") {
                files.push(path);
            }
        }
    }
    files.sort();
    for path in files {
        let text = std::fs::read_to_string(&path).expect("a readable file");
        let file = path
            .strip_prefix(&dir)
            .expect("under packages/skate")
            .to_string_lossy()
            .replace('\\', "/");
        for (at, _) in text.match_indices("\nexport constant ") {
            let rest = &text[at + "\nexport constant ".len()..];
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '_')
                .collect();
            let after = rest[name.len()..].trim_start();
            if name.is_empty() || !after.starts_with('=') {
                continue;
            }
            let value = &after[1..];
            let arrow = value.find("=>");
            let end = value.find(";\n");
            if value.trim_start().starts_with('(')
                && arrow.is_some_and(|a| end.is_none_or(|e| a < e))
            {
                found.push((name, file.clone()));
            }
        }
    }
    found
}

/// The name without its type: `now` of `Timestamp.now`.
fn member(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// The first word of a camel-case name: `fetch` of `fetchOneOrNull`.
fn first_word(name: &str) -> &str {
    let end = name
        .char_indices()
        .find(|(_, c)| c.is_ascii_uppercase())
        .map_or(name.len(), |(i, _)| i);
    &name[..end]
}

/// `to` or `from` followed by what is converted: `toHex`, `fromSeconds`.
fn is_conversion(name: &str) -> bool {
    ["to", "from"].iter().any(|prefix| {
        name.strip_prefix(prefix)
            .and_then(|rest| rest.chars().next())
            .is_some_and(|c| c.is_ascii_uppercase())
    })
}

fn excused(name: &str) -> bool {
    EXCEPTIONS
        .iter()
        .any(|(allowed, _)| *allowed == name || *allowed == member(name))
}

#[test]
fn every_exported_function_starts_with_a_verb() {
    let functions = exported_functions();
    assert!(
        functions.len() > 200,
        "the scan found only {} functions, so it is reading the files wrong",
        functions.len()
    );
    let offending: Vec<String> = functions
        .iter()
        .filter(|(name, _)| {
            let own = member(name);
            !VERBS.contains(&first_word(own)) && !is_conversion(own) && !excused(name)
        })
        .map(|(name, file)| format!("`{name}` in {file}"))
        .collect();
    assert!(
        offending.is_empty(),
        "every exported function's name starts with a verb, and these don't:\n  {}\n\
         Rename each to say what it does (`fetchOne`, not `one`), make it a \
         `property` if it's a fact about its value, or, if its first word is \
         a verb this test doesn't know, add it to `VERBS`. An exception needs \
         the owner's approval and goes in `EXCEPTIONS` with its reason.",
        offending.join("\n  ")
    );
}

#[test]
fn every_exception_is_still_exported() {
    let functions = exported_functions();
    for (allowed, reason) in EXCEPTIONS {
        assert!(!reason.is_empty(), "`{allowed}` needs its reason");
        assert!(
            functions
                .iter()
                .any(|(name, _)| name == allowed || member(name) == *allowed),
            "`{allowed}` is excused but no longer exported: remove it from `EXCEPTIONS`"
        );
    }
}

/// The heuristic has to tell a verb from a noun, a conversion from a
/// bare `to`, and an exception from a name that merely shares its type.
#[test]
fn the_check_tells_verbs_from_the_rest() {
    assert_eq!(first_word("fetchOneOrNull"), "fetch");
    assert_eq!(first_word("one"), "one");
    assert!(VERBS.contains(&first_word("readAs")));
    assert!(!VERBS.contains(&first_word("quotient")));
    assert!(is_conversion("toHex") && is_conversion("fromSeconds"));
    assert!(!is_conversion("to") && !is_conversion("from") && !is_conversion("total"));
    assert!(excused("Timestamp.now") && !excused("Duration.now"));
    assert!(excused("indexOf"));
}
