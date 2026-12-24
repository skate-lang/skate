//! The type checker's diagnostics, one builder per code: each says what's
//! wrong, where, why, and how to fix it.

use std::ops::Range;

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId};

use crate::collect::span;

/// "a" or "an" before a type name.
pub(crate) fn article(name: &str) -> &'static str {
    match name.chars().next().map(|c| c.to_ascii_lowercase()) {
        // `u` usually sounds like "you": a `User`, a `Url`.
        Some('a' | 'e' | 'i' | 'o') => "an",
        _ => "a",
    }
}

/// "a `string`" for a plain type name, "a value of `'a' | 'b'`" for
/// anything an article reads badly before.
pub(crate) fn a_value(ty: &str) -> String {
    let plain = ty.chars().next().is_some_and(char::is_alphabetic) && !ty.contains(" | ");
    if plain {
        format!("{} `{ty}`", article(ty))
    } else {
        format!("a value of `{ty}`")
    }
}

/// Where an expected type comes from, for E0304.
pub(crate) struct Expectation {
    /// A label where the type is written.
    pub origin: Option<(FileId, Range<usize>, String)>,
    /// How the fix gives a value: "return", "pass" or "make this".
    pub verb: &'static str,
    /// What else could change: "the return type".
    pub change: Option<String>,
    /// The type of the parameter after an argument's, when the call
    /// leaves it out: a fix may fill it in.
    pub next: Option<String>,
    /// The function the value is an argument to, by name: `decompress`
    /// reads a format where `compress` writes one, so a foreign one gets
    /// a different note.
    pub called: Option<String>,
    /// A `mutable` whose type came from its first value, and a wider
    /// type it could be given instead: where its name ends, the name,
    /// and the type (`string` for an `Ordering`).
    pub annotate: Option<(FileId, usize, String, String)>,
}

impl Default for Expectation {
    fn default() -> Expectation {
        Expectation {
            origin: None,
            verb: "make this",
            change: None,
            next: None,
            called: None,
            annotate: None,
        }
    }
}

/// What E0304 can say from the shapes of the two types; `text` is the
/// value as written, for the fix.
pub(crate) enum Shape {
    /// One value where a list of them is expected.
    ToList {
        text: String,
    },
    /// A list where one of its items is expected; `joins` when it's text
    /// where text is expected.
    FromList {
        text: String,
        joins: bool,
    },
    /// A parent type where one of its children is expected.
    ParentForChild {
        text: String,
    },
    /// The same generic type with other arguments: `Request<{ id:
    /// integer }>` where `Request` is expected. `generic` is the type
    /// with its variable spelled out, `Request<$Params>`, and `parent`
    /// a type it extends that every instance fits (`Message`), if any.
    OtherArguments {
        generic: String,
        parent: Option<String>,
    },
    /// Two named types with nothing between them; `buildable` when the
    /// expected one can be built from a record.
    SeparateTypes {
        buildable: bool,
        /// The standard library's function that makes the expected type,
        /// when it has one: `EventStreamHandler.create`.
        made_by: Option<String>,
    },
    /// A record with a field that would fit: `user.name`.
    FieldOf {
        fields: Vec<String>,
    },
    /// A value still being built where what it builds is expected, its
    /// `finish()` the step between: a `Routes` (`building`) where a
    /// `Router` (`made`) is.
    Unfinished {
        text: String,
        building: String,
        made: String,
    },
    /// An opaque type where another is expected (`found`), or the other
    /// way round. `held` is what it holds, when the message is in the
    /// type's own file and the opaque type is the one found: there it
    /// can be used as that, and that doesn't fit either.
    Opaque {
        name: String,
        found: bool,
        held: Option<String>,
    },
    /// A type variable is expected, and this value isn't sure to be one.
    TypeVariable {
        bound: Option<String>,
    },
    /// `null`, or `T | null` where a `T` is expected; `widen` is the
    /// return type to let `null` through, when that's where the
    /// expectation comes from.
    Nullable {
        text: String,
        only_null: bool,
        widen: Option<(FileId, Range<usize>)>,
        /// For a value a test can't narrow (a `mutable`, a field, a
        /// call): the name to give it and the type it has once tested.
        binding: Option<(String, String)>,
    },
    /// A `Result<T, E>` where a `T` is expected.
    Result {
        text: String,
    },
    /// A `string` where some literals are expected; `literal` when it's
    /// written as one (`'robots'`), which is then what it's called.
    Literals {
        text: String,
        cases: Vec<String>,
        literal: bool,
    },
    /// A number literal where only string literals are expected, as a
    /// compression level written the way other libraries take it.
    NumberForLiterals {
        text: String,
        cases: Vec<String>,
    },
    /// A function that takes more parameters than are passed.
    Params {
        found: usize,
        expected: usize,
        /// Every parameter past those passed has a default.
        defaulted: bool,
    },
    /// A function that takes fewer parameters than are passed, one of
    /// which (`takes`) isn't the type's at its place (`given`).
    ParamsInOrder {
        found: usize,
        expected: usize,
        takes: String,
        given: String,
    },
    /// A `string` where a number is expected: `integer.parse` or
    /// `decimal.parse`.
    ToNumber {
        text: String,
        method: &'static str,
    },
    /// A number where a `string` is expected; `literal` when it's
    /// written as a number literal.
    ToText {
        text: String,
        literal: bool,
    },
    /// An `Html` or `Xml` (`label` names it) where a `string` is
    /// expected: a text template shows its markup.
    MarkupToText {
        text: String,
        label: &'static str,
    },
    /// A `string` where an `Html` or `Xml` is expected; `literal` when
    /// it's written as a string literal; `label` is the template's label,
    /// `html` or `xml`.
    TextToMarkup {
        text: String,
        literal: bool,
        label: &'static str,
    },
    /// A number where an `Ordering` is expected (JavaScript's `a - b`
    /// comparisons): `fix` replaces `x - y` with `x.compare(y)`.
    Ordering {
        fix: Option<String>,
    },
    Other,
}

/// E0304: a value of the wrong type.
pub(crate) fn mismatch(
    file: FileId,
    at: Range<usize>,
    expected: &str,
    found: &str,
    because: Option<String>,
    expectation: &Expectation,
    shape: Shape,
) -> Diagnostic {
    let diagnostic = mismatch_by_shape(file, at, expected, found, because, expectation, shape);
    // Assigning to a `mutable` that took its first value's type: an
    // annotation gives it a wider one.
    match &expectation.annotate {
        Some((name_file, end, name, wider)) => diagnostic.suggest(
            format!("or give `{name}` the type `{wider}` where it's declared, so it can hold any `{wider}`"),
            [Edit::insert(
                span(*name_file, *end..*end),
                format!(": {wider}"),
            )],
            Applicability::NeedsReview,
        ),
        None => diagnostic,
    }
}

fn mismatch_by_shape(
    file: FileId,
    at: Range<usize>,
    expected: &str,
    found: &str,
    because: Option<String>,
    expectation: &Expectation,
    shape: Shape,
) -> Diagnostic {
    // A literal is named as written: "found `string`" for `'robots'`
    // reads as though any text would fail, when it's this value that
    // isn't one of the few allowed.
    let mut diagnostic = match &shape {
        Shape::Literals {
            text,
            literal: true,
            ..
        } if text.chars().count() <= 40 => {
            Diagnostic::error("E0304", format!("expected `{expected}`, found `{text}`")).primary(
                span(file, at.clone()),
                format!("`{text}` isn't one of `{expected}`'s values"),
            )
        }
        _ => Diagnostic::error("E0304", format!("expected `{expected}`, found `{found}`"))
            .primary(span(file, at.clone()), format!("this is `{found}`")),
    };
    if let Some((origin_file, origin, label)) = &expectation.origin {
        diagnostic = diagnostic.secondary(span(*origin_file, origin.clone()), label.clone());
    }
    // "It has no field `name`" says less than the parent and child do.
    if let (Some(because), false) = (because, matches!(shape, Shape::ParentForChild { .. })) {
        diagnostic = diagnostic.note(because);
    }
    let verb = expectation.verb;
    let wanted = a_value(expected);
    // "make this a `string`", "return a `string` here".
    let give = if verb == "make this" {
        format!("{verb} {wanted}")
    } else {
        format!("{verb} {wanted} here")
    };
    let default = match &expectation.change {
        Some(change) => format!("{give}, or change {change} to `{found}`"),
        None => give.clone(),
    };
    let implicit = "Skate never converts values implicitly: a value is used where its type fits.";
    match shape {
        Shape::Nullable {
            text,
            only_null,
            widen,
            binding,
        } => {
            diagnostic = match (only_null, binding) {
                (true, _) => diagnostic.help(give),
                (false, None) => diagnostic.help(format!(
                    "handle `null` first: `{text} ?? …`, or test it: `if ({text} != null) {{ … }}`"
                )),
                (false, Some((name, present))) => diagnostic.help(format!(
                    "handle `null` first: `{text} ?? …`, or test it and name the value: `if ({text} is {name}: {present}) {{ … }}`"
                )),
            };
            if let Some((widen_file, widen)) = widen {
                diagnostic = diagnostic.suggest(
                    format!("or let the function return `null`: `: {expected} | null`"),
                    [Edit::replace(
                        span(widen_file, widen),
                        format!("{expected} | null"),
                    )],
                    Applicability::NeedsReview,
                );
            }
            diagnostic
        }
        Shape::Result { text } => diagnostic
            .note("A function that can fail returns a `Result`, which holds the value only if the function succeeded.")
            .help(format!(
                "take the value with `try {text}`, or say what to do on a failure: `{text} ?? return …`"
            )),
        // A literal that isn't one of the values: a misspelling, almost
        // always, so the values and the nearest of them are the fix.
        Shape::Literals {
            text,
            cases,
            literal: true,
        } if text.len() >= 2 && text.starts_with('\'') && text.ends_with('\'') =>
        {
            let written = &text[1..text.len() - 1];
            let listed = cases
                .iter()
                .map(|c| format!("`{c}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let diagnostic =
                diagnostic.note(format!("`{expected}` can only be one of {listed}."));
            // Not a misspelling but another library's value.
            if let Some(foreign) =
                crate::builtins::foreign_literal(expected, written, expectation.called.as_deref())
            {
                return foreign_literal(diagnostic, foreign, expectation, file, at);
            }
            let near = cases.iter().find(|case| {
                let value = case.trim_matches('\'');
                crate::collect::close_enough(written, value)
                    || (!written.is_empty() && value.starts_with(written))
            });
            match near {
                Some(near) => diagnostic.suggest(
                    format!("did you mean `{near}`?"),
                    [Edit::replace(span(file, at.clone()), near.clone())],
                    Applicability::NeedsReview,
                ),
                None => diagnostic.help(format!("write one of {listed}")),
            }
        }
        Shape::NumberForLiterals { text, cases } => {
            let listed = cases
                .iter()
                .map(|c| format!("`{c}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let diagnostic =
                diagnostic.note(format!("`{expected}` can only be one of {listed}."));
            match crate::builtins::foreign_literal(expected, &text, expectation.called.as_deref()) {
                Some(foreign) => foreign_literal(diagnostic, foreign, expectation, file, at),
                None => diagnostic.help(format!("write one of {listed}")),
            }
        }
        Shape::Literals { text, cases, .. } => {
            let arms: Vec<String> = cases.iter().map(|c| format!("{c} => …")).collect();
            diagnostic.help(format!(
                "`{found}` can be any text; check it with `match ({text}) {{ {}, else => … }}`",
                arms.join(", ")
            ))
        }
        Shape::Params {
            found: have,
            expected: wanted_count,
            defaulted,
        } => diagnostic
            .note(format!(
                "It takes {have} parameter{} where {} passed: a function may leave off the last parameters, but not take more{}.",
                if have == 1 { "" } else { "s" },
                match wanted_count {
                    0 => "none is".to_string(),
                    1 => "only 1 is".to_string(),
                    n => format!("only {n} are"),
                },
                if defaulted {
                    ", even with a default, which only a call by its name fills"
                } else {
                    ""
                }
            ))
            .help(default),
        Shape::ParamsInOrder {
            found: have,
            expected: wanted_count,
            takes,
            given,
        } => diagnostic
            .note(format!(
                "It takes {have} of the {wanted_count} parameters it's passed. A function may leave off the last parameters, but they come in order, and its `{takes}` is where `{given}` is passed."
            ))
            .help(default),
        Shape::ToNumber { text, method } => diagnostic.note(implicit).help(format!(
            "convert it: `{method}({text})`, which returns a `Result`, since the text may not be a number"
        )),
        Shape::ToText { text, literal } => diagnostic.note(implicit).help(if literal {
            format!("write it as text: `'{text}'`")
        } else {
            format!("put it in a template: `` `{{{text}}}` ``")
        }),
        Shape::MarkupToText { text, label } => {
            let ty = markup_type(label);
            diagnostic
                .note(format!(
                    "`{ty}` is markup, not a `string`. A text template shows the markup as text."
                ))
                .help(format!(
                    "show its markup as text in a template: `` `{{{text}}}` ``"
                ))
        }
        Shape::TextToMarkup {
            text,
            literal,
            label,
        } => {
            let language = if label == "xml" { "XML" } else { "HTML" };
            let diagnostic = diagnostic.note(format!(
                "A `string` is never markup, so text can't become {language} by accident. An `{label}` template escapes it.",
            ));
            // A literal's text as an `html` template, when nothing in it
            // means something else there.
            let written = text
                .strip_prefix('\'')
                .and_then(|t| t.strip_suffix('\''))
                .filter(|t| literal && !t.contains(['\\', '{', '`', '\'']));
            match written {
                Some(markup) => {
                    diagnostic.help(format!("write it as markup: `` {label}`{markup}` ``"))
                }
                None => diagnostic.help(format!(
                    "put it in an `{label}` template, where it's escaped: `` {label}`{{{text}}}` ``"
                )),
            }
        }
        Shape::Ordering { fix } => {
            let diagnostic = diagnostic.note(
                "A comparison returns `'less'`, `'equal'`, or `'greater'` (an `Ordering`), not a negative or positive number as in JavaScript.",
            );
            match fix {
                Some(fix) => diagnostic.suggest(
                    "compare them with `compare`",
                    [Edit::replace(span(file, at.clone()), fix)],
                    Applicability::NeedsReview,
                ),
                None => diagnostic.help("compare numbers or strings with `compare`: `a.price.compare(b.price)`"),
            }
        }
        Shape::TypeVariable { bound } => {
            let mut diagnostic = diagnostic.note(format!(
                "`{expected}` isn't one fixed type. It stands for the caller's type, which can be different in each call. So the only value that is sure to be a `{expected}` is one that was passed in as a `{expected}`, or a copy of it."
            ));
            if found.starts_with('{') {
                diagnostic = diagnostic.note(format!(
                    "A record built here, even with a spread, has only the fields written in it. If the caller's type has more, those would be lost, so it isn't a `{expected}`."
                ));
            }
            diagnostic = diagnostic.help(if verb == "return" {
                format!(
                    "return the value you were given, or a changed copy of it, which keeps its whole type: `mutable copy = original; copy.field = …; return copy;`, where `original` is your `{expected}` parameter"
                )
            } else {
                format!("use a value that's already a `{expected}`, such as a parameter declared with that type")
            });
            match (bound, &expectation.change) {
                (Some(bound), Some(change)) => diagnostic.help(format!(
                    "or, if callers don't need their own type back, change {change} to `{bound}`"
                )),
                (None, Some(change)) => diagnostic.help(format!("or change {change}")),
                _ => diagnostic,
            }
        }
        Shape::ToList { text } => {
            let or_change = expectation.change.as_ref().map(|change| format!("or change {change} to `{found}`"));
            let diagnostic = diagnostic
                .note(format!("A `{expected}` is a list, and this is one `{found}`."))
                .help(format!("put it in a list: `[{text}]`"));
            match or_change {
                Some(or_change) => diagnostic.help(or_change),
                None => diagnostic,
            }
        }
        Shape::FromList { text, joins } => {
            let or_change = expectation.change.as_ref().map(|change| format!("or change {change} to `{found}`"));
            let diagnostic = diagnostic
                .note(format!("This is a whole list, and one `{expected}` is expected."))
                .help(if joins {
                    format!("join it into one piece of text: `{text}.join(', ')`")
                } else {
                    format!("take one item, and say what to use if it isn't there: `{text}[0] ?? …`")
                });
            match or_change {
                Some(or_change) => diagnostic.help(or_change),
                None => diagnostic,
            }
        }
        Shape::ParentForChild { text } => {
            // The type's name with its first letter lowercase, as a
            // binding; in a script without case that's the type's own
            // name, so a plain word stands in.
            let mut letters = expected.chars();
            let name: String = letters
                .next()
                .map(|first| first.to_lowercase().chain(letters).collect())
                .unwrap_or_default();
            let name = if name == expected { "value".to_string() } else { name };
            let diagnostic = diagnostic
                .note(format!(
                    "Every `{expected}` is {}, but not every `{found}` is {}.",
                    a_value(found),
                    a_value(expected)
                ))
                .help(format!(
                    "test which it is first: `if ({text} is {name}: {expected}) {{ … }}` gives you {} inside the block",
                    a_value(expected)
                ));
            match &expectation.change {
                Some(change) => diagnostic.help(format!("or change {change} to `{found}`")),
                None => diagnostic,
            }
        }
        Shape::OtherArguments { generic, parent } => {
            let diagnostic = diagnostic.note(format!(
                "`{found}` and `{expected}` are both `{generic}`, but with different type arguments, so you can't use one in place of the other."
            ));
            let diagnostic = match &expectation.change {
                Some(change) => diagnostic.help(format!(
                    "make {change} generic, `{generic}`, to take any of them"
                )),
                None => diagnostic,
            };
            match parent {
                Some(parent) => diagnostic.help(format!(
                    "or, if it needs only what a `{parent}` has, take a `{parent}`: every `{generic}` is one"
                )),
                None => diagnostic,
            }
        }
        Shape::SeparateTypes { buildable, made_by } => {
            let diagnostic = diagnostic.note(format!(
                "`{found}` and `{expected}` are separate types, even if their fields match: a named type says what a value is, not only what it holds."
            ));
            if let Some(made_by) = made_by {
                diagnostic.help(format!("make one with `{made_by}(…)`"))
            } else if buildable {
                diagnostic
                    .help(format!("{give}, built with `{expected}({{ … }})`"))
                    .help(format!(
                        "or, if every `{found}` is also {}, declare that: `type {found} extends {expected} = {{ … }};`",
                        a_value(expected)
                    ))
            } else {
                diagnostic.help(default)
            }
        }
        Shape::FieldOf { fields } => {
            let listed = fields
                .iter()
                .map(|field| format!("`{field}`"))
                .collect::<Vec<_>>()
                .join(" or ");
            diagnostic
                .note(format!("`{found}` is a whole record, and {} is expected.", a_value(expected)))
                .help(format!("if you meant one of its fields, read it: {listed}"))
        }
        Shape::Unfinished {
            text,
            building,
            made,
        } => diagnostic
            .note(format!(
                "A `{building}` is still being built. When it's complete, `finish()` makes the `{made}` from it."
            ))
            .suggest(
                if text.contains('\n') || text.len() > 40 {
                    "finish it: add `.finish()` after it".to_string()
                } else {
                    format!("finish it: `{text}.finish()`")
                },
                [Edit::insert(span(file, at.end..at.end), ".finish()")],
                Applicability::NeedsReview,
            ),
        Shape::Opaque {
            found: true,
            held: Some(held),
            ..
        } => diagnostic
            .note(format!(
                "In this file {} can be used as the `{held}` it holds, and {} isn't {} either.",
                a_value(found),
                a_value(&held),
                a_value(expected)
            ))
            .help(format!("change what's expected to `{held}`")),
        Shape::Opaque { name, found: true, .. } => diagnostic
            .note(format!(
                "`{name}` is an opaque type: it hides the type of the value it holds. So that type can change without affecting other files."
            ))
            .help(format!("use one of `{name}`'s own functions to get what you need, or change what's expected to `{found}`")),
        Shape::Opaque { name, found: false, .. } => diagnostic
            .note(format!(
                "`{name}` is an opaque type: only the file that declares it can make one directly. So every `{name}` comes from that file's own code."
            ))
            .help(format!("make one with `{name}`'s own functions, such as `{name}.parse(…)` if it has one; in its own file, `{name}(value)` works")),
        Shape::Other => diagnostic.note(implicit).help(default),
    }
}

/// E0304's note for another library's literal, and the value that does
/// the same job in Skate when there's one.
fn foreign_literal(
    diagnostic: Diagnostic,
    foreign: crate::builtins::ForeignLiteral,
    expectation: &Expectation,
    file: FileId,
    at: Range<usize>,
) -> Diagnostic {
    let diagnostic = diagnostic.note(foreign.note);
    // `'zstd', 'fastest'` for `'lz4'`, when the call has no level.
    let replacement = foreign.replacement.map(|replacement| match foreign.then {
        Some((next, value)) if expectation.next.as_deref() == Some(next) => {
            format!("{replacement}, {value}")
        }
        _ => replacement.to_string(),
    });
    match replacement {
        Some(replacement) => diagnostic.suggest(
            format!("write `{replacement}`"),
            [Edit::replace(span(file, at), replacement)],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help(foreign.help),
    }
}

/// E0304 with the numeric hint: two number types never mix.
pub(crate) fn number_mismatch(
    file: FileId,
    at: Range<usize>,
    expected: &str,
    found: &str,
) -> Diagnostic {
    Diagnostic::error("E0304", format!("expected `{expected}`, found `{found}`"))
        .primary(span(file, at), format!("this is `{found}`"))
        .note(
            "Number types never convert implicitly, so nothing is rounded or overflows unnoticed.",
        )
        .help(format!(
            "convert it explicitly: `{expected}(…)` (narrowing conversions return a `Result`)"
        ))
}

/// E0305: an object literal without some of its type's fields. `subject`
/// is the type's name, or the function given a record of no named type.
pub(crate) fn missing_fields(
    file: FileId,
    at: Range<usize>,
    subject: &str,
    missing: &[(String, String)],
    defaulted: &[String],
    insert_at: usize,
    leading_comma: bool,
) -> Diagnostic {
    let names: Vec<String> = missing.iter().map(|(n, _)| format!("`{n}`")).collect();
    let (what, verb) = if missing.len() == 1 {
        (format!("field {}", names[0]), "is")
    } else {
        (format!("fields {}", names.join(", ")), "are")
    };
    let text: Vec<String> = missing
        .iter()
        .map(|(name, ty)| {
            if ty.ends_with("| null") || ty == "null" {
                format!("{name}: null")
            } else {
                format!("{name}: …")
            }
        })
        .collect();
    let mut insertion = text.join(", ");
    if leading_comma {
        insertion = format!(", {insertion}");
    } else {
        insertion = format!(" {insertion} ");
    }
    Diagnostic::error("E0305", format!("`{subject}` needs the {what}"))
        .primary(span(file, at), format!("the {what} {verb} missing"))
        .note(missing_fields_note(defaulted))
        .suggest(
            format!("add the {what}"),
            [Edit::insert(span(file, insert_at..insert_at), insertion)],
            Applicability::NeedsReview,
        )
}

/// Why E0305 asks for a field: only a default lets one be left out.
fn missing_fields_note(defaulted: &[String]) -> String {
    let rule = "Write every field, even one that can be `null`, unless its type gives it a default. A missing field is more often a mistake than a choice.";
    let names: Vec<String> = defaulted.iter().map(|n| format!("`{n}`")).collect();
    match names.as_slice() {
        [] => rule.to_string(),
        [one] => format!("{rule} {one} has a default here, so it may be left out."),
        [init @ .., last] => format!(
            "{rule} {} and {last} have defaults here, so they may be left out.",
            init.join(", ")
        ),
    }
}

/// E0306: an object literal field the type doesn't have.
pub(crate) fn unknown_field(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    field: &str,
    similar: Option<&str>,
    known: &[String],
) -> Diagnostic {
    let mut diagnostic =
        Diagnostic::error("E0306", format!("`{type_name}` has no field `{field}`"))
            .primary(span(file, at.clone()), "not a field of this type");
    diagnostic = diagnostic.note(if known.is_empty() {
        format!("`{type_name}` has no fields.")
    } else {
        format!(
            "Its fields are {}.",
            known
                .iter()
                .map(|k| format!("`{k}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    });
    // A quoted key is text, compared as written: one that differs from
    // a field only in how its letters are composed, or only in letters
    // that look alike, says so.
    let composed = skate_syntax::names::normalized(field);
    if composed != field && known.iter().any(|k| *k == composed) {
        let split = skate_syntax::names::decomposed_letters(field);
        let label = split
            .iter()
            .map(|(letter, parts)| {
                let points: Vec<String> = parts
                    .chars()
                    .map(|c| format!("U+{:04X}", c as u32))
                    .collect();
                let first = parts.chars().next().unwrap_or(*letter);
                format!(
                    "`{letter}` as `{first}` plus a separate mark ({})",
                    points.join(" ")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let letters: Vec<String> = split
            .iter()
            .map(|(letter, _)| format!("`{letter}` (U+{:04X})", *letter as u32))
            .collect();
        return Diagnostic::error("E0306", format!("`{type_name}` has no field `{field}`"))
            .primary(span(file, at.clone()), format!("this key spells {label}"))
            .note(format!(
                "`{type_name}` has a field `{composed}` spelled with the single character {}. A quoted key is text, and Skate compares text character by character.",
                letters.join(", ")
            ))
            .suggest(
                format!("drop the quotes, so the key is a name: `{composed}`"),
                [Edit::replace(span(file, at), composed.as_ref())],
                Applicability::NeedsReview,
            );
    }
    if let Some(other) = crate::lookalikes::lookalike(field, known.iter().map(String::as_str)) {
        return diagnostic
            .note(format!(
                "`{type_name}` has a field `{other}`, which looks the same: {}.",
                crate::lookalikes::what_differs(field, other)
            ))
            .suggest(
                format!("write the field's own spelling: `{other}`"),
                [Edit::replace(span(file, at), other)],
                Applicability::NeedsReview,
            );
    }
    match similar {
        Some(similar) => diagnostic.suggest(
            format!("did you mean `{similar}`?"),
            [Edit::replace(span(file, at), similar)],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help("remove the field, or add it to the type's declaration"),
    }
}

/// E0306 for a getter given at construction: it's computed, not stored.
pub(crate) fn getter_given(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    name: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0306",
        format!("`{name}` is computed by `{type_name}`'s getter, so you can't give it a value"),
    )
    .primary(span(file, at), "a getter, not a field")
    .note(format!(
        "A getter's value is never stored: reading `value.{name}` computes it from the fields given here."
    ))
    .help("remove it, and give the fields it's computed from")
}

/// E0342: a spread of a subtype into a record that has fewer fields.
pub(crate) fn spread_drops_fields(
    file: FileId,
    at: Range<usize>,
    name: &str,
    found: &str,
    into: &str,
    dropped: &[String],
) -> Diagnostic {
    let names: Vec<String> = dropped.iter().map(|d| format!("`{d}`")).collect();
    let (what, verb) = if dropped.len() == 1 {
        (format!("field {}", names[0]), "it")
    } else {
        (format!("fields {}", names.join(", ")), "them")
    };
    let kept = format!("{}, ", dropped.join(", "));
    Diagnostic::error(
        "E0342",
        format!(
            "spreading {} `{found}` into {} `{into}` would drop the {what}",
            article(found),
            article(into)
        ),
    )
        .primary(span(file, at), format!("`{found}` has more fields than `{into}`"))
        .note(format!(
            "`{name}` is {} `{found}` here. A `{into}` built from it keeps only `{into}`'s fields, so {verb} would be lost silently.",
            article(found),
        ))
        .help(format!(
            "drop {verb} on purpose: `constant {{ {kept}...plain{into} }} = {name};` and spread `plain{into}`"
        ))
        .help(format!(
            "or keep every field: copy it and set the one that changes (`mutable updated = {name}; updated.… = …;`), which keeps `{name}` {} `{found}`. If a function takes a `$Value extends {into}` and returns a `$Value`, its callers see that too",
            article(found),
        ))
}

/// E0343: a spread whose field can't be the record's.
pub(crate) fn spread_field_type(
    file: FileId,
    at: Range<usize>,
    field: &str,
    found: &str,
    expected: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0343",
        format!("this spread's `{field}` is `{found}`, where `{expected}` is expected"),
    )
    .primary(span(file, at), format!("`{field}` is `{found}` here"))
    .note("A spread copies the value's fields into the record, so each one needs the type that the record's field has.")
    .help(format!(
        "write `{field}` out with a value of `{expected}`, after the spread: `{{ ..., {field}: … }}`"
    ))
}

/// E0344: a spread of a value with no fields or items to copy.
pub(crate) fn spread_not_spreadable(
    file: FileId,
    at: Range<usize>,
    found: &str,
    in_record: bool,
) -> Diagnostic {
    let (what, parts) = if in_record {
        ("fields", "record")
    } else {
        ("items", "array")
    };
    Diagnostic::error("E0344", format!("`{found}` has no {what} to spread"))
        .primary(span(file, at), format!("this is `{found}`"))
        .note(format!(
            "`...` copies another {parts}'s {what} into this one, so the value after it has to be {} {parts}.",
            article(parts)
        ))
        .help(format!("spread {} {parts}, or write the {what} out", article(parts)))
}

/// E0345: an array of unknown length destructured by position.
pub(crate) fn array_destructured(
    file: FileId,
    at: Range<usize>,
    found: &str,
    names: &[String],
    value: Option<&str>,
    rest: Option<&str>,
) -> Diagnostic {
    let arm: String = names
        .iter()
        .map(|name| format!("{name}, "))
        .collect::<Vec<_>>()
        .join("");
    let scrutinee = value.unwrap_or("items");
    let rest = rest.unwrap_or("rest");
    Diagnostic::error(
        "E0345",
        format!("the length of {} isn't known until the program runs, so it can't be destructured by position", a_value(found)),
    )
    .primary(span(file, at), format!("this expects {} items", names.len()))
    .note("An array can hold any number of items. If it had fewer than the pattern expects, some of the names would have no value. A `match` arm tests the length first, and a record names its parts.")
    .help(format!(
        "test its shape in a `match`, which handles every length: `match ({scrutinee}) {{ [{arm}...{rest}] => …, else => … }}`"
    ))
}

/// E0345 in a `for` header over an array, `for (constant [i, x] in
/// lines)`: the index and the item, as Go and Python write them, come
/// from `enumerate()`. `items` is where the array is written, then the
/// call of `enumerate()` on it, and whether its items are arrays
/// themselves, when the pattern was more likely meant to take each one
/// apart.
pub(crate) fn array_destructured_in_loop(
    file: FileId,
    at: Range<usize>,
    found: &str,
    names: &[String],
    rest: bool,
    (items_at, enumerated, nested): (Range<usize>, &str, bool),
) -> Diagnostic {
    let items = enumerated.trim_end_matches(".enumerate()");
    if nested || rest || names.len() != 2 {
        let arm: String = names.iter().map(|name| format!("{name}, ")).collect();
        return Diagnostic::error(
            "E0345",
            format!("the length of {} isn't known until the program runs, so a `for` can't destructure it by position", a_value(found)),
        )
        .primary(span(file, at), format!("this expects {} items", names.len()))
        .note("An array can hold any number of items. If it had fewer than the pattern expects, some of the names would have no value. A `match` arm tests the length first.")
        .help(format!(
            "bind each item whole, `for (constant item in {items})`, and test its shape inside the loop: `match (item) {{ [{arm}...rest] => …, else => … }}`"
        ));
    }
    let field = |field: &str, name: &str| {
        if field == name {
            field.to_string()
        } else {
            format!("{field} as {name}")
        }
    };
    let record = format!(
        "{{ {}, {} }}",
        field("index", &names[0]),
        field("item", &names[1])
    );
    let header = format!("for (constant {record} in {enumerated})");
    Diagnostic::error(
        "E0345",
        format!("a `for` takes its items one at a time: to get each item's index, loop over `{enumerated}`"),
    )
    .primary(span(file, at.clone()), format!("destructures each `{found}` by position"))
    .note("`enumerate()` gives each item with its index, counted from 0, as a `{ index, item }` record, which the loop destructures by name.")
    .suggest(
        format!("write `{header}`"),
        [
            Edit::replace(span(file, at), record),
            Edit::replace(span(file, items_at), enumerated),
        ],
        Applicability::NeedsReview,
    )
}

/// E0347: `/=`, which Skate doesn't have.
pub(crate) fn no_slash_eq(
    file: FileId,
    at: Range<usize>,
    found: &str,
    rewrite: Option<String>,
    semicolon: bool,
    element: bool,
) -> Diagnostic {
    let mut diagnostic = Diagnostic::error("E0347", "Skate has no `/=`")
        .primary(span(file, at.clone()), format!("`/=` on `{found}`"))
        .note("`+=`, `-=`, `*=`, and `%=` give a value of the operand's own type, so they can store it back. Division doesn't: `integer / integer` is a `decimal`, so `x /= 2` could never work on an `integer`, the most common number type.");
    if element {
        diagnostic = diagnostic.note(format!(
            "Reading the element gives `{found} | null`, since the element may be absent. So the new code has to say what to use in that case."
        ));
    }
    match rewrite {
        Some(rewrite) => diagnostic.suggest(
            format!("divide and assign: `{rewrite}`"),
            [Edit::replace(
                span(file, at),
                if semicolon {
                    format!("{rewrite};")
                } else {
                    rewrite
                },
            )],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help(
            "divide and assign: `x = x.divideWhole(2)` for whole numbers, `x = x / 2` for a `decimal` or `float`",
        ),
    }
}

/// E0308: an anonymous value where a named type is expected.
pub(crate) fn anonymous_for_named(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    text: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0308",
        format!("expected {} `{type_name}`, found a record that isn't one", article(type_name)),
    )
    .primary(span(file, at.clone()), "an anonymous record")
    .note("A record becomes a value of a named type only when the code says so: construct the type from it, or annotate the record where it's written.")
    .suggest(
        format!("construct {} from it", a_value(type_name)),
        [Edit::replace(span(file, at), format!("{type_name}({text})"))],
        Applicability::NeedsReview,
    )
}

/// E0309: a whole-number literal outside its type's range.
pub(crate) fn out_of_range(
    file: FileId,
    at: Range<usize>,
    ty: &str,
    min: i128,
    max: u128,
) -> Diagnostic {
    Diagnostic::error("E0309", format!("this number doesn't fit in `{ty}`"))
        .primary(span(file, at), format!("outside `{ty}`"))
        .note(format!("`{ty}` holds whole numbers from {min} to {max}."))
        .help("use a larger type, such as `integer`, or a smaller number")
}

/// E0309 for a fraction where only whole numbers fit.
pub(crate) fn fraction_for_integer(file: FileId, at: Range<usize>, ty: &str) -> Diagnostic {
    Diagnostic::error("E0309", format!("a fraction doesn't fit in `{ty}`"))
        .primary(span(file, at), "a fraction")
        .note(format!("`{ty}` holds whole numbers only."))
        .help("use `decimal` or `float` for fractions, or write a whole number")
}

/// E0310: a condition that isn't a `boolean`.
pub(crate) fn condition(
    file: FileId,
    at: Range<usize>,
    found: &str,
    hint: Option<String>,
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0310",
        format!("a condition must be a `boolean`, found `{found}`"),
    )
    .primary(span(file, at), format!("this is `{found}`"))
    .note("Skate has no truthiness: an empty string, zero, or `null` isn't `false`, so a condition always says what it tests.");
    match hint {
        Some(hint) => diagnostic.help(hint),
        None => diagnostic.help("compare the value: `count > 0`, `name != ''`, `user != null`"),
    }
}

/// E0311: an operator its operands' types don't support. `rewrite`
/// is the expression written another way, which the help suggests.
#[allow(clippy::too_many_arguments)]
pub(crate) fn operator(
    file: FileId,
    at: Range<usize>,
    op: &str,
    left: &str,
    right: &str,
    note: &str,
    help: &str,
    rewrite: Option<String>,
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0311",
        format!("`{op}` can't be used with `{left}` and `{right}`"),
    )
    .primary(span(file, at.clone()), format!("`{left}` {op} `{right}`"))
    .note(note.to_string());
    match rewrite {
        Some(rewrite) => diagnostic.suggest(
            format!("{help}: `` {rewrite} ``"),
            [Edit::replace(span(file, at), rewrite)],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help(help.to_string()),
    }
}

/// E0311 in a `reduce` lambda whose total was started from a whole
/// number over decimals or floats: the fix is the initial value, which
/// `initial` spans and holds, not the lambda. `total` is the lambda's
/// name for it and `item` the other operand's type.
pub(crate) fn reduce_start(
    file: FileId,
    at: Range<usize>,
    op: &str,
    (left, right): (&str, &str),
    (initial, written): (Range<usize>, &str),
    (total, item): (&str, &str),
) -> Diagnostic {
    let start = if item == "float" {
        format!("float({written})")
    } else {
        format!("{written}.00")
    };
    Diagnostic::error(
        "E0311",
        format!("`{op}` can't be used with `{left}` and `{right}`: start the total from `{start}`"),
    )
    .primary(
        span(file, initial.clone()),
        format!("this makes `{total}` an `integer`"),
    )
    .secondary(span(file, at), format!("`{left}` {op} `{right}`"))
    .note(format!("`reduce` gives `{total}` the type of the value it starts from. A whole number is an `integer`, and an `integer` never mixes with a `{item}` implicitly."))
    .suggest(
        format!("start from `{start}`, so the total is a `{item}`"),
        [Edit::replace(span(file, initial), start.clone())],
        Applicability::NeedsReview,
    )
}

/// E0312: a `void` call used as a value.
pub(crate) fn void_value(file: FileId, at: Range<usize>, top_level: bool) -> Diagnostic {
    let diagnostic = Diagnostic::error("E0312", "this returns nothing, so it can't be used as a value")
        .primary(span(file, at), "returns `void`")
        .note("You call a function that returns `void` for what it does. It gives no value to keep or pass on.");
    // The top level holds declarations only (E0207), so "a statement of
    // its own" would be refused there.
    if top_level {
        diagnostic.help("the top level holds only declarations, so call it from a function. That can be the application's `onStart`, or a function that returns the value it sets up, which a `constant` here then holds")
    } else {
        diagnostic.help("call it as a statement of its own")
    }
}

/// E0352: a type variable a type's body uses and its `<…>` list doesn't
/// declare. In a requirement member it's one the member would own, which
/// isn't supported yet.
pub(crate) fn undeclared_type_variable(
    file: FileId,
    at: Range<usize>,
    var: &str,
    owner: &crate::signatures::VarOwner,
    in_requirement: bool,
) -> Diagnostic {
    let type_name = &owner.name;
    let (insert, shown) = if owner.has_list {
        (format!(", {var}"), format!("`{type_name}<…, {var}>`"))
    } else {
        (format!("<{var}>"), format!("`{type_name}<{var}>`"))
    };
    let diagnostic = Diagnostic::error("E0352", format!("`{var}` isn't declared by `{type_name}`"))
        .primary(
            span(file, at),
            format!("not in `{type_name}`'s list of type variables"),
        );
    let diagnostic = if in_requirement {
        diagnostic.note(format!("A requirement can't have a type variable of its own yet, so each `{type_name}` would have to work for every `{var}`. List a type's variables after its name, and each use of the type then says what they are."))
    } else {
        diagnostic.note(format!("A type's variables are listed after its name. Each use of the type then says what they are: {shown}, with a type in place of `{var}`."))
    };
    diagnostic.suggest(
        format!("declare it on the type: {shown}"),
        [Edit::insert(
            span(file, owner.insert_at..owner.insert_at),
            insert,
        )],
        Applicability::Mechanical,
    )
}

/// E0763: an alias's type variable that its body doesn't use, so
/// writing it changes nothing. The fix takes it out of the list (the
/// whole list, when it's the only one).
pub(crate) fn unused_alias_variable(
    file: FileId,
    list: &skate_syntax::SyntaxNode,
    param: &skate_syntax::SyntaxNode,
    alias: &str,
    var: &str,
) -> Diagnostic {
    let params: Vec<Range<usize>> = list
        .children()
        .filter(|c| c.kind() == skate_syntax::SyntaxKind::GENERIC_PARAM)
        .map(|c| skate_syntax::trimmed_range(&c))
        .collect();
    let at = skate_syntax::trimmed_range(param);
    let index = params.iter().position(|p| *p == at).unwrap_or(0);
    let removed = if params.len() == 1 {
        skate_syntax::trimmed_range(list)
    } else if index + 1 < params.len() {
        at.start..params[index + 1].start
    } else {
        params[index - 1].end..at.end
    };
    Diagnostic::error(
        "E0763",
        format!("`{alias}` doesn't use its type variable `{var}`"),
    )
    .primary(span(file, at), format!("not used in `{alias}`'s type"))
    .note(format!("An alias stands for its type, with the variables filled in. A variable that the type doesn't use changes nothing: `{alias}` would be the same type whatever `{var}` is."))
    .suggest(
        format!("use `{var}` in the type, or take it out of the list"),
        [Edit::replace(span(file, removed), String::new())],
        Applicability::NeedsReview,
    )
}

/// E0764: an alias with type variables called like a constructor,
/// `Step(value)`, where its arguments can't be written.
pub(crate) fn generic_alias_called(
    file: FileId,
    at: Range<usize>,
    alias: &str,
    count: usize,
) -> Diagnostic {
    let blanks = vec!["…"; count].join(", ");
    Diagnostic::error(
        "E0764",
        format!("`{alias}` needs its type arguments, so it can't be called"),
    )
    .primary(span(file, at), format!("`{alias}` without `<{blanks}>`"))
    .note(format!("`{alias}` is another name for a type, and stands for one only with its arguments filled in. A call has no place to write them, since `<` there is a comparison."))
    .help(format!("drop the call and give the type where the value is stored: `constant value: {alias}<{blanks}> = …;`, with types in place of each `…`"))
}

/// E0432: a generic function used as a value where nothing says what its
/// type variables are.
pub(crate) fn generic_value_unfixed(
    file: FileId,
    at: Range<usize>,
    name: &str,
    unfixed: &[String],
    signature: &str,
) -> Diagnostic {
    let listed = unfixed
        .iter()
        .map(|v| format!("`{v}`"))
        .collect::<Vec<_>>()
        .join(" and ");
    Diagnostic::error(
        "E0432",
        format!("`{name}` is generic, so it needs to know its types here"),
    )
    .primary(span(file, at), format!("nothing here says what {listed} is"))
    .note(format!("`{name}` is `{signature}`. When you use it as a value, its types come from where it goes, such as an annotation or the parameter it's passed to. Here, nothing says what {listed} should be."))
    .help(format!("write the function's type where you store it, such as `constant f: {signature} = {name};` with real types in place of {listed}. Or pass it directly to the function that uses it, so the types come from the call"))
}

/// E0521: something that leaves inside a `defer`.
pub(crate) fn leaves_defer(file: FileId, at: Range<usize>, word: &str) -> Diagnostic {
    let help = if word == "try" {
        "handle the failure inside it, such as with `??` or `.catch`, or move the step out of the `defer` to where `try` can pass the failure on"
    } else {
        "move it out of the `defer`, to where the block can leave"
    };
    Diagnostic::error("E0521", format!("`{word}` can't leave a `defer`"))
        .primary(span(file, at), "would leave from inside the `defer`")
        .note("A deferred statement runs as its block ends, however the block ends. So it can't leave the block itself: there's nowhere for a value or a failure to go.")
        .help(help)
}

/// E0522: a declaration deferred, which would be gone as soon as it ran.
pub(crate) fn deferred_declaration(file: FileId, at: Range<usize>) -> Diagnostic {
    Diagnostic::error("E0522", "a declaration can't be deferred")
        .primary(span(file, at), "declared only to be dropped")
        .note("A deferred statement runs as its block ends, so a name it declared would be gone at once.")
        .help("defer what should happen at the end, such as a call: `defer db.rollback();`")
}

/// E0313: constructing a value that already has the type.
pub(crate) fn already_type(
    file: FileId,
    at: Range<usize>,
    value: &str,
    type_name: &str,
    replace: Range<usize>,
) -> Diagnostic {
    let article = article(type_name);
    Diagnostic::error(
        "E0313",
        format!("`{value}` is already {article} `{type_name}`; pass it as is"),
    )
    .primary(span(file, at), format!("already {article} `{type_name}`"))
    .note("`TypeName(value)` builds a value from a record of the type's shape. A value that already has the type doesn't need it.")
    .suggest(
        format!("use `{value}` directly"),
        [Edit::replace(span(file, replace), value)],
        Applicability::Mechanical,
    )
}

/// E0314: a lambda parameter whose type nothing gives.
pub(crate) fn untyped_parameter(file: FileId, at: Range<usize>, name: &str) -> Diagnostic {
    Diagnostic::error("E0314", format!("the type of `{name}` isn't known"))
        .primary(span(file, at.clone()), "needs a type")
        .note("A lambda's parameter types come from the place where the lambda is passed. If nothing there says the type, the parameter needs an annotation.")
        .suggest(
            "annotate it",
            [Edit::insert(span(file, at.end..at.end), ": …")],
            Applicability::NeedsReview,
        )
}

/// E0315: assigning to something that can't change; `changed_by` is the
/// `mutable self` function that would change it, when that's what does.
pub(crate) fn not_assignable(
    file: FileId,
    at: Range<usize>,
    changed_by: Option<&str>,
    name: &str,
    declared: Option<(FileId, Range<usize>)>,
    keyword: Option<(FileId, Range<usize>)>,
) -> Diagnostic {
    let mut diagnostic = Diagnostic::error(
        "E0315",
        format!("`{name}` is a constant, so it can't be changed"),
    )
    .primary(
        span(file, at),
        match changed_by {
            Some(function) => format!("changed here by `{function}`"),
            None => String::from("assigned here"),
        },
    );
    if let Some(function) = changed_by {
        diagnostic = diagnostic.note(format!(
            "`{function}` takes `self: mutable …`, so it changes the value it's called on."
        ));
    }
    if let Some((declared_file, declared)) = declared {
        diagnostic = diagnostic.secondary(span(declared_file, declared), "declared as a constant");
    }
    diagnostic = diagnostic
        .note("Only a `mutable` binding, and the fields of a value it holds, can be assigned to.");
    if name == "self" {
        return diagnostic.help("to change the value a `self` function is called on, declare the parameter `self: mutable …`. You can then call it only on a `mutable` binding");
    }
    match keyword {
        Some((keyword_file, keyword)) => diagnostic.suggest(
            "declare it `mutable`",
            [Edit::replace(span(keyword_file, keyword), "mutable")],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help(format!(
            "copy it into a `mutable` binding and change that: `mutable changed = {name};`"
        )),
    }
}

/// E0316: branches, array elements or returns whose types don't join.
pub(crate) fn branches(
    file: FileId,
    at: Range<usize>,
    first: &str,
    second: &str,
    what: crate::check::Joined,
) -> Diagnostic {
    use crate::check::Joined;
    let (things, why) = match what {
        Joined::Branches => (
            "branches",
            "Each branch gives the whole expression its value, so they need one type.",
        ),
        Joined::Elements => (
            "array elements",
            "An array holds values of one type. A fixed group of values of different types is a record, with a name for each.",
        ),
        Joined::Returns => ("returned values", "A function returns values of one type."),
        Joined::MapValues => (
            "fields that become the map's values",
            "A `Map` holds values of one type. Fields of different types belong in a record.",
        ),
    };
    Diagnostic::error(
        "E0316",
        format!("the {things} have different types: `{first}` and `{second}`"),
    )
    .primary(span(file, at), format!("this is `{second}`"))
    .note(why)
    .help("add an annotation where the value goes, to say which type you mean, or make the types match")
}

/// E0319: a record that doesn't have a named type's shape.
pub(crate) fn cannot_construct(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    found: &str,
    because: Option<String>,
) -> Diagnostic {
    let mut diagnostic = Diagnostic::error(
        "E0319",
        format!("`{type_name}` can't be built from this value"),
    )
    .primary(span(file, at), format!("this is `{found}`"));
    if let Some(because) = because {
        diagnostic = diagnostic.note(because);
    }
    diagnostic
        .note(format!("`{type_name}(value)` takes a record with `{type_name}`'s fields, each of a type that fits. A literal written elsewhere gets a wider type: `'active'` becomes a `string`, unless the type expected there says otherwise."))
        .help(format!("write the record inside `{type_name}(…)` so each field gets its type, or annotate the value where it's declared"))
}

/// E0317: `??` on a value that can't be `null`.
pub(crate) fn never_null(file: FileId, at: Range<usize>, found: &str) -> Diagnostic {
    Diagnostic::error("E0317", format!("`??` needs a value that can be `null`, found `{found}`"))
        .primary(span(file, at), format!("this is `{found}`, never `null`"))
        .note("`a ?? b` gives `b` when `a` is `null` (or a failed `Result`). This value is never `null`, so the right side could never run.")
        .help("remove `??` and the fallback")
}

/// E0318: a top-level function missing annotations, once for all of
/// them: the parameters without a type (name and range), and whether
/// the return type is missing too, after the parameter `list`. One
/// mistake is reported once: four errors for `(context, request,
/// response)` read as four problems.
pub(crate) fn needs_annotation(
    file: FileId,
    function: &str,
    params: &[(String, Range<usize>)],
    list: Range<usize>,
    ret: bool,
) -> Diagnostic {
    let names: Vec<String> = params.iter().map(|(name, _)| name.clone()).collect();
    let message = match (names.as_slice(), ret) {
        ([name], false) => format!("`{function}`'s parameter `{name}` needs a type"),
        ([], _) => format!("`{function}` needs a return type"),
        ([name], true) => {
            format!("`{function}` needs a type for its parameter `{name}`, and a return type")
        }
        (_, false) => format!(
            "`{function}` needs types for its parameters {}",
            listed(&names)
        ),
        (_, true) => format!(
            "`{function}` needs types for its parameters {}, and a return type",
            listed(&names)
        ),
    };
    let mut edits: Vec<Edit> = params
        .iter()
        .map(|(_, at)| Edit::insert(span(file, at.end..at.end), ": …"))
        .collect();
    if ret {
        edits.push(Edit::insert(span(file, list.end..list.end), ": …"));
    }
    // A label on each gap crowds one line; the message names them and
    // the fix shows where each goes.
    let (at, label, what) = match (params, ret) {
        ([(_, at)], false) => (at.clone(), "needs a type", "a type"),
        ([], _) => (list, "needs a return type", "a return type"),
        _ => (list, "needs types", "the types"),
    };
    Diagnostic::error("E0318", message)
        .primary(span(file, at), label)
        .note("A top-level function has all its types written out, so you can read and check it on its own. A change inside it never changes the types that other files see.")
        .suggest(format!("add {what}"), edits, Applicability::NeedsReview)
}

/// A function as an arity error describes it.
pub(crate) struct Signature {
    /// The function's name, for the message.
    pub name: String,
    /// The callee as the call writes it (`items.map`), for the fix.
    pub callee: String,
    /// The parameters after any `self`: name and type (either left empty
    /// when there's nothing useful to show), and whether it has a default.
    pub params: Vec<(String, String, bool)>,
    /// Whether arguments can be given by name.
    pub named: bool,
    pub declared: Option<(FileId, Range<usize>)>,
}

impl Signature {
    /// A function called as `name(…)`, whose arguments go by position.
    pub(crate) fn new(name: &str, params: &[(&str, &str)]) -> Signature {
        Signature {
            name: name.to_string(),
            callee: name.to_string(),
            params: params
                .iter()
                .map(|(param, ty)| (param.to_string(), ty.to_string(), false))
                .collect(),
            named: false,
            declared: None,
        }
    }

    /// The same function, called as the call writes it (`items.map`).
    pub(crate) fn called_as(mut self, callee: String) -> Signature {
        self.callee = callee;
        self
    }
}

/// `a`, `b` and `c`.
fn listed(names: &[String]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    match quoted.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => quoted.join(""),
    }
}

/// E0401: the wrong number of arguments. `missing` are the indexes of
/// the parameters with no argument; when it's empty and fewer than
/// all were `found`, it's the ones after them.
/// E0401 for `ok(value)` where the function returns `Result<void, …>`.
///
/// The generic arity message would say "`ok` takes no arguments", which
/// is true here and false everywhere else, so this says why — and names
/// the other likely fix, since a value passed to `ok` usually means the
/// return type is wrong rather than the call.
pub(crate) fn ok_takes_no_value(
    file: FileId,
    at: Range<usize>,
    returns: &str,
    value: &str,
) -> Diagnostic {
    Diagnostic::error("E0401", "`ok` takes no argument here")
        .primary(
            span(file, at),
            format!("this function returns `{returns}`, which carries no value"),
        )
        .note("A `Result<void, …>` says a function can fail but has nothing to return, so success is `ok()` with nothing in it.")
        .help(format!(
            "write `ok()`, or, to return the value, declare the function as `Result<{value}, …>`"
        ))
}

pub(crate) fn arity(
    file: FileId,
    at: Range<usize>,
    signature: &Signature,
    found: usize,
    missing: &[usize],
) -> Diagnostic {
    let params = &signature.params;
    let name = &signature.name;
    let missing: Vec<usize> = if missing.is_empty() && found < params.len() {
        (found..params.len()).collect()
    } else {
        missing.to_vec()
    };
    let shown: Vec<String> = params
        .iter()
        .map(|(param, ty, default)| {
            let shown = match (param.is_empty(), ty.is_empty()) {
                (false, false) => format!("{param}: {ty}"),
                (true, false) => ty.clone(),
                _ => param.clone(),
            };
            if *default {
                format!("{shown} = …")
            } else {
                shown
            }
        })
        .collect();
    let note = if params.is_empty() {
        format!("`{name}` takes no arguments.")
    } else {
        format!("`{name}` takes `({})`.", shown.join(", "))
    };
    // How an argument is written in the fix: its name, or its type when
    // the name means nothing (`{ name: … }`).
    let written = |(param, ty, _): &(String, String, bool)| {
        if param.is_empty() {
            ty.clone()
        } else {
            param.clone()
        }
    };
    let callee = &signature.callee;
    let mut diagnostic = if missing.is_empty() {
        let expected = params.len();
        let extra = found.saturating_sub(expected);
        let all: Vec<String> = params.iter().map(written).collect();
        Diagnostic::error(
            "E0401",
            format!(
                "`{name}` takes {}{expected} argument{}, but {found} {} given",
                if params.iter().any(|p| p.2) {
                    "at most "
                } else {
                    ""
                },
                if expected == 1 { "" } else { "s" },
                if found == 1 { "was" } else { "were" }
            ),
        )
        .primary(span(file, at), format!("{found} given"))
        .help(format!(
            "remove the extra argument{}: `{callee}({})`",
            if extra == 1 { "" } else { "s" },
            all.join(", ")
        ))
    } else {
        let names: Vec<String> = missing.iter().map(|&i| params[i].0.clone()).collect();
        let message = if names.iter().any(String::is_empty) {
            let expected = params.iter().filter(|p| !p.2).count();
            format!(
                "`{name}` takes {expected} argument{}, but {found} {} given",
                if expected == 1 { "" } else { "s" },
                if found == 1 { "was" } else { "were" }
            )
        } else {
            format!(
                "`{name}` needs {} for {}",
                if names.len() == 1 {
                    "an argument"
                } else {
                    "arguments"
                },
                listed(&names)
            )
        };
        let label = if names.iter().any(String::is_empty) {
            format!("{found} given")
        } else {
            format!("needs {}", listed(&names))
        };
        let required: Vec<String> = params
            .iter()
            .enumerate()
            .filter(|(i, p)| !p.2 || missing.contains(i))
            .map(|(_, p)| written(p))
            .collect();
        Diagnostic::error("E0401", message)
            .primary(span(file, at), label)
            .help(format!(
                "pass {}{}: `{callee}({})`",
                if missing.len() == 1 { "it" } else { "them" },
                if signature.named && params.len() > 1 {
                    " by position or by name"
                } else {
                    ""
                },
                required.join(", ")
            ))
    };
    if let Some((declared_file, declared)) = &signature.declared {
        diagnostic = diagnostic.secondary(span(*declared_file, declared.clone()), "declared here");
    }
    diagnostic.note(note)
}

/// E0402: a named argument the function has no parameter for.
pub(crate) fn unknown_argument(
    file: FileId,
    at: Range<usize>,
    function: &str,
    name: &str,
    similar: Option<&str>,
    params: &[String],
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0402",
        format!("`{function}` has no parameter named `{name}`"),
    )
    .primary(span(file, at.clone()), "not a parameter")
    .note(format!(
        "Its parameters are {}.",
        params
            .iter()
            .map(|p| format!("`{p}`"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    match similar {
        Some(similar) => diagnostic.suggest(
            format!("did you mean `{similar}`?"),
            [Edit::replace(span(file, at), similar)],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help("name one of the parameters, or pass the value by position"),
    }
}

/// E0403: a parameter given two arguments.
pub(crate) fn duplicate_argument(
    file: FileId,
    at: Range<usize>,
    name: &str,
    first: Range<usize>,
) -> Diagnostic {
    Diagnostic::error("E0403", format!("`{name}` is given twice"))
        .primary(span(file, at), "given again here")
        .secondary(span(file, first), "first given here")
        .note("Each parameter takes one argument, by position or by name.")
        .help("remove one of them")
}

/// E0404: calling something that isn't a function.
pub(crate) fn not_callable(file: FileId, at: Range<usize>, found: &str) -> Diagnostic {
    Diagnostic::error("E0404", format!("`{found}` can't be called"))
        .primary(span(file, at), format!("this is `{found}`, not a function"))
        .note("Only functions, and values of a function type, are called with `(…)`.")
        .help("check what this name refers to")
}

/// E0405: a type variable no argument determines.
pub(crate) fn cannot_infer(
    file: FileId,
    at: Range<usize>,
    var: &str,
    function: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0405",
        format!("can't tell what `{var}` is in this call to `{function}`"),
    )
    .primary(span(file, at), format!("nothing here shows what `{var}` is"))
    .note("A type variable is worked out from the arguments. Here, none of them says what it is.")
    .help("write the type in an argument, such as `(value: string) => …` for a function. If only the result uses the type variable, annotate where the result goes")
}

/// A lambda's parameter that leaves out the type a call needed from it.
pub(crate) struct LambdaParam {
    pub name: String,
    /// The parameter's name in the lambda.
    pub at: Range<usize>,
    /// What to annotate it with, when there's one answer (`Request`).
    pub annotation: Option<String>,
}

/// E0405, where an unannotated lambda parameter is the one place that
/// could say: a handler's `request` in `add('GET', '/', (context,
/// request, response) => …)`. Named by the parameter rather than the
/// variable, which the reader of a route table never wrote.
pub(crate) fn cannot_infer_lambda_param(
    file: FileId,
    function: &str,
    param: LambdaParam,
) -> Diagnostic {
    let LambdaParam {
        name,
        at,
        annotation,
    } = param;
    let diagnostic = Diagnostic::error(
        "E0405",
        format!("`{name}` needs a type in this call to `{function}`"),
    )
    .primary(span(file, at.clone()), format!("say what `{name}` is here"))
    .note(format!("A lambda's parameters usually take their types from `{function}`. Here, `{function}` works out part of its own type from this parameter's type, so the lambda has to write it."));
    match annotation {
        Some(annotation) => diagnostic.suggest(
            format!("annotate it: `{name}: {annotation}`"),
            [Edit::insert(
                span(file, at.end..at.end),
                format!(": {annotation}"),
            )],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help(format!("annotate `{name}` with the type it takes")),
    }
}

/// E0406: named arguments in a call through a function value.
pub(crate) fn named_on_value(file: FileId, at: Range<usize>) -> Diagnostic {
    Diagnostic::error("E0406", "a call through a function value takes arguments by position only")
        .primary(span(file, at), "named argument")
        .note("Named arguments and defaults belong to a declared function. A function value only has a type, and the parameter names in it may not match those of the function it holds.")
        .help("pass every argument by position, in order")
}

/// E0501: `return` with a value in a function returning nothing.
pub(crate) fn return_in_void(file: FileId, at: Range<usize>) -> Diagnostic {
    Diagnostic::error(
        "E0501",
        "this function returns nothing, so `return` takes no value",
    )
    .primary(span(file, at), "a value")
    .note("A function declared to return `void` ends with a bare `return;` or by reaching its end.")
    .help("remove the value, or change the return type")
}

/// E0502: a bare `return` in a function that returns a value.
pub(crate) fn return_without_value(file: FileId, at: Range<usize>, ty: &str) -> Diagnostic {
    Diagnostic::error(
        "E0502",
        format!("this function returns `{ty}`, so `return` needs a value"),
    )
    .primary(span(file, at), "no value")
    .note("A function that returns a value has to return one on every path.")
    .help(format!("return {}", a_value(ty)))
}

/// E0503: postfix `if` on something other than control flow.
pub(crate) fn postfix_if(
    file: FileId,
    at: Range<usize>,
    rewrite: Option<(Range<usize>, String)>,
) -> Diagnostic {
    let diagnostic = Diagnostic::error("E0503", "a postfix `if` only guards `return`, `fail`, `break`, `continue`, or a call that never returns")
        .primary(span(file, at), "guarded here")
        .note("A postfix `if` is for a guard, such as `return x if (c);`. For anything else, an `if` block shows more clearly what runs, and when.");
    match rewrite {
        Some((range, text)) => diagnostic.suggest(
            "write an `if` block",
            [Edit::replace(span(file, range), text)],
            Applicability::Mechanical,
        ),
        None => diagnostic.help("write an `if` block"),
    }
}

/// E0504: a lambda changing a variable it captured.
pub(crate) fn captured_mutation(
    file: FileId,
    at: Range<usize>,
    name: &str,
    declared: Range<usize>,
) -> Diagnostic {
    Diagnostic::error("E0504", format!("a lambda can't change `{name}`, which it captured"))
        .primary(span(file, at), "changed inside the lambda")
        .secondary(span(file, declared), "declared outside it")
        .note("When a lambda is created, it copies the values it uses from outside. So a change inside it would never reach the variable.")
        .help("return the new value from the lambda and assign it outside")
}

/// E0505: a function stored in a `mutable` binding.
pub(crate) fn mutable_function(
    file: FileId,
    at: Range<usize>,
    keyword: Range<usize>,
) -> Diagnostic {
    Diagnostic::error("E0505", "a function can't be stored in a `mutable` binding")
        .primary(span(file, at), "a function value")
        .note("A function is always held by a constant, so a reader can see which function runs. With a `mutable` binding, that would depend on what ran before.")
        .suggest(
            "make it a constant",
            [Edit::replace(span(file, keyword), "constant")],
            Applicability::NeedsReview,
        )
}

/// E0506: a `match` that doesn't cover every case.
pub(crate) fn non_exhaustive(
    file: FileId,
    at: Range<usize>,
    scrutinee: &str,
    missing: &[String],
    insert: Option<(usize, String)>,
) -> Diagnostic {
    let list = match missing {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    };
    let diagnostic = Diagnostic::error(
        "E0506",
        format!("this `match` doesn't cover {list}"),
    )
    .primary(span(file, at), format!("not every value of `{scrutinee}` has an arm"))
    .note("A `match` handles every value its subject can have, so adding a case to a type points at every `match` that needs an arm for it.");
    match insert {
        Some((at, text)) => diagnostic.suggest(
            "add the missing arms",
            [Edit::insert(span(file, at..at), text)],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help(format!("add arms for {list}, or an `else` arm")),
    }
}

/// E0507: a test or arm that can never match.
pub(crate) fn impossible_test(
    file: FileId,
    at: Range<usize>,
    pattern: &str,
    found: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0507",
        format!("a value of `{found}` is never `{pattern}`"),
    )
    .primary(span(file, at), "never matches")
    .note("A test or `match` arm names one of the types (or values) the value can have: an alternative of its union, a subtype, or a literal of its kind.")
    .help(format!("test for one of the alternatives of `{found}`, or remove this"))
}

/// E0233: a type declaration's record body (or `native`, or
/// `opaque(…)`) in parentheses.
pub(crate) fn parenthesised_body(
    file: FileId,
    name: &str,
    written: &skate_syntax::SyntaxNode,
    inner: &skate_syntax::SyntaxNode,
) -> Diagnostic {
    let bare = inner.text().to_string();
    let (what, shape) = match inner.kind() {
        skate_syntax::SyntaxKind::RECORD_TYPE => ("A record body", "{ … }"),
        _ if bare == "native" => ("`native`", "native"),
        _ => ("`opaque(…)`", "opaque(…)"),
    };
    Diagnostic::error(
        "E0233",
        format!("`{name}`'s body can't be in parentheses"),
    )
    .primary(span(file, skate_syntax::trimmed_range(written)), "in parentheses")
    .note(format!("{what} declares a type of its own, so write it without parentheses: `type {name} = {shape};`. Parentheses only group, so they add nothing here."))
    .suggest(
        "remove the parentheses",
        [Edit::replace(span(file, skate_syntax::trimmed_range(written)), bare)],
        Applicability::NeedsReview,
    )
}

/// E0523: a test for a record type written inline that can't be
/// answered when the program runs. On a `Json` the value is read as
/// `readAs` reads it, which needs plain data; on a type variable its
/// fields are checked by what they hold, which can't show an opaque
/// type, a function or type arguments. `problem` names the part.
pub(crate) fn untagged_record_test(
    file: FileId,
    at: Range<usize>,
    record: &str,
    found: &str,
    problem: &str,
    json: bool,
) -> Diagnostic {
    let (label, note, help) = if json {
        (
            "a `Json` is read as this type",
            format!(
                "On a `Json`, the test reads the value as `readAs({record})` would, and `readAs` takes only plain data: {problem}."
            ),
            "test for the fields that are plain data, and leave the others out of the record type"
                .to_string(),
        )
    } else {
        (
            "checked when the program runs",
            format!(
                "The test runs with the program, and looks at what the value's fields hold. But {problem}, so nothing in the value says which type it is."
            ),
            format!(
                "if every `{found}` has these fields, say so where the type variable is declared, `{found} extends {record}`, and use them without a test"
            ),
        )
    };
    Diagnostic::error(
        "E0523",
        format!("a `{found}` can't be tested for `{record}`"),
    )
    .primary(span(file, at), label)
    .note(note)
    .help(help)
}

/// E0508: an `is` binding where its name might have no value.
pub(crate) fn misplaced_binding(file: FileId, at: Range<usize>, reason: &str) -> Diagnostic {
    Diagnostic::error("E0508", "a name can't be bound here")
        .primary(span(file, at), "binds a name")
        .note(format!("A name bound with `is` is given its value when the test passes. {reason}."))
        .help("bind it in an `if` or `while` condition (joined with `&&`), or use `match` with an arm `name: Type => …`")
}

/// E0509: a test for a generic type's arguments.
pub(crate) fn unchecked_arguments(file: FileId, at: Range<usize>, type_name: &str) -> Diagnostic {
    Diagnostic::error(
        "E0509",
        format!("type arguments of `{type_name}` can't be checked at run time"),
    )
    .primary(span(file, at), "tests a type argument")
    .note(format!("A value carries the type it was built as, `{type_name}`, but not the types its type variables stood for. So a test can tell `{type_name}` from other types, but not one `{type_name}<…>` from another."))
    .help(format!("test for `{type_name}` without arguments where the value's type says which `{type_name}` it is"))
}

/// E0509: a bare generic type tested on a value that could be more than
/// one instantiation of it.
pub(crate) fn ambiguous_arguments(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    members: &[String],
) -> Diagnostic {
    let listed = members
        .iter()
        .map(|m| format!("`{m}`"))
        .collect::<Vec<_>>()
        .join(" or ");
    Diagnostic::error(
        "E0509",
        format!("this `{type_name}` could be {listed}, and a test can't tell which"),
    )
    .primary(span(file, at), format!("matches every `{type_name}`"))
    .note(format!("A value carries the type it was built as, `{type_name}`, but not the types its type variables stood for. So a test can tell `{type_name}` from other types, but not one `{type_name}<…>` from another."))
    .help(format!("give each its own type that holds the `{type_name}`, such as `type UserPage = {{ page: {} }};`, so a test can tell them apart", members[0]))
}

/// E0325: a member of a name a test narrowed to `null`.
pub(crate) fn always_null(file: FileId, at: Range<usize>, value: &str, name: &str) -> Diagnostic {
    Diagnostic::error("E0325", format!("`{value}` is always `null` here, so it has no `{name}`"))
        .primary(span(file, at), "read from `null`")
        .help(format!("read `{name}` where the test found a value, or handle `null` here without reading from `{value}`"))
}

/// E0322: a literal or construction of an abstract type.
pub(crate) fn abstract_construction(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    missing: &[String],
) -> Diagnostic {
    let list = missing
        .iter()
        .map(|m| format!("`{m}`"))
        .collect::<Vec<_>>()
        .join(", ");
    Diagnostic::error(
        "E0322",
        format!("`{type_name}` is abstract, so a value can't be built from it directly"),
    )
    .primary(span(file, at), format!("{} `{type_name}`", article(type_name)))
    .note(format!("`{type_name}` requires {list}, which no `self` function provides for `{type_name}` itself. A value of an abstract type is always one of its subtypes, which provide what it requires."))
    .help(format!("build a type that extends `{type_name}` and provides {list} in its own file"))
}

/// E0323: a `self` function redefined on a subtype.
pub(crate) fn redefined_self_function(
    file: FileId,
    at: Range<usize>,
    name: &str,
    type_name: &str,
    parent: &str,
    inherited: (FileId, Range<usize>),
) -> Diagnostic {
    Diagnostic::error(
        "E0323",
        format!("`{type_name}` already has `{name}` from `{parent}`"),
    )
    .primary(span(file, at), "declared again for the subtype")
    .secondary(span(inherited.0, inherited.1), format!("`{parent}`'s `{name}`"))
    .note("A type gets its parents' `self` functions, and can't replace them: `value.name()` means the same function whichever subtype the value is. If each subtype needs its own behaviour, declare a requirement on the parent.")
    .help(format!("give this function another name, or make `{name}` a requirement of `{parent}` (`{name}: (self: Self) => …`) that each subtype provides"))
}

/// E0325 on a type variable: it has what its bound has and nothing more,
/// whatever the types it stands for may also have.
pub(crate) fn variable_member(
    file: FileId,
    at: Range<usize>,
    variable: &str,
    name: &str,
    bound: Option<&str>,
    known: &[String],
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0325",
        format!("`{variable}` has no field, property, or function `{name}`"),
    )
    .primary(span(file, at), format!("not a member of `{variable}`"));
    match bound {
        Some(bound) => {
            let listed = known
                .iter()
                .map(|member| format!("`{member}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let has = if known.is_empty() {
                format!("`{bound}` has no members to use here.")
            } else {
                format!("What it has: {listed}.")
            };
            diagnostic
                .note(format!(
                    "`{variable}` stands for any type that extends `{bound}`, so only what `{bound}` has is sure to be there, even if the type you have in mind has more. {has}"
                ))
                .help(format!(
                    "add `{name}` to `{bound}` so that every type extending it has one, or use one of the members above"
                ))
        }
        None => diagnostic
            .note(format!(
                "`{variable}` stands for any type at all, so no field or function is sure to be there."
            ))
            .help(format!(
                "limit it to a type that has `{name}`: `{variable} extends YourType`"
            )),
    }
}

/// E0323: two `self` functions taking one name on one type, where at
/// least one of them is written `self: $E extends Entity`.
pub(crate) fn generic_self_twice(
    file: FileId,
    at: Range<usize>,
    name: &str,
    type_name: &str,
    first: (FileId, Range<usize>),
) -> Diagnostic {
    Diagnostic::error(
        "E0323",
        format!("`{type_name}` has two `self` functions named `{name}`"),
    )
    .primary(span(file, at), format!("a second `{name}` for `{type_name}`"))
    .secondary(span(first.0, first.1), format!("the first `{name}`"))
    .note(format!(
        "A `self` function written `self: {type_name}` or `self: $E extends {type_name}` gives `{type_name}` a function with that name either way. With two of them, `value.{name}()` could mean either one."
    ))
    .help("give one of them another name")
}

/// E0324: a `self` function whose type doesn't match the requirement it
/// provides.
pub(crate) fn requirement_mismatch(
    file: FileId,
    at: Range<usize>,
    name: &str,
    type_name: &str,
    wanted: &str,
    have: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0324",
        format!("`{name}` doesn't have the type `{type_name}` requires"),
    )
    .primary(span(file, at), format!("this is `{have}`"))
    .note(format!("`{type_name}` requires `{name}` to be `{wanted}`, so code calling it through any `{type_name}` gets what it expects."))
    .help(format!("make `{name}` `{wanted}`"))
}

/// E0324 again: a `self` function where a getter is required, or a
/// getter where a `self` function is.
pub(crate) fn requirement_kind(
    file: FileId,
    at: Range<usize>,
    name: &str,
    requiring: &str,
    type_name: &str,
    wants_getter: bool,
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0324",
        format!("`{name}` doesn't have the type `{requiring}` requires"),
    );
    if wants_getter {
        diagnostic
            .primary(span(file, at), "a `self` function")
            .note(format!("`{requiring}` requires a getter, read without `()` (`value.{name}`), so code reading it through any `{requiring}` gets what it expects."))
            .help(format!("declare it in `{type_name}`'s body: `getter {name}: … = (self) => …`"))
    } else {
        diagnostic
            .primary(span(file, at), "a getter")
            .note(format!("`{requiring}` requires a `self` function, called with `()` (`value.{name}()`), so code calling it through any `{requiring}` gets what it expects."))
            .help(format!("declare it as a `self` function: `constant {name} = (self: {type_name}, …) => …;`"))
    }
}

/// E0324 again: a provider whose `self` is `mutable` where the
/// requirement's isn't, or the other way round.
pub(crate) fn requirement_mutability(
    file: FileId,
    at: Range<usize>,
    name: &str,
    type_name: &str,
    required_mutable: bool,
) -> Diagnostic {
    let (have, help) = if required_mutable {
        (
            "this doesn't change its `self`",
            format!("declare its `self` as `mutable`, as `{type_name}` does"),
        )
    } else {
        (
            "this changes its `self`",
            format!("remove `mutable` from its `self`, as `{type_name}` has it"),
        )
    };
    Diagnostic::error(
        "E0324",
        format!("`{name}` doesn't have the type `{type_name}` requires"),
    )
    .primary(span(file, at), have)
    .note(format!("Whether `{name}` changes its `self` is part of its type: code calling it through any `{type_name}` has to know whether the value it holds changes."))
    .help(help)
}

/// What E0325 looked for.
pub(crate) enum Lookup {
    /// A member of a record type declared in the program.
    Record,
    /// A member of an anonymous record type, which has no declaration
    /// to add one to.
    Anonymous,
    /// A member of a built-in or standard-library type, with what
    /// the name means in other languages when it's a known habit.
    BuiltIn(Option<crate::builtins::ForeignMember>),
    /// A field, which is all a pattern or a literal key can name.
    Field,
    /// A function called on a built-in or standard-library type itself,
    /// such as `Json.parsee(text)`.
    Associated,
    /// A member of a standard-library type by the name it had before it
    /// was renamed, with the name it has now.
    Renamed(&'static str),
    /// A member of what a value still being built ends in, named: a
    /// `Routes`' `dispatch`, which the `Router` its `finish()` makes has.
    Unfinished { building: String, made: String },
}

/// E0325: no field, property or function by that name.
/// E0431: a `Json` looked up with a key that is neither a member's name
/// nor an item's position.
pub(crate) fn json_key(file: FileId, at: Range<usize>, base: &str, found: &str) -> Diagnostic {
    Diagnostic::error(
        "E0431",
        format!("a `Json` is looked up with a `string` or an `integer`, not a `{found}`"),
    )
    .primary(span(file, at), format!("this is `{found}`"))
    .note("A `string` names an object's member, and an `integer` is an array item's position, from 0.")
    .help(format!(
        "look up a member with `{base}['name']`, or an item with `{base}[0]`"
    ))
}

/// E0325 on a `Json`: `payload.user`, or a function it had before its
/// members were looked up with brackets. `fix` replaces the whole read
/// or call with its bracket or `readAs` form.
pub(crate) fn json_member(
    file: FileId,
    at: Range<usize>,
    base: &str,
    name: &str,
    called: bool,
    fix: Option<(Range<usize>, String)>,
) -> Diagnostic {
    let (message, note) = match name {
        "get" if called => (
            "`Json` has no function `get`: a JSON member is looked up with `[ ]`".to_string(),
            "`[ ]` gives the member as `Json | null`: `null` when there's no such member.".to_string(),
        ),
        "at" if called => (
            "`Json` has no function `at`: a JSON item is looked up with `[ ]`".to_string(),
            "`[ ]` with a position from 0 gives the item as `Json | null`: `null` when there's no such item.".to_string(),
        ),
        "asMap" if called => (
            "`Json` has no function `asMap`: an object's member names are its `keys`".to_string(),
            "`keys` gives the names as `string[] | null`, `null` when the value isn't an object, and `[ ]` looks each one up.".to_string(),
        ),
        "asString" | "asDecimal" | "asBoolean" | "asArray" if called => (
            format!("`Json` has no function `{name}`: a JSON value is read with `readAs`"),
            "`readAs(T)` gives the value as a `T`, or `null` when it isn't one: `readAs(string)`, `readAs(decimal)`, `readAs(Json[])`, or a type of your own.".to_string(),
        ),
        "as" if called => (
            "`Json` has no function `as`".to_string(),
            crate::builtins::renamed_note("as", "readAs"),
        ),
        _ if called => (
            format!("`Json` has no function `{name}`"),
            "What `Json` has: `[ ]` to look up a member or an item, `readAs(T)` to read a value as a type, `keys` for an object's member names, and `isNull`.".to_string(),
        ),
        _ => (
            format!("`Json` has no member `{name}`: a JSON member is looked up with `[ ]`"),
            format!("`{base}` is a `Json`, which can be any JSON value, so its members aren't known until the program runs. `[ ]` gives a member as `Json | null`."),
        ),
    };
    let diagnostic = Diagnostic::error("E0325", message)
        .primary(span(file, at), "not a member of `Json`")
        .note(note);
    match (name, fix) {
        (_, Some((range, text))) => {
            // `get`, `at`, `as` and the `as…` functions did what the new form
            // does; a field read becomes a lookup, which may miss.
            let applicability = if called {
                Applicability::Mechanical
            } else {
                Applicability::NeedsReview
            };
            diagnostic.suggest(
                format!("write `{text}`"),
                [Edit::replace(span(file, range), text.clone())],
                applicability,
            )
        }
        ("asMap", None) => diagnostic.help(format!(
            "use `{base}.keys` for the member names, and look each one up with `{base}[…]`"
        )),
        (_, None) => diagnostic.help(format!(
            "look a member up with `{base}['{name}']`, or read the value as the type you expect, such as `{base}.readAs(string)`"
        )),
    }
}

/// E0325 for `items.count(argument)` on an array: the count of the items
/// a test keeps is `filter(test).length`. `call` is the whole call and
/// `items` its receiver as written; `function` says the argument is a
/// function, so it's the test.
pub(crate) fn count_with_argument(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    (call, items): (Range<usize>, &str),
    (argument, function): (&str, bool),
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0325",
        format!("`{type_name}` has no function `count`: count the items a test keeps with `filter(…).length`"),
    )
    .primary(span(file, at), format!("not a function of `{type_name}`"))
    .note("`filter` keeps the items its function returns `true` for, and `length` says how many there are. To count all the items, use `length` alone.");
    let counted = format!("{items}.filter({argument}).length");
    if function {
        return diagnostic.suggest(
            format!("write `{counted}`"),
            [Edit::replace(span(file, call), counted.clone())],
            Applicability::NeedsReview,
        );
    }
    // `list.count(value)` is Python's: the items equal to it.
    let counted = format!("{items}.filter((item) => item == {argument}).length");
    diagnostic.suggest(
        format!("to count the items equal to `{argument}`, write `{counted}`"),
        [Edit::replace(span(file, call), counted.clone())],
        Applicability::NeedsReview,
    )
}

pub(crate) fn unknown_member(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    name: &str,
    known: &[String],
    lookup: Lookup,
) -> Diagnostic {
    let fields_only = matches!(lookup, Lookup::Field);
    let (message, label) = if fields_only {
        (
            format!("`{type_name}` has no field `{name}`"),
            format!("not a field of `{type_name}`"),
        )
    } else {
        (
            format!("`{type_name}` has no field, property, or function `{name}`"),
            format!("not a member of `{type_name}`"),
        )
    };
    let diagnostic = Diagnostic::error("E0325", message).primary(span(file, at.clone()), label);
    // The type that `finish()` makes has the member, so the fix is to call
    // `finish()`.
    if let Lookup::Unfinished { building, made } = &lookup {
        return diagnostic
            .note(format!(
                "A `{building}` is still being built. `{name}` belongs to the `{made}` that `finish()` makes from it, when it's complete."
            ))
            .suggest(
                format!("finish it first: `.finish().{name}`"),
                [Edit::insert(span(file, at.start..at.start), "finish().")],
                Applicability::NeedsReview,
            );
    }
    // The new name is the answer: the rest of the list would hide it.
    if let Lookup::Renamed(new) = lookup {
        return diagnostic
            .note(crate::builtins::renamed_note(name, new))
            .suggest(
                format!("write `{new}`"),
                [Edit::replace(span(file, at), new)],
                Applicability::Mechanical,
            );
    }
    let diagnostic = if known.is_empty() {
        diagnostic.note(if fields_only {
            format!("`{type_name}` has no fields.")
        } else {
            format!("`{type_name}` has no fields, properties, or functions to use.")
        })
    } else {
        diagnostic.note(format!(
            "{} {}.",
            if fields_only {
                String::from("Its fields are")
            } else {
                format!("What `{type_name}` has:")
            },
            known
                .iter()
                .map(|k| format!("`{k}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ))
    };
    if let Lookup::BuiltIn(Some(habit)) = &lookup {
        let diagnostic = diagnostic.note(habit.note);
        return match habit.replacement {
            Some(replacement) => diagnostic.suggest(
                format!("use `{replacement}`"),
                [Edit::replace(span(file, at), replacement)],
                Applicability::NeedsReview,
            ),
            None => diagnostic.help(habit.help),
        };
    }
    if let Some(close) = known.iter().find(|k| close_member(k, name)) {
        return diagnostic.suggest(
            format!("did you mean `{close}`?"),
            [Edit::replace(span(file, at), close.clone())],
            Applicability::NeedsReview,
        );
    }
    match lookup {
        Lookup::Field => {
            diagnostic.help("use one of its fields, or add the field to the type's declaration")
        }
        Lookup::BuiltIn(_) => diagnostic.help(format!(
            "use one of these, or pass the value to a function of your own: `{name}(value)`"
        )),
        Lookup::Record => diagnostic.help(format!(
            "declare `{name}` in `{type_name}`'s file, or use a member that exists"
        )),
        Lookup::Associated => diagnostic.help(format!(
            "use one of these, or declare `{name}` as a function in your own file"
        )),
        Lookup::Renamed(_) | Lookup::Unfinished { .. } => unreachable!("answered above"),
        Lookup::Anonymous => diagnostic.help(format!(
            "use one of these, or add `{name}` to the braces where this record's type is written"
        )),
    }
}

/// E0325 for a member that a type extending the value's has:
/// `failed.status` where `failed` is an `Error` and `status` is
/// `HttpError`'s. The value may not be one, so it has to be checked first.
pub(crate) fn member_of_subtype(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    name: &str,
    known: &[String],
    (subtypes, is_function): (&[String], bool),
    receiver: Option<&str>,
) -> Diagnostic {
    let subtype = subtypes.first().map_or("", String::as_str);
    let on = match subtypes {
        [one] => format!("`{one}`, which extends `{type_name}`, and this value may not be one"),
        many => {
            let (last, rest) = many.split_last().expect("at least one subtype");
            let rest: Vec<String> = rest.iter().map(|s| format!("`{s}`")).collect();
            let none = if rest.len() == 1 {
                "neither"
            } else {
                "none of them"
            };
            format!(
                "{} and `{last}`, which extend `{type_name}`, and this value may be {none}",
                rest.join(", ")
            )
        }
    };
    let listed = known
        .iter()
        .map(|k| format!("`{k}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let has = if known.is_empty() {
        format!("`{type_name}` itself has nothing to use.")
    } else {
        format!("What every `{type_name}` has: {listed}.")
    };
    let read = if is_function {
        format!("{name}()")
    } else {
        name.to_string()
    };
    let binding = subtype
        .chars()
        .next()
        .map(|c| c.to_ascii_lowercase())
        .unwrap_or('x');
    Diagnostic::error(
        "E0325",
        format!("`{type_name}` has no field, property, or function `{name}`"),
    )
    .primary(span(file, at), format!("only some `{type_name}`s have it"))
    .note(format!(
        "`{name}` is on {on}. {has}"
    ))
    .help(match receiver {
        // A constant or parameter is the narrower type where a test for
        // it passed.
        Some(name) => format!(
            "test it first, and `{name}` has the type `{subtype}` where the test passed: `if ({name} is {subtype}) {{ … {name}.{read} … }}`"
        ),
        None => format!(
            "check that it is one first, in a `match` arm for that type: `{binding}: {subtype} => {binding}.{read}`"
        ),
    })
}

/// Whether the member `known` is a near miss for the unknown `name`: a
/// close spelling, or a longer name it starts (`toUpper` for
/// `toUpperCase`), but never its opposite (`get` for `set`).
fn close_member(known: &str, name: &str) -> bool {
    const OPPOSITES: &[(&str, &str)] = &[("get", "set"), ("set", "get")];
    if OPPOSITES.contains(&(name, known)) {
        return false;
    }
    crate::collect::close_enough(known, name)
        || (name.chars().count() >= 4 && known.starts_with(name) && known != name)
}

/// E0326: a type used for a failure that isn't an error type. `named`
/// when it's a record type of the project, which can be made one;
/// otherwise `example` shows an error type in its place.
pub(crate) fn not_an_error_type(
    file: FileId,
    at: Range<usize>,
    shown: &str,
    named: bool,
    example: &str,
) -> Diagnostic {
    let diagnostic = Diagnostic::error("E0326", format!("`{shown}` isn't an error type"))
        .primary(span(file, at), format!("`{shown}` doesn't extend `Error`"))
        .note("A `Result`'s failure holds a value of an error type: one that extends the built-in `Error`, so it has a `message`.");
    if named {
        diagnostic.help(format!(
            "make `{shown}` an error type: `type {shown} extends Error = {{ …, getter message: string = (self) => … }};`, or use `SimpleError` from `@skate.errors`"
        ))
    } else {
        diagnostic.help(format!(
            "use an error type here, such as `SimpleError` from `@skate.errors`: `{example}`"
        ))
    }
}

/// E0409: a `self` function or associated function that isn't exported.
pub(crate) fn not_exported(
    file: FileId,
    at: Range<usize>,
    name: &str,
    declared: (FileId, Range<usize>),
) -> Diagnostic {
    Diagnostic::error("E0409", format!("`{name}` isn't exported, so it can't be used from this file"))
        .primary(span(file, at), "used from another file")
        .secondary(span(declared.0, declared.1), "declared without `export`")
        .note("In other files, the values of a type have only the functions that are exported. The others are for the type's own file.")
        .help("add `export` to its declaration, or call an exported function instead")
}

/// E0510: a `mutable self` function called on something that isn't a
/// variable.
pub(crate) fn not_on_a_place(
    file: FileId,
    at: Range<usize>,
    name: &str,
    value: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0510",
        format!("`{name}` changes the value it's called on, so it needs a variable"),
    )
    .primary(span(file, at), "not a variable")
    .note("A `mutable self` function writes its result back to where the value came from: a `mutable` binding, or a field of one.")
    .help(format!("store it first: `mutable value = {value}; value.{name}(…);`"))
}

/// E0511: `ok(…)` with nothing saying what error type it has.
/// `binding` is the declaration the `ok(…)` is the value of, as its
/// keyword and name, so the help annotates the reader's own.
pub(crate) fn ok_needs_type(
    file: FileId,
    at: Range<usize>,
    value: &str,
    binding: Option<(&str, &str)>,
) -> Diagnostic {
    let (keyword, name) = binding.unwrap_or(("constant", "result"));
    Diagnostic::error("E0511", "can't tell what error type this `Result` has")
        .primary(span(file, at), "`ok(…)` with no error type")
        .note("`ok(value)` takes its error type from where it goes, such as a return type, a parameter, or an annotation. Here nothing says which errors this `Result` can hold.")
        .help(format!("annotate where it's stored: `{keyword} {name}: Result<{value}, SomeError> = …;`, naming the errors it can hold"))
}

/// E0513: `fail` or `try` in a function that doesn't return a `Result`.
pub(crate) fn cannot_fail(
    file: FileId,
    at: Range<usize>,
    what: &str,
    returns: &str,
    ret: Option<Range<usize>>,
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0513",
        format!("`{what}` needs a function that returns a `Result`"),
    )
    .primary(span(file, at), format!("this function returns `{returns}`"))
    .note(format!("`{what}` passes a failure to the caller, so the function's return type says it can fail: `Result<{returns}, …>`."));
    match ret {
        Some(range) => diagnostic.suggest(
            "make the function return a `Result`",
            [Edit::replace(
                span(file, range),
                format!("Result<{returns}, …>"),
            )],
            Applicability::NeedsReview,
        ),
        None => diagnostic
            .help("handle the failure here instead, with `.catch((error) => …)` or `?? return …`"),
    }
}

/// E0513 again, for `try` or `fail` in a default: nothing it runs in
/// expects a failure.
pub(crate) fn default_cannot_fail(
    file: FileId,
    at: Range<usize>,
    what: &str,
    name: &str,
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0513",
        format!("the default for `{name}` can't fail, so `{what}` has nowhere to pass a failure"),
    )
    .primary(span(file, at), "a failure here would have nowhere to go")
    .note("A default runs wherever its value is left out, and none of those places expects a failure from it.");
    if what == "try" {
        diagnostic.help(format!("say what to use when it fails, with `??` instead of `try`, or leave the default off and give `{name}` a value wherever it's left out"))
    } else {
        diagnostic.help(format!(
            "leave the default off, and give `{name}` a value wherever it's left out"
        ))
    }
}

/// E0514: `try` passing on errors the function doesn't declare; `text`
/// is the value `try` is applied to.
pub(crate) fn errors_not_covered(
    file: FileId,
    at: Range<usize>,
    missing: &[String],
    declared: &str,
    fix: Option<(Range<usize>, String)>,
    text: &str,
) -> Diagnostic {
    let list = listed(missing);
    let diagnostic = Diagnostic::error(
        "E0514",
        format!("`try` would pass on {list}, which this function can't return"),
    )
    .primary(span(file, at), format!("can fail with {list}"))
    .note(format!("`try` passes a failure to the caller only if the function's error type includes it. This function's is `{declared}`."));
    // The help renders before the suggestion, so it comes first.
    let add = format!("add {list} to the return type");
    let handle = format!("handle the failure here: `{text}.catch((error) => …)`");
    match fix {
        Some((range, fixed)) => diagnostic.help(handle).suggest(
            format!("or {add}"),
            [Edit::replace(span(file, range), fixed)],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help(format!("{handle}, or {add}")),
    }
}

/// E0515: `try` on a value that isn't a `Result`.
pub(crate) fn not_a_result(
    file: FileId,
    at: Range<usize>,
    found: &str,
    keyword: Range<usize>,
) -> Diagnostic {
    Diagnostic::error("E0515", format!("`try` needs a `Result`, found `{found}`"))
        .primary(span(file, at), format!("this is `{found}`, which can't fail"))
        .note("`try` takes the value of a `Result` that succeeded, and passes a failure on. A value that isn't a `Result` has no failure to pass on.")
        .suggest(
            "remove `try`",
            [Edit::delete(span(file, keyword))],
            Applicability::Mechanical,
        )
}

/// E0516: a value fallback for a failed `Result`.
pub(crate) fn value_fallback(file: FileId, at: Range<usize>, left: &str) -> Diagnostic {
    Diagnostic::error("E0516", "a failed `Result` can't fall back to a value with `??`")
        .primary(span(file, at), "a value")
        .note("On a `Result`, the right of `??` decides what happens to a failure: `return`, `fail`, `continue`, `break`, or a call that never returns. Replacing a failure with a value drops the error silently, so write that with `.catch`.")
        .help(format!("write `{left}.catch((error) => ok(…))`, or `?? return …`"))
}

/// E0517: a bare value returned from a `Result` function.
pub(crate) fn bare_value(file: FileId, at: Range<usize>, expected: &str, text: &str) -> Diagnostic {
    Diagnostic::error("E0517", format!("expected `{expected}`, found a value that isn't wrapped"))
        .primary(span(file, at.clone()), "a plain value")
        .note("A `Result` is built explicitly: `ok(value)` for success, `fail error` or `failure(error)` for failure. Nothing is wrapped implicitly.")
        .suggest(
            "wrap it in `ok(…)`",
            [Edit::replace(span(file, at), format!("ok({text})"))],
            Applicability::Mechanical,
        )
}

/// E0518: a `Result` that nothing looks at.
pub(crate) fn unused_result(file: FileId, at: Range<usize>, ty: &str, text: &str) -> Diagnostic {
    Diagnostic::error("E0518", format!("this `{ty}` is ignored, so a failure would go unnoticed"))
        .primary(span(file, at), "result not used")
        .note("A function that can fail returns a `Result`, and its failure is handled or passed on, never dropped.")
        .help(format!("pass the failure on with `try {text}`, handle it with `.catch((error) => …)`, or decide with `?? return …`"))
}

/// E0327: `for` over a value that can't be iterated.
/// `hookable` when it's a record type of the project, which can be
/// given an `@iterate` hook.
pub(crate) fn not_iterable(
    file: FileId,
    at: Range<usize>,
    found: &str,
    hookable: bool,
) -> Diagnostic {
    let diagnostic = Diagnostic::error("E0327", format!("a `for` loop can't go through `{found}`"))
        .primary(span(file, at), format!("this is `{found}`"))
        .note("`for` goes through arrays, `Map`s (as `{ key, value }` records), `Set`s, `Iterator`s, and values of types with an `@iterate` hook, which it calls.");
    if hookable {
        diagnostic.help(format!("loop over a collection, or give `{found}` an `@iterate` hook in its own file: `export constant @iterate = (self: {found}): Iterator<…> => …;`"))
    } else {
        diagnostic.help("loop over a collection, such as an array or a `Map`")
    }
}

/// E0311 for a user type: no operator hook for these operands.
pub(crate) fn no_operator_hook(
    file: FileId,
    at: Range<usize>,
    hook: &str,
    symbol: &str,
    operands: &[String],
    owner: &str,
) -> Diagnostic {
    let (message, label, params) = match operands {
        [one] => (
            format!("`{symbol}` can't be used with `{one}`"),
            format!("`{symbol}` on `{one}`"),
            format!("(value: {one})"),
        ),
        [left, right, ..] => (
            format!("`{symbol}` can't be used with `{left}` and `{right}`"),
            format!("`{left}` {symbol} `{right}`"),
            format!("(left: {left}, right: {right})"),
        ),
        [] => (String::new(), String::new(), String::new()),
    };
    let ret = if hook == "@compare" {
        "'less' | 'equal' | 'greater'"
    } else {
        owner
    };
    Diagnostic::error("E0311", message)
        .primary(span(file, at), label)
        .note(format!(
            "An operator works on a record type through the type's `{hook}` hook, and there's none for {}.",
            if operands.len() == 1 { "this operand" } else { "these operands" }
        ))
        .help(format!(
            "declare the hook in `{owner}`'s file: `export constant {hook} = {params}: {ret} => …;`"
        ))
}

/// E0328: `==` on values that hold functions or iterators.
pub(crate) fn not_comparable(
    file: FileId,
    at: Range<usize>,
    op: &str,
    whole: &str,
    part: &str,
    null_test: Option<&str>,
) -> Diagnostic {
    // A type variable reaches here only when it has no constraint: a
    // bound one is as comparable as its bound, so the part named would be
    // the bound's own function or `Iterator`.
    let variable = part.starts_with('$');
    let why = if variable {
        "a type variable with no `extends` stands for any type, including functions and iterators, so its values may not be comparable"
    } else if part.starts_with("Iterator") {
        "iterators can't be compared: an iterator is read once, so comparing two would use them up"
    } else {
        "functions can't be compared: a program can't tell whether two of them do the same thing"
    };
    let label = if whole == part {
        "can't be compared".to_string()
    } else {
        format!("holds `{part}`, which can't be compared")
    };
    Diagnostic::error(
        "E0328",
        format!("values of `{whole}` can't be compared with `{op}`"),
    )
    .primary(span(file, at), label)
    .note(format!(
        "`==` and `!=` compare values part by part, and {why}."
    ))
    .help(if let Some(value) = null_test {
        // Comparing with `null` only asks whether it's there, which `is`
        // answers for any type, and narrows `value` where it passes.
        if op == "==" {
            format!("test for `null` with `is`, which works on any value: `{value} is null`")
        } else {
            format!("test for `null` with `is`, which works on any value: `({value} is null) == false`")
        }
    } else if variable {
        "limit the variable with `extends`, such as `$Item extends Data` for plain data, or compare a part of it you can name".to_string()
    } else if whole != part {
        "compare the parts that can be compared, such as an `id` field".to_string()
    } else if part.starts_with("Iterator") {
        "go through the items with a `for` loop and compare them one by one".to_string()
    } else {
        "compare what the functions produce, or give the values an identity to compare (an `id` or a name)".to_string()
    })
}

/// E0330: a record indexed with a key that isn't a literal.
pub(crate) fn dynamic_key(file: FileId, at: Range<usize>, ty: &str, how: &str) -> Diagnostic {
    Diagnostic::error(
        "E0330",
        format!("`{ty}` can only be read with a key written out in the code"),
    )
    .primary(span(file, at), "this key is only known when the program runs")
    .note(format!("{}{}.", how[..1].to_uppercase(), &how[1..]))
    .help("write the key out, as in `['name']`, or use a `Map` for keys only known when the program runs")
}

/// E0332: `[ ]` on a value that has no keys.
pub(crate) fn not_indexable(
    file: FileId,
    at: Range<usize>,
    ty: &str,
    how: &str,
    named: bool,
    null_safe: Option<usize>,
) -> Diagnostic {
    // A value that may be `null`: `?.[` reads it when it isn't.
    if let Some(bracket) = null_safe {
        return Diagnostic::error("E0332", format!("`{ty}` can't be indexed with `[ ]`: it may be `null`"))
            .primary(span(file, at), format!("this is `{ty}`"))
            .note("`null` has no keys. `x?.[key]` reads the key when `x` isn't `null`, and is `null` when it is.")
            .suggest(
                "read it with `?.[`",
                [Edit::insert(span(file, bracket..bracket), "?.")],
                Applicability::Mechanical,
            );
    }
    let (note, help) = if how == "[ ] =" && ty == "bytes" {
        (
            "`bytes` is a value, not a buffer: it never changes in place. So any number of callers can read the same body without copying it.",
            "build new bytes instead, with `slice` and `+`: `data.slice(0, at) + replacement + data.slice(at + 1)`".to_string(),
        )
    } else if how == "[ ] =" {
        (
            "Writing `x[key] = value` works on arrays, `Map`s, records (with a literal key), and record types with an `@set` hook, which it calls.",
            if named {
                format!(
                    "give `{ty}` an `@set` hook in its own file: `export constant @set = (self: mutable {ty}, key: Key, value: Value): void => …;`"
                )
            } else {
                "write into a collection, or build a new value".to_string()
            },
        )
    } else {
        (
            "`[ ]` reads from arrays, `Map`s, records (with a literal key), and record types with a `@get` hook, which it calls.",
            if named {
                format!(
                    "give `{ty}` a `@get` hook in its own file: `export constant @get = (self: {ty}, key: Key): Result<Value, MissingKey> => …;`"
                )
            } else {
                "read from a collection instead".to_string()
            },
        )
    };
    let message = if how == "[ ] =" {
        format!("`{ty}` can't be written to with `x[key] = …`")
    } else {
        format!("`{ty}` can't be indexed with `[ ]`")
    };
    Diagnostic::error("E0332", message)
        .primary(span(file, at), format!("this is `{ty}`"))
        .note(note)
        .help(help)
}

/// E0333: `TargetType(value)` with no conversion between the types.
pub(crate) fn no_conversion(
    file: FileId,
    at: Range<usize>,
    found: &str,
    target: &str,
) -> Diagnostic {
    let help = match target {
        "string" | "Text" => "put the value in a template: `` `{value}` ``".to_string(),
        "Map" => {
            "pass a record for text keys, `Map({ apple: 1.20 })`. For keys of another type, start from `Map()` and add the entries with `set`"
                .to_string()
        }
        "Set" => "pass an array or another collection, `Set([1, 2, 3])`".to_string(),
        _ if found == "string" => format!(
            "read a number from text with `integer.parse(text)` or `decimal.parse(text)`, which return a `Result`, not `{target}(…)`"
        ),
        _ => format!(
            "convert from a number type, or write a function that makes {} from {}",
            a_value(target),
            a_value(found)
        ),
    };
    Diagnostic::error("E0333", format!("there's no conversion from `{found}` to `{target}`"))
        .primary(span(file, at), format!("`{found}` to `{target}`"))
        .note("`TargetType(value)` converts between built-in types where the language defines how: between number types, into a `Map` from a record, and into a `Set` from any collection. Other conversions are named functions.")
        .help(help)
}

/// E0311 on a type variable: its constraint doesn't name the hook.
#[allow(clippy::too_many_arguments)]
pub(crate) fn unconstrained_operator(
    file: FileId,
    at: Range<usize>,
    hook: &str,
    symbol: &str,
    left: &str,
    right: &str,
    var: &str,
    same: bool,
) -> Diagnostic {
    let message = if hook == "@negate" {
        format!("`-` can't be used with `{var}`")
    } else {
        format!("`{symbol}` can't be used with `{left}` and `{right}`")
    };
    let diagnostic = Diagnostic::error("E0311", message)
        .primary(span(file, at), format!("`{var}` is a type variable"));
    if same {
        diagnostic
            .note(format!("`{var}` can be any type unless an `extends` after it says otherwise, so `{symbol}` works on it only if that `extends` names `{hook}`."))
            .help(format!("add it where `{var}` is first written: `{var} extends {{ {hook} }}`"))
    } else {
        diagnostic
            .note("A hook on a type variable takes two values of that type and returns one. Here, the operands' types differ.")
            .help("make both operands the type variable's type")
    }
}

/// E0416: a type argument that doesn't satisfy its constraint.
///
/// The variable is often one the reader never wrote: `$Row` belongs to
/// `db.all`, and all they did was pass a type. So the headline says what
/// went wrong in terms of the function and their own type, and only a
/// constraint someone has to read to fix it is spelled out.
pub(crate) fn unsatisfied(
    file: FileId,
    at: Range<usize>,
    actual: &str,
    var: &str,
    constraint: &str,
    problem: &str,
    function: &str,
) -> Diagnostic {
    if constraint == "Data" {
        return not_data(
            file,
            at,
            actual,
            problem,
            format!("`{function}` only works with plain data, and `{actual}` isn't plain data"),
        );
    }
    // A native builds a value of the type from the bound's fields alone.
    if let Some(extra) = problem.strip_prefix("has fields of its own (") {
        let fields = extra.split(')').next().unwrap_or("");
        return Diagnostic::error(
            "E0416",
            format!("`{function}` can't build an `{actual}`: it has fields of its own"),
        )
        .primary(span(file, at), format!("`{actual}` has {fields}"))
        .note(format!(
            "`{function}` builds the `{actual}` itself when it fails, and it can fill in only the fields that every `{constraint}` has. A field that `{actual}` adds would have no value."
        ))
        .help(format!(
            "pass `{constraint}` or a subtype that adds no fields, or catch the failure and build your own error from its `issues`"
        ));
    }
    let lacks_hook = problem.starts_with("has no");
    let limit = if constraint.starts_with('{') || lacks_hook {
        format!("types that have what `{constraint}` lists")
    } else {
        format!("`{constraint}` and the types that extend it")
    };
    let problem = if lacks_hook {
        problem.to_string()
    } else {
        format!("it isn't a `{constraint}`")
    };
    let problem = problem.strip_prefix("it ").unwrap_or(&problem);
    Diagnostic::error(
        "E0416",
        format!("`{function}` can't be used with `{actual}`: it {problem}"),
    )
    .primary(span(file, at), format!("`{actual}` is used here"))
    .note(format!(
        "`{function}` is declared with `{var} extends {constraint}`. `{var}` stands for the type you call it with, and `extends` limits that to {limit}, so the function can rely on what they have."
    ))
    .help(if lacks_hook {
        format!(
            "pass a value of a type that has it; if `{actual}` is your own type, declare what's missing in its file, such as `export constant @add = (left: {actual}, right: {actual}): {actual} => …;` for `+`"
        )
    } else {
        format!(
            "pass a `{constraint}`, or a value of a type declared to extend it: `type Yours extends {constraint} = {{ … }};`"
        )
    })
}

/// E0416 for a value that isn't plain data, under `headline`. `problem`
/// is what the check found: "isn't plain data: " and why.
fn not_data(
    file: FileId,
    at: Range<usize>,
    actual: &str,
    problem: &str,
    headline: String,
) -> Diagnostic {
    let detail = problem
        .strip_prefix("isn't plain data: ")
        .unwrap_or(problem);
    let items = detail
        .strip_prefix('`')
        .and_then(|rest| rest.split_once("` is "))
        .filter(|(path, _)| path.chars().all(|c| c == '[' || c == ']'));
    let built_in = format!("a `{actual}`, which is built into Skate");
    let values = detail
        .strip_prefix("`[…]` is ")
        .filter(|_| !actual.ends_with("[]"));
    let detail = if let Some(what) = values {
        format!("Each value of `{actual}` is {what}")
    } else if let Some((_, what)) = items {
        format!("Each item of `{actual}` is {what}")
    } else if let Some(why) = detail.strip_prefix(built_in.as_str()) {
        format!("`{actual}` is built into Skate{why}")
    } else if let Some(why) = detail
        .strip_prefix(format!("a `{actual}`, which ").as_str())
        .or_else(|| detail.strip_prefix(format!("an `{actual}`, which ").as_str()))
    {
        // The type itself, not a field of it: "`Duration` can't be
        // read", not "`Duration` is a `Duration`, which can't".
        format!("`{actual}` {why}")
    } else if detail.starts_with('`') && detail.contains("` is ") {
        detail.to_string()
    } else {
        format!("`{actual}` is {detail}")
    };
    Diagnostic::error("E0416", headline)
        .primary(span(file, at), format!("`{actual}` is used here"))
        .note(format!(
            "Plain data is what can be written as text and read back: numbers, strings, booleans, `null`, and arrays, unions, and records of those. For JSON and TOML, a `Map` with `string` keys is plain data too. {detail}."
        ))
        .help(not_data_fix(actual, problem))
}

/// E0416: a JSON `<script>`'s body given a value that isn't plain data.
pub(crate) fn not_data_in_json_script(
    file: FileId,
    at: Range<usize>,
    actual: &str,
    problem: &str,
) -> Diagnostic {
    not_data(
        file,
        at,
        actual,
        problem,
        format!("a JSON `<script>` is written from plain data, and `{actual}` isn't plain data"),
    )
}

/// E0635: a placeholder as a JSON `<script>`'s body.
pub(crate) fn placeholder_in_json_script(
    file: FileId,
    at: Range<usize>,
    written: &str,
    name: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0635",
        format!("the placeholder `{written}` can't be the body of a JSON `<script>`"),
    )
    .primary(span(file, at), "a placeholder, filled later")
    .note("The body is JSON made from a value of plain data. An interpolation has that value when the template is built, but a placeholder is filled later, with text.")
    .help(format!(
        "write an interpolation, `{{{name}}}`, and give the function that builds this template a `{name}` parameter"
    ))
}

/// How to get past E0416 on `Data`, for each thing that keeps a type from
/// being plain data.
fn not_data_fix(actual: &str, problem: &str) -> String {
    // A built-in type has no fields to mirror, so the row-type advice would
    // send the reader looking for some. Only the whole type being one gets
    // this; a *field* holding one is a record that can be written without
    // it, which the row-type advice does cover.
    if problem.starts_with(&format!(
        "isn't plain data: a `{actual}`, which is built into Skate"
    )) {
        format!("read the values you want out of the `{actual}` and pass those")
    } else if problem.contains("is private to its own file") {
        // Only the type's own file can write or build one, so a function
        // there decides what is sent or read.
        String::from(
            "export a function from the type's own file that gives the plain data to send, or builds the value from what arrives",
        )
    } else if problem.contains("which is never written out") {
        // A `Secret` field: leave it out, or reveal it into a plain field
        // where it really has to leave.
        format!(
            "encode a type without the `Secret` field. If the value really has to be sent, encode a type with a plain field instead, and set that field from `.reveal()`. `{actual}` itself keeps the `Secret`"
        )
    } else if problem.contains("JSON names an object's members with strings")
        || problem.contains("TOML names a table's keys with strings")
    {
        String::from("give the `Map` `string` keys, and convert each key where you use it")
    } else if problem.contains("which a database column can't hold") {
        String::from(
            "keep it in a `string` column as JSON text: write it with `Json.encode`, and read it back with `Json.decode`",
        )
    } else if problem.contains("the names to read are a record type's fields") {
        String::from("use a record type with a field for each name you expect")
    } else if problem.contains("plain data only to JSON's and TOML's own functions") {
        String::from(
            "pass the `Map` to `Json.encode`, `Json.decode`, or `Toml.decode` directly, or use a record type with a field for each key",
        )
    } else if problem.starts_with("isn't plain data: `[…]` is ") {
        String::from("give the `Map` values that are plain data")
    } else if problem.contains("a value stored as JSON is text") {
        String::from(
            "read the reply as a `string`, and pass that to `Json.decode` with the type the JSON holds",
        )
    } else if problem.contains("a `Json`, which can't be read from TOML") {
        String::from(
            "give the field the type of what the TOML holds there: a record type for a table, an array for an array",
        )
    } else if problem.contains("can't be read from a Redis reply") {
        // The number is in the reply and its unit in the command, so the
        // conversion is the program's to write, next to the command.
        let (shown, from) = if problem.contains("a `Timestamp`") {
            ("Timestamp", "fromSeconds")
        } else {
            ("Duration", "fromMilliseconds")
        };
        format!(
            "read the number as an `integer`, and convert it with the unit the command gives, such as `{shown}.{from}(number)`"
        )
    } else if problem.contains("can't be read from") {
        // The type *can* be read elsewhere, so neither the row-type advice
        // nor the two-step below fits: what is missing is a way to read
        // this format, and the way round it is to read the field as what
        // arrives and convert.
        format!(
            "declare another type with the fields as they arrive, `string` where a value needs converting, and build the `{actual}` from it"
        )
    } else if problem.contains("an opaque type") {
        // The row-type advice is wrong here twice over: the field can be
        // written out, and the reader can't fix it by changing `actual`.
        // The decided answer is to read it in two steps, so the help says
        // so.
        format!(
            "first read it into a type with plain fields, such as `type Raw{actual} = {{ … }};`, with `string` where a value needs converting. Then pass each field to the opaque type's own function to build the `{actual}`. You don't need this step to write {} out",
            a_value(actual)
        )
    } else if problem.contains("isn't declared `extends Data`") {
        String::from(
            "add `extends Data` where that type variable is declared, so the function can only be called with plain data",
        )
    } else {
        format!(
            "use a type with only plain data in its fields, such as one with just the fields of `{actual}` you want to store"
        )
    }
}

/// E0425: a constraint that mentions a type variable.
pub(crate) fn constraint_mentions_variable(
    file: FileId,
    at: Range<usize>,
    var: &str,
    constraint: &str,
    inner: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0425",
        format!("`{var} extends {constraint}` can't use the type variable `{inner}`"),
    )
    // The constraint may *be* the variable (`$V extends $W`), where
    // "`$W` holds `$W`" and "put a type in place of `$W`" read as
    // nonsense.
    .primary(
        span(file, at),
        if constraint == inner {
            String::from("a type variable, not a type")
        } else {
            format!("`{constraint}` holds `{inner}`")
        },
    )
    .note(format!("What follows `extends` has to be a type Skate already knows. `{inner}` is only worked out when the function is called, which is too late for this check, so no value could ever pass and the function could never be called."))
    .help(if constraint == inner {
        format!("name a real type after `extends`, or write plain `{var}` to allow any type")
    } else {
        format!(
            "name a real type instead, such as `{constraint}` with a type in place of `{inner}`; or, if it should vary, use `{inner}` in a parameter's type"
        )
    })
}

/// E0417: a value where a type argument goes.
pub(crate) fn value_for_type(
    file: FileId,
    at: Range<usize>,
    param: &str,
    function: &str,
    found: &str,
) -> Diagnostic {
    Diagnostic::error("E0417", format!("`{function}` takes a type here, not a value"))
        .primary(span(file, at), format!("a value of `{found}` where `{param}` expects a type"))
        .note(format!("`{param}: type` is a type parameter: the call passes a type, such as `User`, `string[]`, or `User | null`, and `{function}` works with values of it."))
        .help("pass a type: its name, `T[]`, `T | null`, or a record type such as `type { id: integer }`. A generic type such as `Page<User>` needs a name first: `type UserPage = Page<User>;`")
}

/// E0430: a record type passed as an argument without its `type`:
/// `decode({ id: integer }, text)`, or `decode({ id: integer }[], text)`,
/// which the parser takes as a type but the language asks to be marked.
/// `braces` is where the `{` is; `written` is the argument as written.
pub(crate) fn record_type_unmarked(
    file: FileId,
    at: Range<usize>,
    braces: usize,
    written: &str,
    is_value: bool,
    function: &str,
) -> Diagnostic {
    let shown = if written.contains('\n') || written.chars().count() > 50 {
        "type { … }".to_string()
    } else {
        format!("type {written}")
    };
    let label = if is_value {
        "braces alone make a record value"
    } else {
        "a record type needs `type` in front"
    };
    Diagnostic::error(
        "E0430",
        format!("`{function}` takes a type here: write `{shown}`"),
    )
    .primary(span(file, at), label)
    .note("In an argument, `{ … }` makes a record value, as in `{ id: 1 }`, and `type { … }` makes a record type.")
    .suggest(
        "add `type`",
        [Edit::insert(span(file, braces..braces), "type ")],
        Applicability::Mechanical,
    )
}

/// E0418: a type where a value is expected.
pub(crate) fn type_for_value(
    file: FileId,
    at: Range<usize>,
    text: &str,
    param: &str,
    function: &str,
    written: Option<&str>,
) -> Diagnostic {
    let mut diagnostic = Diagnostic::error("E0418", format!("`{text}` is a type, not a value"))
        .primary(span(file, at), "a type");
    diagnostic = if function.is_empty() {
        diagnostic.note("Types are passed as arguments only to a function's `$Name: type` parameters. Anywhere else, a value is needed.")
    } else {
        diagnostic.note(format!(
            "`{param}` of `{function}` takes a value. Only `$Name: type` parameters take types."
        ))
    };
    match written {
        // A built-in type: its values are written, not constructed, so
        // `integer({ … })` would be nonsense.
        Some(example) => diagnostic.help(format!(
            "a value of `{text}` is written directly, such as `{example}`"
        )),
        None => diagnostic.help(format!(
            "to make a value of the type, construct one: `{text}({{ … }})`"
        )),
    }
}

/// How a value of a built-in type is written, for the help above. `None`
/// for a type whose values are constructed, or that has none to write.
pub(crate) fn written_value(name: &str) -> Option<&'static str> {
    Some(match name {
        "integer" | "s8" | "s16" | "s32" | "s64" | "u8" | "u16" | "u32" | "u64" => "0",
        "float" | "f32" | "f64" => "1.5",
        "decimal" => "2.50",
        "string" | "Text" => "'text'",
        "boolean" => "true",
        "Ordering" => "'less'",
        "Result" => "ok(value)",
        // `Map` and `Set` are the two whose values really are converted
        // from a record or an array, so the construction help fits.
        "Map" | "Set" => return None,
        // `never` and `void` have no values; `Error` and `Data` are
        // properties a type has, not types to write.
        _ => return None,
    })
}

/// E0419: a call that leaves out its type argument.
pub(crate) fn missing_type_argument(
    file: FileId,
    at: Range<usize>,
    insert: usize,
    param: &str,
    function: &str,
) -> Diagnostic {
    Diagnostic::error("E0419", format!("this call to `{function}` is missing the type for `{param}`"))
        .primary(span(file, at), format!("no type for `{param}`"))
        .secondary(span(file, insert..insert), "the type goes here")
        .note(format!("`{function}` returns values of a type the call chooses, so the type is passed first: `{function}(User, …)`."))
        .help(format!("pass the type of value you want before the other arguments, such as `{function}(User, …)`"))
}

/// E0419 for an encoder: `Json.encode(user)` for `Json.encode(User,
/// user)`. `value` is the value written and `call` the whole call, with
/// `insert` its offset in it where the type goes; `ty` is the value's
/// type, and `shown` that type as a type argument, where one can name it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn encoder_missing_type(
    file: FileId,
    at: Range<usize>,
    insert: usize,
    function: &str,
    call: &str,
    value: &str,
    ty: &str,
    shown: Option<&str>,
) -> Diagnostic {
    let short = |text: &str, most: usize| !text.contains('\n') && text.chars().count() <= most;
    let headline = if short(value, 40) {
        format!("`{function}` needs the type to write `{value}` as")
    } else {
        format!("`{function}` needs the type to write this value as")
    };
    // The call as the fix writes it, where it's short enough to show.
    let offset = insert - at.start;
    let with = |named: &str| {
        if short(call, 80) && call.is_char_boundary(offset) {
            format!("{}{named}, {}", &call[..offset], &call[offset..])
        } else {
            format!("{function}({named}, …)")
        }
    };
    let diagnostic = Diagnostic::error("E0419", headline)
        .primary(span(file, at), "no type before the value")
        .secondary(span(file, insert..insert), "the type goes here")
        .note("The call names a type, and only the fields that the type lists are written. So the call shows what leaves the program.");
    match shown {
        Some(shown) => diagnostic.suggest(
            format!("name the type to write it as: `{}`", with(shown)),
            [Edit::insert(
                span(file, insert..insert),
                format!("{shown}, "),
            )],
            Applicability::Mechanical,
        ),
        // A type with arguments: a name of its own passes it.
        None => {
            let mut name: String = value.chars().filter(|c| c.is_alphanumeric()).collect();
            if let Some(first) = name.get(..1).map(str::to_uppercase) {
                name.replace_range(..1, &first);
            }
            if name.is_empty() || !name.starts_with(char::is_alphabetic) || !short(value, 40) {
                name = "Written".to_string();
            }
            diagnostic.help(format!(
                "declare a name for the type, `type {name} = {ty};`, and pass it: `{}`",
                with(&name)
            ))
        }
    }
}

/// E0420: a type variable only the return type mentions.
pub(crate) fn return_only_variable(
    file: FileId,
    at: Range<usize>,
    var: &str,
    function: &str,
    insert: usize,
    text: &str,
) -> Diagnostic {
    Diagnostic::error("E0420", format!("nothing passed to `{function}` says what `{var}` is"))
        .primary(span(file, at), format!("`{var}` appears only in the return type"))
        .note(format!("A type variable in a parameter's type is worked out from the argument. If it's only in the return type, the caller chooses it, and passes it as a type: `{function}(User, …)`."))
        .suggest(
            format!("declare `{var}` as a type parameter"),
            [Edit::insert(span(file, insert..insert), text)],
            Applicability::NeedsReview,
        )
}

/// E0421: a function with type parameters used as a value.
pub(crate) fn type_taking_value(file: FileId, at: Range<usize>, function: &str) -> Diagnostic {
    Diagnostic::error("E0421", format!("`{function}` takes a type, so it can only be called directly"))
        .primary(span(file, at), "used as a value")
        .note("A function with `$Name: type` parameters is given its types where it's called. If you used it as a value, nothing would say which types it works with.")
        .help(format!("wrap the call in a lambda that passes the type: `(query) => {function}(User, query)`"))
}

/// E0335: building a value of a type the runtime implements.
pub(crate) fn native_construction(file: FileId, at: Range<usize>, ty: &str) -> Diagnostic {
    Diagnostic::error("E0335", format!("`{ty}` values can't be built in Skate code"))
        .primary(span(file, at), "built here")
        .note(format!(
            "`{ty}` is implemented by the runtime: its values come from the runtime or the standard library, never from a record."
        ))
        .help(format!(
            "take the `{ty}` you were given as a parameter and pass it on: the server gives `onRequest` the context and the request"
        ))
}

/// E0336: a property with a parameter besides `self`.
pub(crate) fn property_parameters(file: FileId, at: Range<usize>, name: &str) -> Diagnostic {
    Diagnostic::error("E0336", format!("the property `{name}` takes a parameter besides `self`"))
        .primary(span(file, at), "a property can't take these")
        .note("A property is read without `()`, as `value.name`, so there's nowhere to pass an argument. If it needs one, make it a function.")
        .help(format!(
            "declare `{name}` with `constant`, as a `self` function called with `()`"
        ))
}

/// E0336: a property with `mutable self`.
pub(crate) fn property_changes_self(file: FileId, at: Range<usize>, name: &str) -> Diagnostic {
    Diagnostic::error("E0336", format!("the property `{name}` changes its value"))
        .primary(span(file, at), "`mutable self`")
        .note("Reading a property never changes the value it's read from. A function that changes its value is a `self` function with `mutable self`, called with `()`.")
        .help(format!(
            "declare `{name}` with `constant`, and give it a verb for a name"
        ))
}

/// E0337: a property returning a `Result`.
pub(crate) fn property_fails(file: FileId, at: Range<usize>, name: &str) -> Diagnostic {
    Diagnostic::error("E0337", format!("the property `{name}` can fail"))
        .primary(span(file, at), "returns a `Result`")
        .note("A property is a fact about a value, read like a field: reading one can't fail. If it can fail, make it a function, so its callers write `try` or `??` where they use it.")
        .help(format!(
            "declare it with `constant` as a function with a verb for a name, such as `load{}()`",
            capitalised(name)
        ))
}

fn capitalised(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// E0422: a property called like a function.
pub(crate) fn property_called(
    file: FileId,
    at: Range<usize>,
    name: &str,
    parens: Range<usize>,
) -> Diagnostic {
    Diagnostic::error(
        "E0422",
        format!("`{name}` is a property, so it's read without `()`"),
    )
    .primary(span(file, at), "called like a function")
    .note("A property is a fact about a value, read like a field: `items.length`, `user.fullName`.")
    .suggest(
        "remove the `()`",
        [Edit::replace(span(file, parens), "")],
        Applicability::Mechanical,
    )
}

/// E0423: a `self` function read without calling it.
pub(crate) fn function_without_call(file: FileId, at: Range<usize>, name: &str) -> Diagnostic {
    Diagnostic::error("E0423", format!("`{name}` is a function, so it needs `()`"))
        .primary(span(file, at.clone()), "read like a property")
        .note("A `self` function is called with its arguments, `value.name(…)`. Only a property is read without `()`.")
        .suggest(
            "call it",
            [Edit::insert(span(file, at.end..at.end), "()")],
            Applicability::NeedsReview,
        )
}

/// E0424: an assignment to a property.
pub(crate) fn property_assigned(
    file: FileId,
    at: Range<usize>,
    name: &str,
    getter: bool,
) -> Diagnostic {
    let help = if getter {
        format!(
            "assign the fields it's computed from instead, or add a setter under the getter in its type's body: assigning `{name}` then runs the setter"
        )
    } else {
        String::from("assign the fields it's computed from instead")
    };
    Diagnostic::error("E0424", format!("`{name}` is a property, so it can only be read"))
        .primary(span(file, at), "assigned to here")
        .note("A property is computed from the value's fields each time it's read. Nothing is stored under its name, so there's nothing to change.")
        .help(help)
}

/// E0338: a member read from, or called on, a value that might be
/// `null`. `present` is the value's type without `null`, when a test
/// would narrow it to that (the value is a constant or parameter).
pub(crate) fn maybe_null(
    file: FileId,
    at: Range<usize>,
    value: &str,
    name: Range<usize>,
    present: Option<&str>,
) -> Diagnostic {
    let dot = name.start.saturating_sub(1)..name.start;
    let diagnostic = Diagnostic::error("E0338", format!("`{value}` might be `null`"))
        .primary(span(file, at), "can be `null`")
        .note("`null` has no members to read. `?.` reads the member when the value isn't `null`, and gives `null` when it is.")
        .suggest(
            "read it with `?.`",
            [Edit::replace(span(file, dot), "?.")],
            Applicability::NeedsReview,
        );
    match present {
        Some(present) => diagnostic.help(format!(
            "to keep the value's type, handle `null` first: after `return … if ({value} == null);`, `{value}` has the type `{present}`"
        )),
        None => diagnostic,
    }
}

/// E0359: a `$Row: type` parameter's default that names a type
/// variable, `($Item: type, $Shown: type = $Item)`.
pub(crate) fn type_default_names_variable(
    file: FileId,
    at: Range<usize>,
    param: &str,
    named: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0359",
        format!("the default for `{param}` can't name the type variable `{named}`"),
    )
    .primary(span(file, at), format!("names `{named}`"))
    .note(format!("A call that leaves out `{param}` passes its default, so the default is one type for every call, written without type variables."))
    .help(format!("write a type here, such as `type {{}}` or `string`, or leave the default off so each call passes `{param}`"))
}

/// E0356, for `Routes`' `dispatch`: routes made for a context,
/// dispatched without one, `pages.dispatch(request, response)`.
pub(crate) fn dispatch_without_context(
    file: FileId,
    at: Range<usize>,
    routes: &str,
    written: &[String],
    context: &str,
) -> Diagnostic {
    let call = format!(
        "{routes}.dispatch({})",
        written
            .iter()
            .map(String::as_str)
            .chain(["context"])
            .collect::<Vec<_>>()
            .join(", ")
    );
    Diagnostic::error(
        "E0356",
        format!("`{routes}` is made for {}, so `dispatch` needs one", a_value(context)),
    )
    .primary(span(file, at), "no `context` given")
    .note("`dispatch` passes the context to the routes' handlers. You can leave it out only for routes made with `Routes.create()`, whose handlers get no context.")
    .help(format!("pass the context last: `{call}`, with the `context` your `onRequest` is given"))
}

/// E0339: a member read through a union that not every alternative has.
pub(crate) fn not_on_every_member(
    file: FileId,
    at: Range<usize>,
    name: &str,
    union: &str,
    lacking: &[String],
    call: bool,
) -> Diagnostic {
    let names: Vec<String> = lacking.iter().map(|m| format!("`{m}`")).collect();
    let list = match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.join(""),
    };
    let (what, verb, done) = if call {
        ("A `self` function can be called", "call", "called")
    } else {
        ("A field or property can be read", "read", "read")
    };
    Diagnostic::error(
        "E0339",
        format!(
            "{list} {} no `{name}`, so `{name}` can't be {done} through `{union}`",
            if lacking.len() == 1 { "has" } else { "have" }
        ),
    )
    .primary(span(file, at), "not on every alternative")
    .note(format!(
        "{what} through a union only when every alternative has it."
    ))
    .help(format!(
        "test which it is first, with `is` or `match`, and {verb} `{name}` where it's there"
    ))
}

/// E0350: a generic type constructed without fixing one of its
/// variables.
pub(crate) fn cannot_infer_argument(
    file: FileId,
    at: Range<usize>,
    var: &str,
    type_name: &str,
    fields: &[String],
) -> Diagnostic {
    let list = fields
        .iter()
        .map(|f| format!("`{f}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let diagnostic = Diagnostic::error(
        "E0350",
        format!("can't tell what `{var}` is in this `{type_name}`"),
    )
    .primary(span(file, at), format!("can't tell what `{var}` is here"));
    if fields.is_empty() {
        return diagnostic
            .note(format!(
                "`{var}` is a type variable of `{type_name}`, and none of its fields use it, so the value you're building doesn't show which type it stands for."
            ))
            .help(format!(
                "annotate where the value goes, `constant value: {type_name}<…> = …;`, or give `{type_name}` a field that uses `{var}`"
            ));
    }
    diagnostic
        .note(format!(
            "Skate works out `{var}` from the fields that use it: {list}. The values given to {} don't show which type it stands for.",
            if fields.len() == 1 { "that field" } else { "those fields" }
        ))
        .help(format!(
            "annotate where the value goes, `constant value: {type_name}<…> = …;`, or give the fields values that show what `{var}` is"
        ))
}

/// E0348: a `self` function whose parameters differ between a union's
/// alternatives.
pub(crate) fn member_params_differ(
    file: FileId,
    at: Range<usize>,
    name: &str,
    first: (&str, &str),
    other: (&str, &str),
) -> Diagnostic {
    Diagnostic::error(
        "E0348",
        format!("`{name}` takes different parameters on `{}` and `{}`", first.0, other.0),
    )
    .primary(
        span(file, at),
        format!("`{}` on `{}`, `{}` on `{}`", first.1, first.0, other.1, other.0),
    )
    .note("One call through a union has to fit every alternative, so they all need the same parameters. The names have to match as well as the types, since a named argument finds its parameter by name. The return types may differ: the call's type is then their union.")
    .help(format!(
        "give `{name}` the same parameters on every alternative, or test which it is first with `is` or `match` and call it there"
    ))
}

/// E0349: a `mutable self` function called through a union.
pub(crate) fn mutating_through_union(
    file: FileId,
    at: Range<usize>,
    name: &str,
    union: &str,
    member: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0349",
        format!("`{name}` changes its `self`, so it can't be called through `{union}`"),
    )
    .primary(span(file, at), format!("`mutable self` on `{member}`"))
    .note("A `mutable self` function writes the changed `self` back to where it came from. Through a union, the value has to be narrowed to one alternative first, and there is nowhere to write the narrowed value back to.")
    .help(format!(
        "test which alternative it is with `is` or `match`, and call `{name}` on the binding that gives you"
    ))
}

/// E0354: a type variable needed as a type when the function runs, which
/// the function itself can't be given.
pub(crate) fn type_not_available(
    file: FileId,
    at: Range<usize>,
    var: &str,
    function: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0354",
        format!("`{function}` needs the type `{var}` when it runs, and nothing passes it"),
    )
    .primary(span(file, at), format!("`{var}` is needed here as a type"))
    .note(format!("A type is passed to a function as a `$Name: type` parameter, or worked out at each call from the arguments when the function itself writes `{var}` as a type argument. Here, only `{function}`'s callers know `{var}`, from the type of an argument. `{function}` doesn't write it as a type argument, so it can't pass the type on."))
    .help(format!("add a `{var}: type` parameter to `{function}` and pass the type at each call, or write `{var}` as a type argument in `{function}`'s own body"))
}

/// E0355: a function that needs a type when it runs, where nothing can
/// pass it: used as a value, or providing a requirement (dispatch passes
/// only the written arguments).
pub(crate) fn hidden_type_value(
    file: FileId,
    at: Range<usize>,
    function: &str,
    var: &str,
    provider: bool,
) -> Diagnostic {
    let (headline, label) = if provider {
        (
            format!(
                "`{function}` needs the type `{var}` when it runs, so it can't provide a requirement"
            ),
            "provides a requirement",
        )
    } else {
        (
            format!(
                "`{function}` needs the type `{var}` when it runs, so it can only be called directly"
            ),
            "used as a value",
        )
    };
    Diagnostic::error("E0355", headline)
        .primary(span(file, at), label)
        .note(format!("`{function}` writes `{var}` as a type argument, so each call passes the type that `{var}` stands for there. A call through a value or a requirement couldn't say which type that is."))
        .help(if provider {
            format!("move the code that needs `{var}` into a function called directly, with a `{var}: type` parameter")
        } else {
            format!("wrap the call in a lambda: `(value) => {function}(value)`, where the types are known")
        })
}

/// E0356: a generic parameter left out, whose default doesn't fit the
/// type the call's other arguments bound.
pub(crate) fn default_doesnt_fit(
    file: FileId,
    at: Range<usize>,
    function: &str,
    param: &str,
    have: &str,
    want: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0356",
        format!("`{param}`'s default is `{have}`, but this call to `{function}` needs `{want}`"),
    )
    .primary(span(file, at), format!("`{param}` left out, so its default `{have}` is used"))
    .note(format!("`{param}`'s type is generic: when it's left out, its default decides it, unless the other arguments already did. Here they made it `{want}`."))
    .help(format!("give `{param}` here: `{param} = …`, {}", a_value(want)))
}

/// E0339: a member read through a union whose alternatives give types
/// that can't be one union.
pub(crate) fn member_types_differ(
    file: FileId,
    at: Range<usize>,
    name: &str,
    union: &str,
    types: (&str, &str),
    call: bool,
) -> Diagnostic {
    let (what, verb) = if call {
        ("Called", "call")
    } else {
        ("Read", "read")
    };
    Diagnostic::error(
        "E0339",
        format!("the alternatives of `{union}` give `{name}` types that can't be mixed"),
    )
    .primary(
        span(file, at),
        format!("`{}` from one, `{}` from another", types.0, types.1),
    )
    .note(format!(
        "{what} through a union, its type is the union of what each alternative gives. Skate has no unions such as `integer | string`."
    ))
    .help(format!(
        "test which it is first, with `is` or `match`, and {verb} `{name}` from each"
    ))
}

/// E0600: a value of a type text can't show in a template interpolation;
/// `label` says why, and `hint` what to show instead.
pub(crate) fn not_shown(
    file: FileId,
    at: Range<usize>,
    ty: &str,
    label: &str,
    hint: &str,
) -> Diagnostic {
    Diagnostic::error("E0600", format!("`{ty}` can't be shown in a template"))
        .primary(span(file, at), label.to_string())
        .note("A template interpolation shows text, numbers, `boolean`s, `null` (as nothing), a finished query or page (as its own text), and record types with a `@toString` hook, which it calls.")
        .help(hint.to_string())
}

/// E0601: one placeholder name declared with two different types.
pub(crate) fn placeholder_clash(
    file: FileId,
    at: Range<usize>,
    first_at: Range<usize>,
    name: &str,
    first: &str,
    second: &str,
) -> Diagnostic {
    let capitalised = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + &name[c.len_utf8()..])
        .unwrap_or_default();
    Diagnostic::error(
        "E0601",
        format!("the placeholder `{{${name}}}` is declared as both `{first}` and `{second}`"),
    )
    .primary(span(file, at), format!("`{{${name}}}` is `{second}` here"))
    .secondary(span(file, first_at), format!("`{{${name}}}` is `{first}` here"))
    .note(format!("Templates put together (by `fill`, `+`, or an interpolation) share placeholders by name, so these are one `{{${name}}}`, filled once, and it can't be both types."))
    .help(format!("give both the same type, or rename one so they're two placeholders, such as `{{$other{capitalised}}}`"))
}

/// E0760: a translated message's markup given something other than a
/// page template whose `{$content}` is in element text.
pub(crate) fn not_wrapping(file: FileId, at: Range<usize>, name: &str, found: &str) -> Diagnostic {
    Diagnostic::error(
        "E0760",
        format!("`{name}` is markup in the message, so it takes a page template with `{{$content}}` in it"),
    )
    .primary(span(file, at), format!("this is `{found}`"))
    .note(format!(
        "`{{#{name}}}…{{/{name}}}` marks words in the message, and the code gives the tag around them. The tag is an `html` template, and the message fills its `{{$content}}` with those words. So `{{$content}}` has to be its only placeholder, in an element's text, where words go."
    ))
    .help(format!("give it the tag, with `{{$content}}` where the words go: `{name}: html`<a href=\"/rules\">{{$content}}</a>``"))
}

/// E0602: `fill` given a name the template has no placeholder for.
pub(crate) fn fill_keys(file: FileId, at: Range<usize>, extra: &[String]) -> Diagnostic {
    let list = extra
        .iter()
        .map(|n| format!("`{n}`"))
        .collect::<Vec<_>>()
        .join(", ");
    Diagnostic::error(
        "E0602",
        format!("`fill` is given {list}, which the template doesn't have"),
    )
    .primary(span(file, at), "the values for the placeholders")
    .note("`fill` gives values to the template's open placeholders, by name. A name the template doesn't have is usually misspelt.")
    .help(format!("remove {list}, or correct its name"))
}

/// E0603: `fill` given something that isn't a record of values.
pub(crate) fn render_needs_record(
    file: FileId,
    at: Range<usize>,
    found: &str,
    names: &[String],
) -> Diagnostic {
    Diagnostic::error("E0603", "`fill` takes a record of the placeholders' values")
        .primary(span(file, at), format!("this is `{found}`"))
        .note("Each open placeholder is filled by the field of the same name.")
        .help(format!(
            "pass a record: `.fill({{ {} }})`",
            names
                .iter()
                .map(|n| format!("{n}: …"))
                .collect::<Vec<_>>()
                .join(", ")
        ))
}

/// E0604: a template with open placeholders used as text. `fill` is
/// where the missing names go when the value is a `fill` with its record
/// written out; otherwise the fix adds a `fill`. A page from
/// `Page.create` (`finish`) is finished with `.finish({ … })`, which
/// gives every placeholder but `head` and closes the head.
pub(crate) fn unrendered(
    file: FileId,
    at: Range<usize>,
    names: &[String],
    fill: Option<(Range<usize>, String)>,
    finish: bool,
) -> Diagnostic {
    let placeholders = names
        .iter()
        .map(|n| format!("`{{${n}}}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let listed = names
        .iter()
        .map(|n| format!("`{n}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let values = names
        .iter()
        .map(|n| format!("{n}: …"))
        .collect::<Vec<_>>()
        .join(", ");
    let diagnostic = Diagnostic::error("E0604", "this template still has placeholders to fill")
        .primary(
            span(file, at.clone()),
            format!("{placeholders} not filled yet"),
        )
        .note(
            "A template with open placeholders is unfinished: text that isn't whole, a page that can't be sent, or a query that can't run. `fill` gives each placeholder a value.",
        );
    if finish {
        let rest: Vec<&String> = names.iter().filter(|n| *n != "head").collect();
        let given = rest
            .iter()
            .map(|n| format!("{n}: …"))
            .collect::<Vec<_>>()
            .join(", ");
        let parts = rest
            .iter()
            .map(|n| format!("`{n}`"))
            .collect::<Vec<_>>()
            .join(" and ");
        return diagnostic.suggest(
            format!("give the page its {parts} with `finish`, which closes its head"),
            [Edit::insert(
                span(file, at.end..at.end),
                format!(".finish({{ {given} }})"),
            )],
            Applicability::NeedsReview,
        );
    }
    match fill {
        Some((range, text)) => diagnostic.suggest(
            format!("add {listed} to the `fill`"),
            [Edit::replace(span(file, range), text)],
            Applicability::NeedsReview,
        ),
        None => diagnostic.suggest(
            "give it its values with `fill`",
            [Edit::insert(
                span(file, at.end..at.end),
                format!(".fill({{ {values} }})"),
            )],
            Applicability::NeedsReview,
        ),
    }
}

/// E0644: `Html` or `Xml` (`ty`) in an attribute's value.
pub(crate) fn markup_in_attribute(
    file: FileId,
    at: Range<usize>,
    attribute: &str,
    ty: &str,
) -> Diagnostic {
    Diagnostic::error("E0644", format!("`{ty}` can't go in an attribute"))
        .primary(span(file, at), format!("markup in `{attribute}`"))
        .note("An attribute holds text: markup there would be shown with its tags escaped.")
        .help("pass a `string` with the text you need")
}

/// E0659: an interpolation at the start of a URL the page loads as its own
/// (`<script src="{url}">`) that isn't a `ResourceUrl`. `assumed` says it's
/// a `<link>` whose `rel` doesn't say whether it loads, which a `rel`
/// naming an address could fix.
pub(crate) fn resource_url_needed(
    file: FileId,
    at: Range<usize>,
    ty: &str,
    element: &str,
    attribute: &str,
    value: &str,
    assumed: bool,
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0659",
        format!("`<{element} {attribute}>` needs a `ResourceUrl`, not `{ty}`"),
    )
    .primary(span(file, at), format!("`{ty}` at the start of `{attribute}`"))
    .note(format!("The start of `{attribute}` chooses the site that `<{element}>` loads from, and what it loads runs as part of this site. A `ResourceUrl` can only be a path on this site or an `https` origin listed in `skate.toml`'s `[html] resourceOrigins`."))
    .help(format!("make one where the URL is chosen, with `ResourceUrl.fromString({value})` (`import @skate.html [ResourceUrl];`), and pass that. `ResourceUrl.fromString` fails if the URL is on any other site"));
    // A `<link>` that may only name an address: its `rel` is the likelier
    // fix than a stylesheet's path.
    if assumed {
        return diagnostic
            .note("A `<link>` loads its `href` unless every word of its `rel`, written in the template in lowercase, names an address: `canonical`, `alternate`, `prev`, `next`, `author`, `license`, or `me`.")
            .help(format!("or, if the link only names an address, say so in its `rel`, `rel=\"canonical\"`: then `{attribute}` takes a `string`, as `<a href>` does"));
    }
    diagnostic.help(format!(
        "or write the URL in the template itself, which needs no `ResourceUrl`: `{attribute}=\"{}\"`",
        match element {
            "script" => "/js/app.js",
            "link" => "/css/site.css",
            "base" => "/",
            "iframe" => "/embed/map",
            _ => "/files/plan.pdf",
        }
    ))
}

/// E0644: `Html` or `Xml` given to a placeholder that holds text; `xml`
/// when the template is an `xml` one.
pub(crate) fn markup_in_placeholder(
    file: FileId,
    at: Range<usize>,
    ty: &str,
    name: &str,
    xml: bool,
) -> Diagnostic {
    let note = if xml {
        format!(
            "`{{${name}}}` is in an attribute, which holds text: markup there would be shown with its tags escaped."
        )
    } else {
        format!(
            "`{{${name}}}` is in an attribute, or in `<textarea>` or `<title>`, which hold text: markup there would be shown with its tags escaped."
        )
    };
    Diagnostic::error("E0644", format!("`{ty}` can't fill `{{${name}}}`"))
        .primary(span(file, at), format!("`{{${name}}}` holds text"))
        .note(note)
        .help("pass a `string` with the text you need")
}

/// E0645: `Html` in `<textarea>` or `<title>`.
pub(crate) fn markup_in_text_only(file: FileId, at: Range<usize>, element: &str) -> Diagnostic {
    Diagnostic::error("E0645", format!("`Html` can't go in `<{element}>`"))
        .primary(span(file, at), "markup in text-only content")
        .note(format!(
            "The content of `<{element}>` is text: tags there are shown as written."
        ))
        .help("pass a `string` with the text you need")
}

/// E0341: `sort()` with no comparison on items it can't order.
pub(crate) fn sort_unorderable(
    file: FileId,
    at: Range<usize>,
    item: &str,
    part: &str,
    field: Option<&str>,
    // The comparison the call passes, when it passes one that can't be
    // used: the fix replaces it rather than adding a second argument.
    comparison: Option<Range<usize>>,
) -> Diagnostic {
    let inside = if item == part {
        String::new()
    } else {
        format!(" (they include `{part}`)")
    };
    let diagnostic = Diagnostic::error("E0341", format!("`sort` can't order `{item}` on its own"))
        .primary(span(file, at.clone()), format!("`{item}`{inside} has no built-in order"))
        .note("Without a comparison, `sort` orders numbers and strings. For anything else, pass a function that says whether `a` comes before `b`: it returns `'less'`, `'equal'`, or `'greater'`.");
    match field {
        Some(field) => {
            let lambda = format!("(a, b) => a.{field}.compare(b.{field})");
            let edit = match comparison {
                // In place of the comparison that can't be used.
                Some(range) => Edit::replace(span(file, range), lambda),
                // Inside the call's parentheses.
                None => Edit::insert(span(file, at.end - 1..at.end - 1), lambda),
            };
            diagnostic.suggest(
                format!("compare them by `{field}`"),
                [edit],
                Applicability::NeedsReview,
            )
        }
        None => diagnostic.help("pass a comparison: `items.sort((a, b) => …)`, using `.compare` on a number or string inside the items"),
    }
}

/// E0427: building an opaque type from outside the file that declares it.
/// `makers` are the functions declared with it that can be called from
/// here (`Routes.create`), if it has any.
pub(crate) fn opaque_construction(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    declared: &str,
    makers: &[String],
) -> Diagnostic {
    Diagnostic::error(
        "E0427",
        format!("`{type_name}` can only be built where it's declared"),
    )
    .primary(span(file, at), format!("`{type_name}` hides what it holds"))
    .note(format!(
        "`{type_name}` is an opaque type: it hides what it holds, so only its own file depends on that. Building one here would depend on it too, and would break if it ever changed."
    ))
    .help(match makers {
        [] => format!(
            "use one of the functions declared with `{declared}` in its file, such as `{declared}.parse(…)` if it has one"
        ),
        [one] => format!("make one with `{one}(…)`"),
        many => format!(
            "make one with one of {}",
            many.iter()
                .map(|maker| format!("`{maker}(…)`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    })
}

/// E0325: a field of what an opaque type holds, read outside the file
/// that declares the type, where nothing looks through it.
pub(crate) fn opaque_field_elsewhere(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    declared: &str,
    name: &str,
    known: &[String],
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0325",
        format!("`{name}` is a field of what a `{type_name}` holds, and only `{declared}`'s own file can read it"),
    )
    .primary(span(file, at), format!("not a member of `{type_name}` here"))
    .note(format!(
        "`{type_name}` is an opaque type: outside its own file it has only its members, so code elsewhere never depends on what it holds."
    ));
    let diagnostic = match known {
        [] => diagnostic,
        _ => diagnostic.note(format!(
            "What `{type_name}` has: {}.",
            known
                .iter()
                .map(|k| format!("`{k}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    };
    match known {
        [only] => diagnostic.help(format!(
            "use `{only}` if it gives what you need, or give `{declared}` a member that reads `{name}`, in `{declared}`'s own file"
        )),
        _ => diagnostic.help(format!(
            "use one of `{type_name}`'s members, or give `{declared}` a member that reads `{name}`, in `{declared}`'s own file"
        )),
    }
}

/// A field of a type given to `Environment.decode`.
pub(crate) struct FieldOf {
    pub settings: String,
    pub declared: Option<(FileId, Range<usize>)>,
    pub field: String,
    pub shown: String,
    pub optional: bool,
}

/// Why a type can't be read out of environment variables.
pub(crate) enum NotAVariable {
    NotARecord {
        shown: String,
    },
    List(FieldOf),
    /// With the nested type's fields, for the variables that could hold
    /// them.
    Nested(FieldOf, Vec<(String, String)>),
}

/// E0429: a type `Environment.decode` could never fill.
pub(crate) fn not_a_variable(file: FileId, at: Range<usize>, refused: NotAVariable) -> Diagnostic {
    let (of, kind) = match &refused {
        NotAVariable::NotARecord { shown } => {
            return Diagnostic::error(
                "E0429",
                format!("`{shown}` can't be read from environment variables, because it isn't a record type"),
            )
            .primary(span(file, at), format!("this is `{shown}`"))
            .note("`Environment.decode` fills each field of a record type from the variable with the same name, so the type has to list the variables you want.")
            .help("declare them as a record type and pass that: `type Settings = { PORT: integer };`, then `Environment.decode(Settings, variables)`")
            .help("or, to read a single variable as text, look it up in the map: `variables.lookup('PORT')`");
        }
        NotAVariable::List(of) => (of, "a list"),
        NotAVariable::Nested(of, _) => (of, "a record"),
    };
    let FieldOf {
        settings,
        declared,
        field,
        shown,
        optional,
    } = of;
    let mut diagnostic = Diagnostic::error(
        "E0429",
        format!("`{field}` can't be read from an environment variable as {kind}"),
    )
    .primary(
        span(file, at),
        format!("`{settings}`'s `{field}` is `{shown}`"),
    );
    if let Some((declared_file, range)) = declared {
        diagnostic = diagnostic.secondary(
            span(*declared_file, range.clone()),
            format!("`{field}` is a field of this type"),
        );
    }
    match &refused {
        NotAVariable::Nested(_, inner) => {
            let variables: Vec<String> = inner
                .iter()
                .take(3)
                .map(|(name, ty)| format!("{field}_{}: {ty}", name.to_uppercase()))
                .collect();
            diagnostic
                .note(format!(
                    "An environment variable holds one piece of text, and its name is all that identifies it, so there's nowhere for `{shown}`'s fields to go. `{field}` could never be filled."
                ))
                .help(if variables.is_empty() {
                    format!("give each value its own variable in `{settings}`, and build the record yourself")
                } else {
                    format!(
                        "give each value its own variable in `{settings}`: `{}`, and build the record from them yourself if you want one",
                        variables.join(", ")
                    )
                })
        }
        _ => {
            let (text, split) = if *optional {
                ("string | null", "?.split")
            } else {
                ("string", ".split")
            };
            diagnostic
                .note(format!(
                    "An environment variable holds one piece of text, and there's no standard way to divide it: `PATH` uses `:`, and other programs use commas or spaces. Skate won't guess, so `{field}` could never be filled."
                ))
                .help(format!(
                    "declare it as text and split it yourself, so the separator is in your code: `{field}: {text}`, then `settings.{field}{split}(',')`"
                ))
        }
    }
}

/// E0428: a name applied to types where that can't mean anything --
/// `opaque(B)` outside a declaration's right-hand side, or any other
/// name, which is never a type operation.
pub(crate) fn applied_type(file: FileId, at: Range<usize>, name: &str, opaque: bool) -> Diagnostic {
    if opaque {
        return Diagnostic::error("E0428", "an opaque type is declared, not written in place")
            .primary(span(file, at), "`opaque(…)` can't be used here")
            .note("`opaque(B)` makes a new type, and a new type needs a name: two values are the same opaque type only if they came from the same declaration.")
            .help("declare it, then use the name: `type Timestamp = opaque(s64);` and then `Timestamp` wherever the type goes (`Timestamp | null`, `Timestamp[]`, a parameter's type)");
    }
    Diagnostic::error("E0428", format!("`{name}(…)` isn't a type"))
        .primary(span(file, at), "a type goes here")
        .note(format!("In a value, parentheses build one: `{name}({{ … }})`. Where a type goes, a type is written by its name alone, with `<…>` if it takes type arguments. The one exception is `opaque(…)`, which declares a new type."))
        .help(format!("write `{name}` on its own, or `{name}<…>` if it takes type arguments"))
}

/// E0426: `opaque(…)` applied to anything but one type.
pub(crate) fn opaque_arity(file: FileId, at: Range<usize>, given: usize) -> Diagnostic {
    let found = match given {
        0 => "nothing in the parentheses".to_string(),
        n => format!("{n} types in the parentheses"),
    };
    Diagnostic::error("E0426", "`opaque` hides exactly one type")
        .primary(span(file, at), found)
        .note("`opaque(B)` makes a new type that holds a `B` and hides it. With no type in the parentheses, there would be nothing to hold. With several, nothing would say which part is which: use a record for that, since its fields have names.")
        .help("name the one type it holds, such as `opaque(s64)`; for more than one, hide a record: `opaque({ seconds: s64, nanos: u32 })`")
}

/// E0340: `has`/`indexOf` on an array whose items can't be compared.
pub(crate) fn search_incomparable(
    file: FileId,
    at: Range<usize>,
    function: &str,
    array: &str,
    item: &str,
    part: &str,
) -> Diagnostic {
    let inside = if item == part {
        String::new()
    } else {
        format!(" (they hold `{part}`)")
    };
    // An unconstrained type variable, as in E0328: it isn't a function,
    // it's a name that could stand for one.
    let variable = part.starts_with('$');
    let why = if variable {
        "a type variable with no `extends` stands for any type, including functions and iterators"
    } else {
        "functions and iterators can't"
    };
    Diagnostic::error("E0340", format!("`{function}` can't compare the items of `{array}`"))
        .primary(span(file, at), format!("`{item}` can't be compared"))
        .note(format!("`{function}` looks for an item equal to the one given, with `==`, and `{item}`{inside} can't be compared: {why}."))
        .help(if variable {
            "limit the variable with `extends`, such as `$Item extends Data` for plain data"
        } else {
            "look for the item with a test instead: `items.findIndex((item) => item.id == wanted.id)`"
        })
}

/// E0662: a value in a SQL interpolation that can't be bound.
pub(crate) fn not_bindable(file: FileId, at: Range<usize>, ty: &str, hint: &str) -> Diagnostic {
    Diagnostic::error("E0662", format!("`{ty}` can't be bound in a SQL query"))
        .primary(span(file, at), format!("this is `{ty}`"))
        .note("A SQL interpolation binds a value as a parameter: text, a number, a `decimal`, a `boolean`, `bytes`, `null`, or a `Timestamp`. A query (`Sql`) is spliced in instead.")
        .help(hint.to_string())
}

/// E0666: a sort-direction interpolation that isn't `ASC` or `DESC`.
pub(crate) fn not_a_direction(
    file: FileId,
    at: Range<usize>,
    ty: &str,
    literal: Option<&str>,
) -> Diagnostic {
    let label = match literal {
        Some(text) => format!("`'{text}'` isn't `ASC` or `DESC`"),
        None => format!("this is `{ty}`"),
    };
    Diagnostic::error("E0666", "an interpolation after an `ORDER BY` item is a sort direction")
        .primary(span(file, at), label)
        .note("Only `ASC` or `DESC` can follow an `ORDER BY` item. A type of `'ASC' | 'DESC'` is checked now. A `string` is checked when the query is built, and any other text makes the query fail when it runs.")
        .help("give the interpolation `'ASC' | 'DESC'`, such as `constant direction: 'ASC' | 'DESC' = (newestFirst) ? 'DESC' : 'ASC';`, or end the `ORDER BY` item first with a `,`")
}

/// E0670: pages (`label` `html`) or XML (`xml`) joined with something
/// other than their own markup.
pub(crate) fn markup_separator(
    file: FileId,
    at: Range<usize>,
    ty: &str,
    literal: Option<&str>,
    label: &str,
) -> Diagnostic {
    let (message, what, example) = if label == "xml" {
        ("XML is joined with XML", "the XML", "xml` `")
    } else {
        ("pages are joined with a page", "the page", "html`<hr />`")
    };
    let diagnostic = Diagnostic::error("E0670", message)
        .primary(span(file, at.clone()), format!("this is `{ty}`"))
        .note(format!("The separator goes into {what} as markup, so it must be an `{label}` template, where text is escaped, never a `string`."));
    match literal {
        Some(text) if !text.contains(['`', '{', '\\']) => diagnostic.suggest(
            format!("write it as an `{label}` template"),
            [Edit::replace(span(file, at), format!("{label}`{text}`"))],
            // The file may not import the label.
            Applicability::NeedsReview,
        ),
        _ => diagnostic.help(format!(
            "join with an `{label}` template: `items.join({example})`"
        )),
    }
}

/// E0670: queries joined with something other than a query.
pub(crate) fn sql_separator(
    file: FileId,
    at: Range<usize>,
    ty: &str,
    literal: Option<&str>,
) -> Diagnostic {
    let diagnostic = Diagnostic::error("E0670", "queries are joined with a query")
        .primary(span(file, at.clone()), format!("this is `{ty}`"))
        .note("The separator goes into the SQL as it is, so it must be SQL written in the code, never text that could hold data.");
    match literal {
        Some(text) if !text.contains(['`', '{', '\\']) => diagnostic.suggest(
            "write it as a `sql` template",
            [Edit::replace(span(file, at), format!("sql`{text}`"))],
            // The file may not import `sql`.
            Applicability::NeedsReview,
        ),
        _ => diagnostic.help("join with a `sql` template: `parts.join(sql` AND `)`"),
    }
}

/// E0669: an identifier interpolation whose value isn't text.
pub(crate) fn identifier_not_text(file: FileId, at: Range<usize>, ty: &str) -> Diagnostic {
    Diagnostic::error(
        "E0669",
        format!("a `\"{{…}}\"` identifier is text, not `{ty}`"),
    )
    .primary(span(file, at), format!("this is `{ty}`"))
    .note("`\"{name}\"` writes a name (a table or a column) quoted, with any `\"` in it doubled.")
    .help("put a `string` in the interpolation, such as `\"{column.name}\"`")
}

/// E0325 for `response.json(value)`: the body helpers start with `set`,
/// as `setStatus` does, and the name is the one other frameworks use (and
/// `fetch` uses for reading a body). With a status too, the fix sets it
/// first. `value` is what the helper is given, with the type `setJson`
/// writes it as; `fix` is `None` when that type can't be named, and
/// otherwise holds the type to insert, and where.
#[allow(clippy::too_many_arguments)]
pub(crate) fn body_helper_renamed(
    file: FileId,
    at: Range<usize>,
    old: &str,
    helper: &str,
    response: &str,
    value: &str,
    status: Option<&str>,
    fix: Option<Option<(usize, String)>>,
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0325",
        format!("`Response` has no `{old}`: it's `{helper}`"),
    )
    .primary(span(file, at.clone()), format!("use `{helper}`"))
    .note("The helpers that give a response its body start with `set`, as `setStatus` and `setHeader` do: each returns a copy with that part replaced.");
    match (status, fix) {
        (None, Some(inserted)) => {
            let mut edits = vec![Edit::replace(span(file, at), helper)];
            if let Some((insert, text)) = inserted {
                edits.push(Edit::insert(span(file, insert..insert), text));
            }
            diagnostic.suggest(
                format!("write `{response}.{helper}({value})`"),
                edits,
                Applicability::Mechanical,
            )
        }
        (None, None) => diagnostic.help(format!("write `{response}.{helper}({value})`")),
        (Some(status), _) => diagnostic.help(format!(
            "set the status first: `{response}.setStatus({status}).{helper}({value})`"
        )),
    }
}

/// E0401 for `response.setJson(value, status)`: the status is set with
/// `setStatus`, the same for every body.
pub(crate) fn status_on_body(
    file: FileId,
    at: Range<usize>,
    function: &str,
    response: &str,
    value: &str,
    status: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0401",
        format!("`{function}` takes the body only, not a status"),
    )
    .primary(span(file, at), "a status here")
    .note("A response's status is set with `setStatus`, the same way whatever its body is. `setHtml`, `setJson`, and `setText` keep the status that the response already has.")
    .help(format!(
        "set the status first: `{response}.setStatus({status}).{function}({value})`"
    ))
}

/// E0605: `fill` on a template with no placeholders left: finished
/// text, a page or a query (`noun` says which).
pub(crate) fn already_finished(
    file: FileId,
    at: Range<usize>,
    function: &str,
    noun: &str,
) -> Diagnostic {
    // Text is finished as text; a page or a query is a finished one.
    let what = match noun {
        "text" => "text".to_string(),
        "XML" => "finished XML".to_string(),
        other => format!("a finished {other}"),
    };
    Diagnostic::error("E0605", format!("this has no placeholders to fill: it's already {what}"))
        .primary(span(file, at.clone()), format!("`{function}` has nothing to fill"))
        .note(format!("A template is {what} as soon as it has no open placeholders (`{{$name}}`), so there's nothing left for `fill` to do."))
        .suggest(
            format!("remove the `.{function}(…)`"),
            [Edit::replace(span(file, at), "")],
            Applicability::NeedsReview,
        )
}

/// E0800: code the checker accepts but the compiler can't lower yet.
///
/// `skate check` must never pass a function the VM will refuse, so every
/// gap in lowering is reported here. `what` names the feature, `detail`
/// labels the expression, and `instead` is what to write meanwhile.
pub(crate) fn unsupported(
    file: FileId,
    at: Range<usize>,
    what: &str,
    detail: &str,
    instead: Option<String>,
) -> Diagnostic {
    let diagnostic = Diagnostic::error("E0800", format!("{what} isn't supported yet"))
        .primary(span(file, at), detail.to_string())
        .note("`skate check` only accepts code the compiler can run, so an unfinished feature is an error here rather than a failure when the program runs.");
    match instead {
        Some(instead) => diagnostic.help(instead),
        None => diagnostic,
    }
}

/// E0800 without a known cause: the function lowered with a gap that
/// reported nothing. That's a compiler bug, but it's reported rather
/// than passed on, so `skate check` stays honest.
pub(crate) fn unsupported_unknown(file: FileId, at: Range<usize>, function: &str) -> Diagnostic {
    Diagnostic::error(
        "E0800",
        format!("`{function}` uses something the compiler can't run yet"),
    )
    .primary(span(file, at), "this can't be compiled")
    .note("`skate check` only accepts code the compiler can run. The compiler couldn't tell which part is unsupported. That's a bug in the compiler: please report this program.")
}

/// E0304 for a hook given to `Application.create` that takes another
/// context than the application's. `function` is the argument as
/// written, when it's a name; `wrap` is the `context` argument, a record
/// literal that fits the type the function takes, and its text.
#[allow(clippy::too_many_arguments)]
pub(crate) fn hook_context(
    file: FileId,
    at: Range<usize>,
    hook: &str,
    function: Option<&str>,
    takes: &str,
    context: &str,
    argument: Option<Range<usize>>,
    wrap: Option<(Range<usize>, String)>,
) -> Diagnostic {
    let who = function.map_or_else(|| "this function".to_string(), |f| format!("`{f}`"));
    let mut diagnostic = Diagnostic::error(
        "E0304",
        format!("the application's `{hook}` takes a `{takes}`, but its context is a `{context}`"),
    )
    .primary(
        span(file, at),
        format!("{who} takes a `{takes}` as the context it's given"),
    );
    if let Some(argument) = argument {
        diagnostic = diagnostic.secondary(
            span(file, argument),
            format!("the context is a `{context}`"),
        );
    }
    match wrap {
        Some((range, text)) => diagnostic
            .note(format!("`Application.create` takes the context's type from `context`. A record written there has no named type until you give it one: name the type to make it a `{takes}`."))
            .suggest(
                format!("make the context a `{takes}`"),
                [Edit::replace(span(file, range), format!("{takes}({})", text.trim()))],
                Applicability::Mechanical,
            ),
        None => diagnostic
            .note(format!("The server calls `{hook}` with the application's context, so every function in the application that takes a context takes it last, with that type."))
            .help(format!("pass a `{takes}` as `context`, or have {who} take a `{context}`")),
    }
}

/// E0401: a channel's `subscribe` without `onMissed`. `close` is where
/// the arguments' `)` is, for the fix that adds one doing nothing;
/// `after` when an argument comes before it.
pub(crate) fn no_on_missed(
    file: FileId,
    at: Range<usize>,
    close: Option<usize>,
    after: bool,
) -> Diagnostic {
    let written = "() => ok()".to_string();
    let diagnostic = Diagnostic::error(
        "E0401",
        "`subscribe` needs `onMissed`, the function that runs when messages may have been lost",
    )
    .primary(span(file, at), "needs `onMissed`")
    .note("A subscriber can't tell by itself that it missed messages, because a connection dropped or because it fell behind. So `onMissed` is required. If nothing is lost, say so here, where a reader can see it. Otherwise, a cache would drop what it holds, and a page would reload from the source.");
    match close {
        Some(close) => diagnostic.suggest(
            "say that nothing is lost, or write what this subscriber does to recover",
            [Edit::insert(
                span(file, close..close),
                if after {
                    format!(", {written}")
                } else {
                    written
                },
            )],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help(format!("pass `onMissed` last, such as `{written}`")),
    }
}

/// E0688: `Channel.configure` given `''` as the channel's name.
pub(crate) fn empty_channel_name(file: FileId, at: Range<usize>) -> Diagnostic {
    Diagnostic::error("E0688", "a channel's name can't be empty")
        .primary(span(file, at), "the channel's name")
        .note("Every process that publishes to a channel or subscribes to it finds it by its name. An empty name names nothing, so `Channel.configure` would refuse it every time.")
        .help("name the channel after what its messages say happened, such as `'prices_changed'`")
}

/// What a function given as a channel's `onMessage` takes where the
/// `ChannelMessage` goes.
pub(crate) enum Received {
    Text,
    Bytes,
}

/// E0304: the `onMessage` given to a channel's `subscribe` takes the
/// message's text, or bytes, rather than the `ChannelMessage` it's given.
/// The fix hands it what it takes from the message.
pub(crate) fn subscriber_message(
    file: FileId,
    at: Range<usize>,
    function: &str,
    takes: Received,
    context: Option<&str>,
    message: &str,
) -> Diagnostic {
    let (headline, label, note, passed, what) = match takes {
        Received::Text => (
            "`onMessage` is given a `ChannelMessage`, not a `string`",
            format!("`{function}` takes a `string`"),
            "A `ChannelMessage` holds the message's `text` and the `channel` it came on, which a function subscribed to several channels, or to a pattern, needs.",
            format!("{message}.text"),
            "the message's text",
        ),
        Received::Bytes => (
            "`onMessage` is given a `ChannelMessage`, whose message is text, not `bytes`",
            format!("`{function}` takes `bytes`"),
            "A channel's message is text: one that isn't UTF-8 is never delivered, and counts as lost.",
            format!("bytes({message}.text)"),
            "the text's bytes",
        ),
    };
    Diagnostic::error("E0304", headline)
        .primary(span(file, at.clone()), label)
        .note(note)
        .suggest(
            format!("pass `{function}` {what}"),
            [Edit::replace(
                span(file, at),
                match context {
                    Some(context) => {
                        format!("({message}, {context}) => {function}({passed}, {context})")
                    }
                    None => format!("({message}) => {function}({passed})"),
                },
            )],
            Applicability::NeedsReview,
        )
}

/// E0304: the `onMissed` given to a channel's `subscribe` takes only the
/// context, where the channel's name comes before it.
pub(crate) fn subscriber_missed(
    file: FileId,
    at: Range<usize>,
    function: &str,
    context: &str,
    channel: &str,
) -> Diagnostic {
    Diagnostic::error("E0304", "`onMissed` is given the channel's name before the context")
        .primary(
            span(file, at.clone()),
            format!("`{function}` takes only the context"),
        )
        .note("`onMissed` is told which channel may have lost messages, so one function can handle several channels.")
        .suggest(
            format!("if `{function}` recovers every channel, take the name and leave it unused"),
            [Edit::replace(
                span(file, at),
                format!("({channel}, {context}) => {function}({context})"),
            )],
            Applicability::NeedsReview,
        )
}

/// E0710: the `onRequest` given to `Application.create` returns a
/// `Result`. `names` are the function's parameters, for the lambda that
/// answers its failure.
pub(crate) fn on_request_result(
    file: FileId,
    at: Range<usize>,
    function: Option<&str>,
    returns: &str,
    names: &[String],
) -> Diagnostic {
    let who = function.map_or_else(|| "this".to_string(), |f| format!("`{f}`"));
    let diagnostic = Diagnostic::error(
        "E0710",
        "an application's `onRequest` has to return a `Response`, not a `Result`",
    )
    .primary(span(file, at.clone()), format!("{who} returns `{returns}`"))
    .note("The server sends what `onRequest` returns, so every failure gets an answer you chose. The functions it calls can still return a `Result`.");
    let Some(response) = names.get(1) else {
        return diagnostic;
    };
    let names = names.join(", ");
    match function {
        Some(function) => diagnostic.suggest(
            "answer its failure: `response.answer` sends an `HttpError` with its status, and any other error as a 500",
            [Edit::replace(
                span(file, at),
                format!("({names}) => {function}({names}).catch((error) => ok({response}.answer(error)))"),
            )],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help(format!(
            "answer the failure where it's returned, with `.catch((error) => ok({response}.answer(error)))`"
        )),
    }
}

/// E0351: a function that can end without returning the value its type
/// promises.
pub(crate) fn missing_return(file: FileId, at: Range<usize>, ret: &str) -> Diagnostic {
    Diagnostic::error("E0351", "this function can end without returning a value")
        .primary(span(file, at), format!("it promises {} `{ret}`", article(ret)))
        .note("Every path through a function that returns something has to return it. A path that just ends would have to give back `null`, which isn't a value of the type.")
        .help("return a value on every path, or give the function a type that says the value may be absent")
}

/// E0520: a block arm in a `match` expression that doesn't leave.
pub(crate) fn block_arm_stays(file: FileId, at: Range<usize>) -> Diagnostic {
    let start = at.start..at.start + 1;
    Diagnostic::error(
        "E0520",
        "a block arm in a `match` expression has to leave",
    )
    .primary(span(file, start), "this block doesn't always end with `return`, `fail`, `break`, or `continue`")
    .note("A `match` expression's arm gives its value directly: `'paid' => 'Paid',`. A block gives no value, so it's allowed only when it leaves, such as an arm that logs before it returns: `else => { log('warning', 'unknown'); return response; },`.")
    .help("give the value directly, or end the block by leaving; for several steps that make a value, move them into a function and call it in the arm")
}

/// E0218: a getter's function that doesn't take `self` first.
pub(crate) fn getter_without_self(file: FileId, at: Range<usize>, name: &str) -> Diagnostic {
    Diagnostic::error("E0218", format!("the getter `{name}` doesn't take `self`"))
        .primary(span(file, at), "`self` should come first")
        .note("A getter computes a member from the value it's read on. Its function takes that value as `self`.")
        .help(format!("write it as a function of `self`: `getter {name}: … = (self) => …`"))
}

/// E0218: a getter's `self` annotated with another type.
pub(crate) fn getter_self_type(
    file: FileId,
    at: Range<usize>,
    name: &str,
    type_name: &str,
    written: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0218",
        format!("the getter `{name}` is on `{type_name}`, so its `self` is a `{type_name}`"),
    )
    .primary(span(file, at.clone()), format!("this says `{written}`"))
    .note("A getter belongs to the record type whose body it's in. Its `self` needs no type: it's always that type.")
    .suggest(
        "leave `self`'s type off",
        [Edit::replace(span(file, at), "")],
        Applicability::Mechanical,
    )
}

/// E0218: a getter's lambda repeating a return type.
pub(crate) fn getter_return_type(file: FileId, at: Range<usize>, name: &str) -> Diagnostic {
    Diagnostic::error(
        "E0218",
        format!("the getter `{name}`'s type is written once, after its name"),
    )
    .primary(span(file, at.clone()), "a second type")
    .note("`getter label: string = (self) => …` says the type before `=`, so the function after it doesn't repeat it.")
    .suggest(
        "remove it",
        [Edit::replace(span(file, at), "")],
        Applicability::Mechanical,
    )
}

/// E0220: a top-level `property` on a record type with a body.
pub(crate) fn property_on_record(
    file: FileId,
    at: Range<usize>,
    name: &str,
    type_name: &str,
    edits: Option<Vec<(Range<usize>, String)>>,
    same_visibility: bool,
) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        "E0220",
        format!("`{name}` is computed from a `{type_name}`, so it's a getter in `{type_name}`'s body"),
    )
    .primary(span(file, at), "a top-level `property`")
    .note(format!("A record type's body lists every member, stored or computed, so a reader sees all of `{type_name}` in one place. A top-level `property` is for a type without a record body, such as `string`."))
    .help(format!("move it into the body: `getter {name}: … = (self) => …`"));
    match edits {
        Some(edits) => diagnostic.suggest(
            "move it into the type's body",
            edits
                .into_iter()
                .map(|(range, text)| Edit::replace(span(file, range), text)),
            if same_visibility {
                Applicability::Mechanical
            } else {
                Applicability::NeedsReview
            },
        ),
        None => diagnostic,
    }
}

/// E0357: a `Secret` compared with `==`, which takes longer the more of
/// it matches.
pub(crate) fn secret_compared(
    file: FileId,
    at: Range<usize>,
    op: &str,
    left: &str,
    right: &str,
    text: bool,
) -> Diagnostic {
    let side = |value: &str| {
        if text {
            format!("bytes({value}.reveal())")
        } else {
            format!("{value}.reveal()")
        }
    };
    let call = format!("isEqualInConstantTime({}, {})", side(left), side(right));
    let call = if op == "==" {
        call
    } else {
        format!("{call} == false")
    };
    Diagnostic::error("E0357", format!("a `Secret` can't be compared with `{op}`"))
        .primary(span(file, at), "this compares a secret")
        .note("`==` stops at the first difference, so how long it takes tells an attacker how much of a guess was right.")
        .help(format!(
            "compare in constant time, after `import @skate.crypto [isEqualInConstantTime];`: `{call}`"
        ))
}

/// E0606: a `Secret` in a template interpolation.
pub(crate) fn secret_shown(file: FileId, at: Range<usize>, value: &str, ty: &str) -> Diagnostic {
    Diagnostic::error("E0606", format!("`{value}` is a `{ty}`, which a template never shows"))
        .primary(span(file, at), "this would put a secret in the text")
        .note("A `Secret` is shown nowhere, so it can't end up in a page, a message, or a log by accident.")
        .help(format!("if the text is meant to hold it, say so: `{value}.reveal()`"))
}

/// E0358: a `Secret` field in the type a profile's parameters are read
/// into.
pub(crate) fn secret_parameter(
    file: FileId,
    at: Range<usize>,
    ty: &str,
    field: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0358",
        format!("`{ty}.{field}` is a `Secret`, and `skate.toml` is no place for one"),
    )
    .primary(span(file, at), format!("`{ty}` is read from `skate.toml`"))
    .note("`skate.toml` is committed with the code, so a secret written in it is in every copy of the repository.")
    .help(format!(
        "move `{field}` into a type read with `Environment.decode`, and set it as an environment variable where the program runs"
    ))
}

/// E0304: `bytes` given to a WebSocket's `sendText`, or a `string` to its
/// `sendBytes`: each kind of message has its own verb, and the fix is the
/// other one (`method` is where the called name is written).
pub(crate) fn message_kind_send(
    file: FileId,
    at: Range<usize>,
    function: &str,
    to_bytes: bool,
    value: Option<&str>,
    method: Option<Range<usize>>,
) -> Diagnostic {
    let (sends, is, other, kind) = if to_bytes {
        ("text", "`bytes`", "sendBytes", "a binary message")
    } else {
        ("`bytes`", "a `string`", "sendText", "a text message")
    };
    let headline = match value {
        Some(value) => format!("`{function}` sends {sends}, and `{value}` is {is}"),
        None => format!("`{function}` sends {sends}, and this is {is}"),
    };
    let mut diagnostic = Diagnostic::error("E0304", headline)
        .primary(span(file, at.clone()), format!("this is {is}"))
        .note("A WebSocket message is text or binary, and each kind is sent by its own function.");
    diagnostic = match method {
        Some(method) => diagnostic.suggest(
            format!("send it as {kind} with `{other}`"),
            [Edit::replace(span(file, method), other)],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help(format!("send it as {kind} with `{other}`")),
    };
    match (to_bytes, value) {
        (false, Some(value)) => diagnostic.suggest(
            "or send the text's UTF-8 bytes as a binary message",
            [Edit::replace(span(file, at), format!("bytes({value})"))],
            Applicability::NeedsReview,
        ),
        _ => diagnostic,
    }
}

/// E0304: a function taking a `string` given to `WebSocketHandler.create`
/// as its `onBinaryMessage` (`binary`), or one taking `bytes` as its
/// `onTextMessage`: it was written for the other kind of message, and
/// the fix is giving it as that one's function (`label` is where the
/// argument's name is written, when it's named and the other isn't
/// given too).
pub(crate) fn message_kind_handler(
    file: FileId,
    at: Range<usize>,
    param: &str,
    other: &str,
    binary: bool,
    function: Option<&str>,
    label: Option<Range<usize>>,
) -> Diagnostic {
    let (given, takes, kind) = if binary {
        ("`bytes`", "a `string`", "text")
    } else {
        ("a `string`", "`bytes`", "binary")
    };
    let (headline, primary, fix) = match function {
        Some(function) => (
            format!("`{param}` is given {given}, and `{function}` takes {takes}"),
            format!("`{function}` takes {takes} after the state"),
            format!("give `{function}` the {kind} messages, as `{other}`"),
        ),
        None => (
            format!("`{param}` is given {given}, and this function takes {takes}"),
            format!("this takes {takes} after the state"),
            format!("give this function the {kind} messages, as `{other}`"),
        ),
    };
    let diagnostic = Diagnostic::error("E0304", headline)
        .primary(span(file, at), primary)
        .note("Text messages go to `onTextMessage` as a `string`, and binary messages to `onBinaryMessage` as `bytes`, which needn't be UTF-8.");
    match label {
        Some(label) => diagnostic.suggest(
            fix,
            [Edit::replace(span(file, label), other)],
            Applicability::NeedsReview,
        ),
        None => diagnostic.help(fix),
    }
}

/// The type an `html` or `xml` template makes.
fn markup_type(label: &str) -> &'static str {
    if label == "xml" { "Xml" } else { "Html" }
}
