//! Values written the way Skate code would write them, for tests,
//! messages and error keys. A `Map` is the exception: its entries are
//! shown as the `{ key, value }` records a `for` loop gives, since a
//! map with keys that aren't strings has no literal form to show.

use skate_bytecode::{Code, Width};

use crate::value::{Json, Value};

/// A built-in value as a text template shows it: text as itself, `null`
/// as nothing, numbers in their shortest exact form (a `decimal` keeps
/// its places: `1.50`), a query as its parameterised SQL. `w` is a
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

pub fn render(code: &Code, value: &Value) -> String {
    let mut out = String::new();
    write(code, value, &mut out);
    out
}

fn write(code: &Code, value: &Value, out: &mut String) {
    let list = |items: &mut dyn Iterator<Item = &Value>, out: &mut String| {
        for (i, item) in items.enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            write(code, item, out);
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
            list(&mut items.iter(), out);
            out.push(']');
        }
        Value::Record(record) => {
            let layout = &code.layouts[usize::from(record.tag)];
            if layout.named {
                out.push_str(&layout.name);
                out.push(' ');
            }
            if record.fields.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{ ");
            for (i, (field, value)) in layout.fields.iter().zip(&record.fields).enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&code.fields[usize::from(field.0)]);
                out.push_str(": ");
                write(code, value, out);
            }
            out.push_str(" }");
        }
        Value::Map(map) => {
            // Entries in the shape a `for` loop gives them. A map with
            // keys that aren't strings has no literal form, so this is
            // the clearest shape rather than one that could be pasted
            // back: `Map(…)` converts a record.
            out.push_str("Map([");
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str("{ key: ");
                write(code, &k.0, out);
                out.push_str(", value: ");
                write(code, v, out);
                out.push_str(" }");
            }
            out.push_str("])");
        }
        Value::Set(set) => {
            out.push_str("Set([");
            list(&mut set.iter().map(|k| &k.0), out);
            out.push_str("])");
        }
        Value::Closure(closure) => {
            let name = &code.functions[closure.function as usize].name;
            out.push_str(&format!("<function {name}>"));
        }
        Value::Failure(failure) => {
            out.push_str("failure(");
            write(code, &failure.error, out);
            out.push(')');
        }
        Value::Ok(inner) => {
            out.push_str("ok(");
            write(code, inner, out);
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
            json(value, out);
            out.push('>');
        }
        Value::Sql(query) => {
            out.push_str("sql`");
            for piece in &query.pieces {
                match piece {
                    crate::value::SqlPiece::Text(text) => out.push_str(text),
                    crate::value::SqlPiece::Bind(value, _) => {
                        out.push('{');
                        write(code, value, out);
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

/// A `Json` value as compact JSON text.
fn json(value: &Value, out: &mut String) {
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
                json(item, out);
            }
            out.push(']');
        }
        Json::Object(members) => {
            out.push('{');
            for (i, (name, item)) in members.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                string(name, out);
                out.push(':');
                json(item, out);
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

/// A selector's value as a template shows it: its open placeholders.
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
