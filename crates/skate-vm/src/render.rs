//! Values written the way Skate code would write them, for tests,
//! messages and error keys. A `Map` is the exception: its entries are
//! shown as the `{ key, value }` records a `for` loop gives, since a
//! map with keys that aren't strings has no literal form to show.

use skate_bytecode::{Code, TypeDesc, Width};

use crate::depth::MAX_DEPTH;
use crate::fields::{Narrowing, written_as, written_fields};

use crate::value::{Json, Value};

/// A built-in value as a text template shows it: text as itself, `null`
/// as nothing, numbers in their shortest exact form (a `decimal` keeps
/// its decimal places: `1.50`), a query as its parameterised SQL. `w` is a
/// number's type, for `u64` and `f32`.
pub fn text(value: &Value, w: Width) -> String {
    match value {
        Value::Str(s) => s.to_string(),
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) if w == Width::U64 => (*i as u64).to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) if w == Width::F32 => (*f as f32).to_string(),
        Value::Float(f) => f.to_string(),
        Value::Decimal(d) => d.decimal().to_string(),
        // A query shows its parameterised text, the values left as `?`:
        // the text a database runs depends on the connection, and the
        // values are a deliberate call (`db.preview`), never something
        // that happens wherever a query reaches a string.
        Value::Sql(query) => query.parameterised(),
        // The checker lets only built-in values reach here; anything else
        // shows as Skate would write it rather than not at all.
        other => format!("{other:?}"),
    }
}

/// How much of a value a message shows, in bytes: a log line, an error
/// page or a failed test has no use for more. It bounds the work too,
/// since a value can hold one part many times over (`a = [a, a]` forty
/// times shows 2^40 numbers), and showing each took as long as that.
pub const MAX_RENDERED: usize = 64 * 1024;

/// Whether `out` has shown as much as [`MAX_RENDERED`] allows.
fn is_full(out: &str) -> bool {
    out.len() >= MAX_RENDERED
}

pub fn render(code: &Code, value: &Value) -> String {
    let mut out = String::new();
    write(code, None, value, &mut out, 0);
    out
}

/// `ty` is the type the value is held as, where a record's layout says
/// it: a field typed as an anonymous record shows only the fields that
/// type lists, as JSON writes it, since a log or an error page is
/// written out as surely as a response is (`written_fields`).
///
/// `depth` is how many values `value` is inside. Past [`MAX_DEPTH`] a
/// value shows as `…`: a message has no use for a list that long, and
/// the stack stays shallow however deep the value goes. Past
/// [`MAX_RENDERED`] bytes, the rest of each list shows as one `…`.
fn write(code: &Code, ty: Option<&TypeDesc>, value: &Value, out: &mut String, depth: usize) {
    if depth > MAX_DEPTH || is_full(out) {
        out.push('…');
        return;
    }
    let depth = depth + 1;
    let list =
        |items: &mut dyn Iterator<Item = &Value>, item_ty: Option<&TypeDesc>, out: &mut String| {
            for (i, item) in items.enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                if is_full(out) {
                    out.push('…');
                    break;
                }
                write(code, item_ty, item, out, depth);
            }
        };
    match value {
        // Whatever it holds, never shown: logs, error pages and test
        // failures all render through here.
        Value::Secret(_) => out.push_str("[redacted]"),
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(f) => out.push_str(&format!("{f:?}")),
        Value::Decimal(d) => out.push_str(&d.decimal().to_string()),
        Value::Str(s) => {
            out.push('\'');
            for c in s.chars() {
                match c {
                    '\\' => out.push_str("\\\\"),
                    '\'' => out.push_str("\\'"),
                    c if is_invisible(c) => out.push_str(&format!("\\u{{{:x}}}", u32::from(c))),
                    c => out.push(c),
                }
            }
            out.push('\'');
        }
        // No literal syntax, so this renders as the call that would
        // make it: exact, short, and the same digits as `toHex`.
        Value::Bytes(data) => {
            out.push_str("bytes.fromHex('");
            for byte in data.iter() {
                out.push_str(&format!("{byte:02x}"));
            }
            out.push_str("')");
        }
        Value::Array(items) => {
            out.push('[');
            let item_ty = held(ty, |member| match member {
                TypeDesc::Array(item) => Some(&**item),
                _ => None,
            });
            list(&mut items.iter(), item_ty, out);
            out.push(']');
        }
        Value::Record(record) => {
            let (shown_as, _) = written_as(code, ty, record, Narrowing::Anonymous);
            let layout = &code.layouts[usize::from(shown_as)];
            let Some(fields) = written_fields(code, ty, record, Narrowing::Anonymous) else {
                // Not a record of its type, which the checker rules
                // out: shown without its fields rather than with ones
                // the type doesn't list.
                out.push_str("{ … }");
                return;
            };
            if layout.named {
                out.push_str(&layout.name);
                out.push(' ');
            }
            if fields.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{ ");
            for (i, (field, field_ty, value)) in fields.into_iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                if is_full(out) {
                    out.push('…');
                    break;
                }
                out.push_str(&code.fields[usize::from(field.0)]);
                out.push_str(": ");
                write(code, Some(&field_ty), value, out, depth);
            }
            out.push_str(" }");
        }
        Value::Map(map) => {
            // Entries in the shape a `for` loop gives them. A map with
            // keys that aren't strings has no literal form, so this is
            // the clearest shape rather than one that could be pasted
            // back: `Map(…)` converts a record.
            out.push_str("Map([");
            let value_ty = held(ty, |member| match member {
                TypeDesc::Map(_, value) => Some(&**value),
                _ => None,
            });
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                if is_full(out) {
                    out.push('…');
                    break;
                }
                out.push_str("{ key: ");
                write(code, None, &k.0, out, depth);
                out.push_str(", value: ");
                write(code, value_ty, v, out, depth);
                out.push_str(" }");
            }
            out.push_str("])");
        }
        Value::Set(set) => {
            out.push_str("Set([");
            list(&mut set.iter().map(|k| &k.0), None, out);
            out.push_str("])");
        }
        Value::Closure(closure) => {
            let name = &code.functions[closure.function as usize].name;
            out.push_str(&format!("<function {name}>"));
        }
        Value::Failure(failure) => {
            out.push_str("failure(");
            write(code, None, &failure.error, out, depth);
            out.push(')');
        }
        Value::Ok(inner) => {
            out.push_str("ok(");
            write(code, None, inner, out, depth);
            out.push(')');
        }
        Value::Iterator(_) => out.push_str("<iterator>"),
        Value::Handle(_) => out.push_str("<handle>"),
        // A database's or a Redis server's settings say what it
        // connects to (a Redis server's never hold its password); any
        // other resource is a key (`EncryptionKey`), whose settings are
        // the key itself and are never shown.
        Value::Resource(resource) if resource.kind == "Database" || resource.kind == "Redis" => {
            out.push_str(&format!(
                "<{} {}>",
                resource.kind,
                redact_url(&resource.settings)
            ));
        }
        Value::Resource(resource) => out.push_str(&format!("<{}>", resource.kind)),
        Value::Type(_) => out.push_str("<type>"),
        Value::Json(_) => {
            out.push_str("<json ");
            json(value, out, depth);
            out.push('>');
        }
        Value::Sql(query) => {
            out.push_str("sql`");
            for piece in &query.pieces {
                match piece {
                    crate::value::SqlPiece::Text(text) => out.push_str(text),
                    crate::value::SqlPiece::Bind(value, _) => {
                        out.push('{');
                        write(code, None, value, out, depth);
                        out.push('}');
                    }
                    crate::value::SqlPiece::Placeholder(name) => {
                        out.push_str("{$");
                        out.push_str(name);
                        out.push('}');
                    }
                    crate::value::SqlPiece::Invalid(message) => {
                        out.push_str("{invalid: ");
                        out.push_str(message);
                        out.push('}');
                    }
                }
            }
            out.push('`');
        }
        Value::Template(template) => {
            out.push('`');
            for piece in &template.pieces {
                match piece {
                    crate::value::Piece::Text(text) => out.push_str(text),
                    crate::value::Piece::Placeholder(name, _) => {
                        out.push_str("{$");
                        out.push_str(name);
                        out.push('}');
                    }
                    crate::value::Piece::Format(format) => {
                        out.push_str("{$");
                        out.push_str(&format.name);
                        out.push('}');
                    }
                    crate::value::Piece::Wrap(wrap) => {
                        out.push_str("{#");
                        out.push_str(&wrap.name);
                        out.push('}');
                        out.push_str(&render_template_names(&wrap.content));
                        out.push_str("{/");
                        out.push_str(&wrap.name);
                        out.push('}');
                    }
                    // Shown by what it waits for: its selectors' values.
                    crate::value::Piece::Select(selection) => {
                        out.push_str("{.match");
                        for selector in &selection.selectors {
                            out.push(' ');
                            out.push_str(&render_template_names(&selector.value));
                        }
                        out.push('}');
                    }
                }
            }
            out.push('`');
        }
    }
}

/// What `part` finds in `ty`, or in the member of a union it finds it
/// in: an array's item type, a map's value type.
fn held<'t>(
    ty: Option<&'t TypeDesc>,
    part: impl Fn(&'t TypeDesc) -> Option<&'t TypeDesc>,
) -> Option<&'t TypeDesc> {
    match ty? {
        TypeDesc::Union(members) => members.iter().find_map(part),
        ty => part(ty),
    }
}

/// A `Json` value as compact JSON text, `…` past [`MAX_DEPTH`] and
/// [`MAX_RENDERED`] as [`write`] shows it.
fn json(value: &Value, out: &mut String, depth: usize) {
    if depth > MAX_DEPTH || is_full(out) {
        out.push('…');
        return;
    }
    let depth = depth + 1;
    let Value::Json(node) = value else {
        return out.push('?');
    };
    let string = |text: &str, out: &mut String| {
        out.push('"');
        out.push_str(&text.replace('\\', "\\\\").replace('"', "\\\""));
        out.push('"');
    };
    match &***node {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Number(text) => out.push_str(text),
        Json::String(text) => string(text, out),
        Json::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if is_full(out) {
                    out.push('…');
                    break;
                }
                json(item, out, depth);
            }
            out.push(']');
        }
        Json::Object(members) => {
            out.push('{');
            for (i, (name, item)) in members.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if is_full(out) {
                    out.push('…');
                    break;
                }
                string(name, out);
                out.push(':');
                json(item, out, depth);
            }
            out.push('}');
        }
    }
}

/// A URL with any password replaced by `…`: `postgres://ann:s3cret@db/app`
/// is shown as `postgres://ann:…@db/app`. A database URL is shown on
/// error pages and in `ConnectError`, and a password must never be.
pub fn redact_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let Some((credentials, host)) = authority.rsplit_once('@') else {
        return url.to_string();
    };
    match credentials.split_once(':') {
        Some((user, _)) => format!("{scheme}://{user}:…@{host}{tail}"),
        None => url.to_string(),
    }
}

/// A character a reader can't see, or can't tell from a space, which a
/// rendered string shows as an escape (`\u{2068}`), as the log does:
/// controls other than a line break and a tab, the bidirectional
/// marks, overrides and isolates a translated message's placeholders
/// sit between, zero-width characters, and the no-break spaces numbers
/// are written with.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{0}'..='\u{8}'
        | '\u{b}'..='\u{1f}'
        | '\u{7f}'..='\u{a0}'
        | '\u{ad}'
        | '\u{61c}'
        | '\u{2007}'
        | '\u{200b}'..='\u{200f}'
        | '\u{202a}'..='\u{202f}'
        | '\u{2060}'..='\u{2069}'
        | '\u{feff}')
}

/// A selector's value as a template shows it: its unfilled placeholders.
fn render_template_names(template: &crate::value::Template) -> String {
    let mut names = Vec::new();
    template.list_names(&mut names);
    names
        .iter()
        .map(|name| format!("${name}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::{redact_url, render, text};
    use crate::Value;

    /// Arrays nested `levels` deep around `7`, rendered on a thread with
    /// a worker's stack, where rendering 100,000 overflowed it.
    fn render_nested(levels: usize) -> String {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                let mut value = Value::Int(7);
                for _ in 0..levels {
                    value = Value::array(vec![value]);
                }
                render(&skate_bytecode::Code::default(), &value)
            })
            .expect("a thread")
            .join()
            .expect("rendered")
    }

    /// A log line, an error page or a failed test shows a value's first
    /// 128 levels inside the outermost, and `…` for what's deeper.
    #[test]
    fn a_deep_value_shows_its_first_levels() {
        let around = |levels: usize, inside: &str| {
            format!("{}{inside}{}", "[".repeat(levels), "]".repeat(levels))
        };
        assert_eq!(render_nested(128), around(128, "7"));
        assert_eq!(render_nested(129), around(129, "…"));
        assert_eq!(render_nested(100_000), around(129, "…"));
    }

    /// A message shows at most `MAX_RENDERED` bytes of a value, and `…`
    /// for the rest, so a value holding one part many times over (40
    /// arrays each holding the next twice, 2^40 numbers) is shown in a
    /// moment rather than hours. A value within the limit shows whole.
    #[test]
    fn a_long_value_shows_its_start() {
        use super::MAX_RENDERED;
        let code = skate_bytecode::Code::default();
        let started = std::time::Instant::now();
        let mut value = Value::Int(7);
        for _ in 0..40 {
            value = Value::array(vec![value.clone(), value]);
        }
        let shown = render(&code, &value);
        let took = started.elapsed();
        assert!(shown.starts_with(&format!("{}7, 7], [7, 7]]", "[".repeat(40))));
        assert!(shown.ends_with(", …]"), "{shown}");
        assert!(shown.len() < MAX_RENDERED + 1000, "{}", shown.len());
        // Milliseconds; showing every number took hours.
        assert!(took < std::time::Duration::from_secs(2), "took {took:?}");

        // 1,000 texts of 60 characters, each 64 bytes shown with its
        // quotes and comma: within the limit, then past it.
        let texts = |n: usize| Value::array(vec![Value::str("x".repeat(60)); n]);
        let whole = render(&code, &texts(1000));
        assert!(!whole.contains('…'));
        assert_eq!(whole.len(), 1000 * 64);
        let cut = render(&code, &texts(1100));
        assert!(cut.ends_with(", …]"), "{cut}");
    }

    #[test]
    fn a_secret_is_never_shown() {
        // The renderer behind logs, error pages and test failures, and
        // the fallback a template's text takes for anything unexpected
        // (which is `Debug`).
        let secret = Value::secret(Value::str("sk_live_4f1c"));
        let held = Value::array(vec![Value::str("ada"), secret.clone()]);
        let code = skate_bytecode::Code::default();
        assert_eq!(render(&code, &held), "['ada', [redacted]]");
        let shown = text(&secret, skate_bytecode::Width::S64);
        assert!(!shown.contains("sk_live"), "{shown}");
        assert!(!format!("{held:?}").contains("4f1c"), "{held:?}");
    }

    #[test]
    fn a_password_is_never_shown() {
        assert_eq!(
            redact_url("postgres://ann:s3cret@db.example.com/app?sslmode=require"),
            "postgres://ann:…@db.example.com/app?sslmode=require"
        );
        // An `@` in a password, as a careless URL writes it.
        assert_eq!(
            redact_url("postgres://ann:a@b@db/app"),
            "postgres://ann:…@db/app"
        );
        assert_eq!(redact_url("postgres://ann@db/app"), "postgres://ann@db/app");
        assert_eq!(redact_url("sqlite:app.db"), "sqlite:app.db");
    }
}
