//! `@skate.regex`: patterns checked at compile time, run by the `regex`
//! crate, which takes time proportional to the text whatever the pattern.
//!
//! The checker has already parsed every pattern a program writes, so
//! compiling one here only fails when a hole made it too large. A pattern
//! is compiled once per distinct text and shared.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use std::hash::{Hash, Hasher};

use regex::Captures;
use skate_bytecode::{Tag, TypeDesc};
use skate_vm::{Args, Piece, Resource, Template, Trap, Value, Vm};

use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.regex.literal", literal),
    ("@skate.regex.escapeText", escape_text),
    ("@skate.regex.Regex.source", source),
    ("@skate.regex.Regex.matchWhole", whole_match),
    ("@skate.regex.Regex.matchFirst", first_match),
    ("@skate.regex.Regex.matchAll", all_matches),
    ("@skate.regex.Regex.matches", matches),
    ("@skate.regex.Regex.replace", replace),
    ("@skate.regex.Regex.split", split),
];

/// A `Regex` is a resource of this kind, so a top-level constant can
/// hold one: its settings are its groups' layout and its pattern text,
/// `"<tag>\n<pattern>"`, and its id a hash of them, so two patterns with
/// the same text and groups are `==`.
const KIND: &str = "Regex";

/// A pattern as it runs: searching, and anchored to the whole text, with
/// the layout its groups are read into.
struct Compiled {
    source: String,
    search: Rc<regex::Regex>,
    whole: Rc<regex::Regex>,
    groups: Option<Tag>,
}

thread_local! {
    /// Patterns by text, compiled once: a literal in a function is
    /// evaluated on every call, and a top-level one is shared without its
    /// compiled form, which can't be frozen.
    static CACHE: RefCell<HashMap<String, Pair>> = RefCell::new(HashMap::new());
}

/// A pattern compiled to search, and to match the whole text.
type Pair = (Rc<regex::Regex>, Rc<regex::Regex>);

fn compile(source: &str) -> Result<Pair, Trap> {
    if let Some(found) = CACHE.with(|cache| cache.borrow().get(source).cloned()) {
        return Ok(found);
    }
    let build = |text: &str| {
        regex::Regex::new(text).map_err(|error| match error {
            regex::Error::CompiledTooBig(_) => panic(
                "a pattern is too large to run: a hole holds more text than a pattern can be built from",
            ),
            other => wrong(&format!("a checked pattern didn't compile: {other}")),
        })
    };
    let search = Rc::new(build(source)?);
    // `\A` and `\z` rather than `^` and `$`: under `(?m)` those match at
    // line breaks, and the whole text is meant.
    let whole = Rc::new(build(&format!(r"\A(?:{source})\z"))?);
    CACHE.with(|cache| {
        cache
            .borrow_mut()
            .insert(source.to_string(), (search.clone(), whole.clone()))
    });
    Ok((search, whole))
}

fn literal(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let source = vm.arg(args, 0).as_str().to_string();
    let Value::Type(groups) = vm.arg(args, 1).clone() else {
        return Err(wrong("a pattern without its groups' type"));
    };
    compile(&source)?;
    let tag = match &*groups {
        TypeDesc::Record { tag, .. } => tag.0.to_string(),
        _ => String::from("-"),
    };
    let settings = format!("{tag}\n{source}");
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    settings.hash(&mut hasher);
    Ok(Value::Resource(Rc::new(Resource {
        id: hasher.finish(),
        kind: KIND.to_string(),
        settings,
        ty: None,
    })))
}

fn escape_text(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::str(regex::escape(vm.arg(args, 0).as_str())))
}

/// The receiver's compiled pattern.
fn this(vm: &Vm<'_>, args: Args) -> Result<Compiled, Trap> {
    let Value::Resource(resource) = vm.arg(args, 0) else {
        return Err(wrong("a `Regex` that isn't one"));
    };
    let Some((tag, source)) = resource.settings.split_once('\n') else {
        return Err(wrong("a `Regex` that isn't one"));
    };
    let (search, whole) = compile(source)?;
    Ok(Compiled {
        source: source.to_string(),
        search,
        whole,
        groups: tag.parse().ok().map(Tag),
    })
}

fn source(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::str(this(vm, args)?.source.as_str()))
}

/// The group a field is read from. A field's name is composed (NFC),
/// while the pattern keeps its text as written, so a group named with
/// `e` and a separate accent is found by its composed name too.
fn group<'t>(
    regex: &regex::Regex,
    captures: &Captures<'t>,
    name: &str,
) -> Option<regex::Match<'t>> {
    if let Some(found) = captures.name(name) {
        return Some(found);
    }
    use unicode_normalization::UnicodeNormalization;
    let index = regex
        .capture_names()
        .position(|group| group.is_some_and(|group| group.nfc().eq(name.chars())))?;
    captures.get(index)
}

/// A `Match`: the text, its start in characters, and its groups.
fn found(vm: &Vm<'_>, pattern: &Compiled, text: &str, captures: &Captures<'_>) -> Value {
    let whole = captures.get(0).expect("a match covers something");
    let start = text[..whole.start()].chars().count();
    let groups = match pattern.groups {
        Some(tag) => {
            let code = vm.code();
            let layout = &code.layouts[usize::from(tag.0)];
            let fields = layout
                .fields
                .iter()
                .map(|id| {
                    let name = &code.fields[usize::from(id.0)];
                    group(&pattern.search, captures, name)
                        .map_or(Value::Null, |group| Value::str(group.as_str()))
                })
                .collect();
            Value::record(tag.0, fields)
        }
        None => Value::Null,
    };
    vm.std_record(
        "Match",
        &[
            ("text", Value::str(whole.as_str())),
            (
                "start",
                Value::Int(i64::try_from(start).unwrap_or(i64::MAX)),
            ),
            ("groups", groups),
        ],
    )
}

fn whole_match(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let pattern = this(vm, args)?;
    let text = vm.arg(args, 1).as_str().to_string();
    Ok(match pattern.whole.captures(&text) {
        Some(captures) => found(vm, &pattern, &text, &captures),
        None => Value::Null,
    })
}

fn first_match(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let pattern = this(vm, args)?;
    let text = vm.arg(args, 1).as_str().to_string();
    Ok(match pattern.search.captures(&text) {
        Some(captures) => found(vm, &pattern, &text, &captures),
        None => Value::Null,
    })
}

fn all_matches(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let pattern = this(vm, args)?;
    let text = vm.arg(args, 1).as_str().to_string();
    let limit = crate::string::limit(vm, args, 2, "matchAll")?.unwrap_or(usize::MAX);
    let all: Vec<Value> = pattern
        .search
        .captures_iter(&text)
        .take(limit)
        .map(|captures| found(vm, &pattern, &text, &captures))
        .collect();
    Ok(Value::array(all))
}

fn matches(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let pattern = this(vm, args)?;
    Ok(Value::Bool(
        pattern.whole.is_match(vm.arg(args, 1).as_str()),
    ))
}

/// Each match replaced by `to`, its `{$name}` placeholders filled from
/// the match's groups. Nothing in `to` is special besides those: `$` and
/// `\` are themselves.
fn replace(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let pattern = this(vm, args)?;
    let text = vm.arg(args, 1).as_str().to_string();
    let to: Template = match vm.arg(args, 2) {
        Value::Template(template) => (***template).clone(),
        other => Template {
            pieces: vec![Piece::Text(other.as_str().to_string())],
        },
    };
    let limit = crate::string::limit(vm, args, 3, "replace")?.unwrap_or(usize::MAX);
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for captures in pattern.search.captures_iter(&text).take(limit) {
        let whole = captures.get(0).expect("a match covers something");
        out.push_str(&text[last..whole.start()]);
        out.push_str(
            &to.render_with(|name| group(&pattern.search, &captures, name).map(|g| g.as_str())),
        );
        last = whole.end();
    }
    out.push_str(&text[last..]);
    Ok(Value::str(out))
}

fn split(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let pattern = this(vm, args)?;
    let text = vm.arg(args, 1).as_str().to_string();
    let limit = crate::string::limit(vm, args, 2, "split")?.unwrap_or(usize::MAX);
    let parts: Vec<Value> = pattern
        .search
        .splitn(&text, limit)
        .map(Value::str)
        .collect();
    Ok(Value::array(parts))
}
