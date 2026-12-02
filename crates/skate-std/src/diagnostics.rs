//! `@skate.diagnostics`: where a function was called from, and
//! `refuse`, which stops the program with diagnostics a library built,
//! said as the checker's are. Its codes are prefixed here with who
//! refused: a package's name, `app` for the app's own code, nothing for
//! the standard library's, whose codes are Skate's own.

use skate_bytecode::Origin;
use skate_vm::{Args, Location, Trap, TrapDiagnostic, Value, Vm};

use crate::{Natives, panic};

pub(crate) const NATIVES: Natives = &[
    ("@skate.diagnostics.SourceLocation.readCaller", read_caller),
    ("@skate.diagnostics.refuse", refuse),
];

/// `SourceLocation.readCaller()`: where the function that calls it was
/// called from, a frame above the native's own caller.
fn read_caller(vm: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
    let Some(at) = vm.find_outer_caller() else {
        return Err(panic(
            "`SourceLocation.readCaller()` has no caller to read here: the function that calls it was called by Skate itself (a top-level constant, `main` or a test), not from a line of the program; call it in a function the program calls, such as a library's own `add`",
        ));
    };
    Ok(vm.std_record(
        "SourceLocation",
        &[
            ("file", Value::str(at.file)),
            ("line", Value::Int(i64::from(at.line))),
            ("column", Value::Int(i64::from(at.column))),
        ],
    ))
}

/// `refuse(diagnostics)`: a panic carrying them, each code prefixed
/// with who refused. A malformed call is a plain panic, a bug in the
/// code that made it.
fn refuse(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let given = items(vm.arg(args, 0));
    if given.is_empty() {
        return Err(panic(
            "`refuse` was given no diagnostics: call it when a check found some, as `refuse(found) if (found.length > 0);`",
        ));
    }
    let origin = vm.find_caller_origin();
    let mut found = Vec::with_capacity(given.len());
    for diagnostic in &given {
        found.push(read_diagnostic(vm, diagnostic, &origin)?);
    }
    let message = match &found[..] {
        [one] => one.message.clone(),
        [first, ..] => format!(
            "{} problems refuse the program, the first: {}",
            found.len(),
            first.message
        ),
        [] => unreachable!("an empty array was refused above"),
    };
    Err(Trap::refusing(message, found))
}

/// One `Diagnostic` record as a trap carries it, checked and cleaned.
fn read_diagnostic(
    vm: &Vm<'_>,
    diagnostic: &Value,
    origin: &Origin,
) -> Result<TrapDiagnostic, Trap> {
    let text = |name: &str| vm.field(diagnostic, name).as_str().to_string();
    let code = prefix(origin, &text("code"))?;
    let message = clean(&text("message"), true);
    if message.trim().is_empty() {
        return Err(panic(format!(
            "the diagnostic `{code}` has an empty `message`: say in one line what is wrong"
        )));
    }
    let help = clean(&text("help"), false);
    if help.trim().is_empty() {
        return Err(panic(format!(
            "the diagnostic `{code}` has an empty `help`: say what to do next, with the reader's own names"
        )));
    }
    let mut built = TrapDiagnostic::error(code.clone(), message);
    let (at, label) = read_label(vm, &vm.field(diagnostic, "primary"), &code)?;
    built = built.primary(at, label);
    for related in items(&vm.field(diagnostic, "related")) {
        let (at, label) = read_label(vm, &related, &code)?;
        built = built.secondary(at, label);
    }
    for note in items(&vm.field(diagnostic, "notes")) {
        built = built.note(clean(note.as_str(), false));
    }
    Ok(built.help(help))
}

/// A `Label`'s location and its text, which must say something.
fn read_label(vm: &Vm<'_>, label: &Value, code: &str) -> Result<(Location, String), Trap> {
    let message = clean(vm.field(label, "message").as_str(), true);
    if message.trim().is_empty() {
        return Err(panic(format!(
            "a label of the diagnostic `{code}` has an empty `message`: say in a few words what is at that line"
        )));
    }
    let location = vm.field(label, "location");
    let number = |name: &str| match vm.field(&location, name) {
        Value::Int(n) => u32::try_from(n).unwrap_or(0),
        _ => 0,
    };
    let at = Location {
        file: clean(vm.field(&location, "file").as_str(), true),
        line: number("line"),
        column: number("column"),
        function: String::new(),
    };
    Ok((at, message))
}

/// The code as shown: a package's name or `app`, a `/`, then the local
/// name the author wrote, which must be a name in lowerCamelCase. The
/// standard library's are Skate's own codes, unprefixed.
fn prefix(origin: &Origin, code: &str) -> Result<String, Trap> {
    if let Origin::Std = origin {
        return if is_catalogue_code(code) {
            Ok(code.to_string())
        } else {
            Err(panic(format!(
                "the standard library refused with `{}`, which isn't one of Skate's codes (a bug in the standard library)",
                clean(code, true)
            )))
        };
    }
    if !is_local_code(code) {
        return Err(panic(format!(
            "`{}` can't be a diagnostic's code: write a name that starts with a lower-case letter and has only letters and digits, such as `duplicateRoute`; Skate puts your package's name, or `app`, in front of it",
            clean(code, true)
        )));
    }
    Ok(match origin {
        Origin::Package(name) => format!("{name}/{code}"),
        _ => format!("app/{code}"),
    })
}

/// A code a library writes: `duplicateRoute`.
fn is_local_code(code: &str) -> bool {
    let mut chars = code.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_alphanumeric())
        && code.len() <= 64
}

/// One of Skate's own codes: `E0692`.
fn is_catalogue_code(code: &str) -> bool {
    code.len() == 5 && code.starts_with('E') && code[1..].chars().all(|c| c.is_ascii_digit())
}

/// `text` with every control character escaped, so a message can't move
/// the cursor or print a headline of its own; a line break or tab is a
/// space in text shown on one line, and kept in a note or help.
fn clean(text: &str, one_line: bool) -> String {
    let mut cleaned = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' | '\t' if !one_line => cleaned.push(c),
            '\n' | '\r' | '\t' => cleaned.push(' '),
            c if c.is_control() => cleaned.push_str(&c.escape_unicode().to_string()),
            c => cleaned.push(c),
        }
    }
    cleaned
}

fn items(value: &Value) -> Vec<Value> {
    match value {
        Value::Array(items) => items.iter().cloned().collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_code_is_a_lower_camel_case_name() {
        assert!(is_local_code("duplicateRoute"));
        assert!(is_local_code("route2"));
        assert!(!is_local_code("DuplicateRoute"));
        assert!(!is_local_code("E0304"));
        assert!(!is_local_code("duplicate_route"));
        assert!(!is_local_code("duplicate-route"));
        assert!(!is_local_code("@acme.table/duplicateRoute"));
        assert!(!is_local_code(""));
    }

    #[test]
    fn cleaning_escapes_what_would_move_the_cursor() {
        assert_eq!(
            clean("one\ntwo\u{1b}[2J\tthree\r", true),
            "one two\\u{1b}[2J three "
        );
        assert_eq!(clean("one\n\ttwo\u{7}", false), "one\n\ttwo\\u{7}");
    }
}
