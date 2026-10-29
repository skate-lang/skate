//! Values written the way Skate code would write them, for tests,
//! messages and error keys.

use skate_bytecode::Code;

use crate::value::Value;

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
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(f) => out.push_str(&format!("{f:?}")),
        Value::Decimal(d) => out.push_str(&d.decimal().to_string()),
        Value::Wide(w) => out.push_str(&w.to_string()),
        Value::Str(s) => {
            out.push('\'');
            out.push_str(&s.replace('\\', "\\\\").replace('\'', "\\'"));
            out.push('\'');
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
            out.push_str("Map([");
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push('[');
                write(code, &k.0, out);
                out.push_str(", ");
                write(code, v, out);
                out.push(']');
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
        Value::Type(_) => out.push_str("<type>"),
    }
}
