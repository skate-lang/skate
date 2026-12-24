//! A script's command line (decisions: *Scripts: arguments*): `main`'s
//! parameters are its arguments. One without a default is positional, in
//! order; one with a default is an option, `--name value` or
//! `--name=value`, and left out takes its default. A `boolean` is a flag,
//! an array repeats, and a last `string[]` takes the remaining arguments.
//! `--` ends the options, and `--help` is the runner's.
//!
//! The whole line is read before anything runs, so a line that doesn't
//! fit `main` refuses with nothing done: [`read`] works on the text
//! alone, and [`values`] reads each word into its parameter's type with
//! the decoder a form's fields use, then computes the defaults left out.

use skate_bytecode::{Code, TypeDesc};
use skate_diagnostics::{Diagnostic, FileId};
use skate_semantics::types::{TypeId, TypeKind};
use skate_semantics::{Analysis, Program};
use skate_vm::{Json, Trap, Value};

use crate::compiled::{CompiledScript, ScriptDefault, ScriptParameter};

/// What `file`'s `main` takes and returns, for `skate run` to call it:
/// or why it can't be run (E0738, E0739).
pub fn describe(
    program: &Program,
    analysis: &Analysis,
    file: FileId,
    name: Option<String>,
) -> Result<CompiledScript, Vec<Diagnostic>> {
    let problems = skate_semantics::scripts::problems(program, analysis, file);
    if !problems.is_empty() {
        return Err(problems);
    }
    let main = skate_semantics::scripts::main_of(program, analysis, file)
        .expect("a `main`, or a problem saying there's none");
    let module = &analysis.module;
    let symbol = |name: &str| {
        module
            .functions
            .iter()
            .position(|f| f.file == file && f.name == name)
            .map(|i| {
                module
                    .symbol(skate_semantics::ir::FunctionId(i as u32))
                    .to_string()
            })
    };
    let info = program.info(file);
    Ok(CompiledScript {
        name,
        module: info.module.clone(),
        file: program.files.get(file).name.clone(),
        main: format!("{}.main", info.module),
        parameters: main
            .params
            .iter()
            .map(|param| ScriptParameter {
                name: param.name.clone(),
                ty: argument_desc(analysis, param.ty),
                shown: analysis.types.display(param.ty),
                default: param.default.as_ref().map(|written| ScriptDefault {
                    function: symbol(&format!("main#default.{}", param.name)).unwrap_or_default(),
                    written: written.clone(),
                }),
            })
            .collect(),
        returns_result: main.returns_result,
        doc: main.doc,
    })
}

/// What a command-line argument's text is read as. The checker has let
/// through only the types a form field takes (E0736).
fn argument_desc(analysis: &Analysis, ty: TypeId) -> TypeDesc {
    let types = &analysis.types;
    match types.kind(ty) {
        TypeKind::Null => TypeDesc::Null,
        TypeKind::Bool => TypeDesc::Bool,
        TypeKind::Int(kind) => TypeDesc::Int(skate_compile::int_width(*kind)),
        TypeKind::Float(kind) => TypeDesc::Float(skate_compile::float_width(*kind)),
        TypeKind::Decimal => TypeDesc::Decimal,
        _ if ty == types.string => TypeDesc::String,
        TypeKind::Literal(skate_semantics::types::Lit::String(text)) => {
            TypeDesc::StrLiteral(text.clone())
        }
        TypeKind::Literal(skate_semantics::types::Lit::Int {
            negative,
            magnitude,
        }) => {
            let value = *magnitude as i128;
            TypeDesc::IntLiteral(if *negative { -value } else { value })
        }
        TypeKind::Literal(skate_semantics::types::Lit::Bool(value)) => {
            TypeDesc::BoolLiteral(*value)
        }
        TypeKind::Array(item) => TypeDesc::Array(Box::new(argument_desc(analysis, *item))),
        TypeKind::Union(members) => TypeDesc::Union(
            members
                .iter()
                .map(|&member| argument_desc(analysis, member))
                .collect(),
        ),
        TypeKind::Named(decl, _) if Some(*decl) == types.timestamp_decl => TypeDesc::Timestamp,
        _ => TypeDesc::Other(types.display(ty)),
    }
}

/// What the command line gave one parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Given {
    /// Nothing: an option takes its default, a last `string[]` is empty.
    Nothing,
    One(String),
    /// A repeated option, or the remaining arguments.
    Many(Vec<String>),
}

/// The command line, read against `main`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// `--help`: print the usage, run nothing.
    Help,
    /// What each parameter was given, in `main`'s order.
    Arguments(Vec<Given>),
}

/// A command line that doesn't fit `main`: what's wrong, said for the
/// person who typed it. The runner adds the usage and "Nothing was run."
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub message: String,
    /// A line more: the fix, when there's one to name.
    pub help: Option<String>,
}

fn refuse(message: impl Into<String>, help: Option<String>) -> Refusal {
    Refusal {
        message: message.into(),
        help,
    }
}

/// Whether the last parameter takes the remaining arguments: a `string[]`
/// with no default.
fn rest(script: &CompiledScript) -> Option<usize> {
    let last = script.parameters.len().checked_sub(1)?;
    let parameter = &script.parameters[last];
    (parameter.default.is_none()
        && matches!(&parameter.ty, TypeDesc::Array(item) if **item == TypeDesc::String))
    .then_some(last)
}

/// Reads the words after the script's name against its `main`.
pub fn read(script: &CompiledScript, words: &[String]) -> Result<Line, Refusal> {
    let parameters = &script.parameters;
    let rest = rest(script);
    let mut given: Vec<Given> = vec![Given::Nothing; parameters.len()];
    let mut positional: Vec<String> = Vec::new();
    let mut options_ended = false;
    let mut words = words.iter();
    while let Some(word) = words.next() {
        if options_ended {
            positional.push(word.clone());
            continue;
        }
        if word == "--" {
            options_ended = true;
            continue;
        }
        if word == "--help" {
            return Ok(Line::Help);
        }
        if let Some(option) = word.strip_prefix("--") {
            let (name, value) = match option.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (option, None),
            };
            // The option's name is a name the user typed, so it's
            // composed like one (pasted text may be decomposed); its
            // value is data, and kept as given.
            let name = &*skate_syntax::names::normalized(name);
            let Some(index) = parameters.iter().position(|p| p.name == name) else {
                return Err(unknown_option(script, name));
            };
            let parameter = &parameters[index];
            if parameter.default.is_none() {
                return Err(refuse(
                    format!(
                        "`{name}` is given by its place, not as `--{name}`: it has no default, so it's positional"
                    ),
                    Some(format!(
                        "write its value alone, where `<{name}>` is in the usage"
                    )),
                ));
            }
            let value = match value {
                Some(value) => value,
                None if parameter.is_flag() => "true".to_string(),
                None => match words.next() {
                    Some(value) => value.clone(),
                    None => {
                        return Err(refuse(
                            format!("`--{name}` needs a value: a `{}`", parameter.shown),
                            Some(format!("write it after the option: `--{name} <value>`")),
                        ));
                    }
                },
            };
            given[index] = match std::mem::replace(&mut given[index], Given::Nothing) {
                Given::Nothing if parameter.repeats() => Given::Many(vec![value]),
                Given::Many(mut values) if parameter.repeats() => {
                    values.push(value);
                    Given::Many(values)
                }
                Given::Nothing => Given::One(value),
                _ => {
                    return Err(refuse(
                        format!("`--{name}` is given twice, and it takes one value"),
                        Some(format!("give `--{name}` once")),
                    ));
                }
            };
            continue;
        }
        if word.len() > 1 && word.starts_with('-') && !looks_like_a_number(word) {
            return Err(refuse(
                format!("`{word}` isn't an option: options are written in full, as `--name`"),
                options_help(script),
            ));
        }
        positional.push(word.clone());
    }
    let wanted: Vec<usize> = (0..parameters.len())
        .filter(|&i| parameters[i].default.is_none() && Some(i) != rest)
        .collect();
    let mut words = positional.into_iter();
    for &index in &wanted {
        match words.next() {
            Some(word) => {
                given[index] = if parameters[index].repeats() {
                    Given::Many(vec![word])
                } else {
                    Given::One(word)
                };
            }
            None => {
                let name = &parameters[index].name;
                return Err(refuse(
                    format!(
                        "`{name}` is missing: `main` needs a `{}` for it",
                        parameters[index].shown
                    ),
                    Some(format!("give it where `<{name}>` is in the usage")),
                ));
            }
        }
    }
    let left: Vec<String> = words.collect();
    match rest {
        Some(index) => given[index] = Given::Many(left),
        None if !left.is_empty() => {
            return Err(refuse(
                format!(
                    "`{}` is one argument too many: `main` takes {}",
                    left[0],
                    count(wanted.len(), "positional argument")
                ),
                Some(
                    "an option is written `--name value`; to pass a word starting with `-` as an argument, put `--` before it"
                        .to_string(),
                ),
            ));
        }
        None => {}
    }
    Ok(Line::Arguments(given))
}

fn looks_like_a_number(word: &str) -> bool {
    word[1..]
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit() || c == '.')
}

fn count(n: usize, what: &str) -> String {
    match n {
        0 => format!("no {what}s"),
        1 => format!("1 {what}"),
        n => format!("{n} {what}s"),
    }
}

/// An option `main` doesn't have, with the one meant when it's close:
/// spelt with hyphens rather than as the parameter is, or misspelt.
fn unknown_option(script: &CompiledScript, name: &str) -> Refusal {
    let options: Vec<&ScriptParameter> = script
        .parameters
        .iter()
        .filter(|p| p.default.is_some())
        .collect();
    let camel = camel_case(name);
    if let Some(meant) = options.iter().find(|p| p.name == camel) {
        return refuse(
            format!(
                "`--{name}` must be spelt as the parameter is: `--{}`",
                meant.name
            ),
            Some(format!("write `--{}`", meant.name)),
        );
    }
    let close = options
        .iter()
        .find(|p| skate_config::close_enough(&p.name, name));
    let listed = listed(
        options
            .iter()
            .map(|p| format!("`--{}`", p.name))
            .chain(["`--help`".to_string()]),
    );
    refuse(
        format!("`main` in {} has no option `--{name}`", script.file),
        Some(match close {
            Some(meant) => format!("did you mean `--{}`? Its options are {listed}", meant.name),
            None => format!("its options are {listed}"),
        }),
    )
}

fn options_help(script: &CompiledScript) -> Option<String> {
    let options: Vec<String> = script
        .parameters
        .iter()
        .filter(|p| p.default.is_some())
        .map(|p| format!("`--{}`", p.name))
        .chain(["`--help`".to_string()])
        .collect();
    Some(format!("its options are {}", listed(options.into_iter())))
}

fn listed(items: impl Iterator<Item = String>) -> String {
    let items: Vec<String> = items.collect();
    match items.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [one, other] => format!("{one} and {other}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// `dry-run` as the parameter would be written: `dryRun`.
fn camel_case(name: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for c in name.chars() {
        if c == '-' || c == '_' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// The usage line: `skate run prune <before> [--batch <integer>] [--dryRun]`.
/// `invoked` is the script as it was named.
pub fn usage(script: &CompiledScript, invoked: &str) -> String {
    let rest = rest(script);
    let mut line = format!("skate run {invoked}");
    for (index, parameter) in script.parameters.iter().enumerate() {
        let name = &parameter.name;
        if Some(index) == rest {
            line.push_str(&format!(" [<{name}>...]"));
        } else if parameter.default.is_none() {
            line.push_str(&format!(" <{name}>"));
        } else if parameter.is_flag() {
            line.push_str(&format!(" [--{name}]"));
        } else if parameter.repeats() {
            line.push_str(&format!(" [--{name} <{}>]...", item_shown(parameter)));
        } else {
            line.push_str(&format!(" [--{name} <{}>]", parameter.shown));
        }
    }
    line
}

/// An array parameter's item type, as written.
fn item_shown(parameter: &ScriptParameter) -> String {
    parameter
        .shown
        .strip_suffix("[]")
        .unwrap_or(&parameter.shown)
        .to_string()
}

/// What `--help` prints: `main`'s doc comment, the usage, then each
/// argument and option with its type and default.
pub fn help(script: &CompiledScript, invoked: &str) -> String {
    let mut out = String::new();
    if let Some(doc) = &script.doc {
        out.push_str(doc.trim_end());
        out.push_str("\n\n");
    }
    out.push_str(&format!("Usage: {}\n", usage(script, invoked)));
    let rest = rest(script);
    let arguments: Vec<(String, String)> = script
        .parameters
        .iter()
        .enumerate()
        .filter(|(_, p)| p.default.is_none())
        .map(|(index, p)| {
            if Some(index) == rest {
                (
                    format!("[<{}>...]", p.name),
                    "the remaining arguments".to_string(),
                )
            } else {
                (format!("<{}>", p.name), format!("a `{}`", p.shown))
            }
        })
        .collect();
    let mut options: Vec<(String, String)> = script
        .parameters
        .iter()
        .filter_map(|p| {
            let written = &p.default.as_ref()?.written;
            let left = if p.is_flag() {
                format!("--{}", p.name)
            } else if p.repeats() {
                format!("--{} <{}>", p.name, item_shown(p))
            } else {
                format!("--{} <{}>", p.name, p.shown)
            };
            let right = if p.repeats() {
                format!("given once for each; default: {written}")
            } else {
                format!("default: {written}")
            };
            Some((left, right))
        })
        .collect();
    options.push((
        "--help".to_string(),
        "show this and run nothing".to_string(),
    ));
    let width = arguments
        .iter()
        .chain(&options)
        .map(|(left, _)| left.len())
        .max()
        .unwrap_or(0);
    if !arguments.is_empty() {
        out.push_str("\nArguments:\n");
        for (left, right) in &arguments {
            out.push_str(&format!("  {left:<width$}   {right}\n"));
        }
    }
    out.push_str("\nOptions:\n");
    for (left, right) in &options {
        out.push_str(&format!("  {left:<width$}   {right}\n"));
    }
    out
}

/// Each word read into its parameter's type, by the decoder a form's
/// fields use, before anything runs: `None` for an option left out,
/// whose default [`complete`] computes. `vm` is any VM over the
/// program's code; nothing is run on it.
pub fn decode(
    vm: &skate_vm::Vm<'_>,
    script: &CompiledScript,
    given: &[Given],
) -> Result<Vec<Option<Value>>, Refusal> {
    let mut read: Vec<Option<Value>> = Vec::with_capacity(given.len());
    for (parameter, given) in script.parameters.iter().zip(given) {
        let text = match given {
            Given::Nothing if parameter.default.is_some() => {
                read.push(None);
                continue;
            }
            Given::Nothing => Value::json(Json::Array(Vec::new())),
            Given::One(word) => Value::json(Json::String(word.clone())),
            Given::Many(words) => Value::json(Json::Array(
                words
                    .iter()
                    .map(|word| Value::json(Json::String(word.clone())))
                    .collect(),
            )),
        };
        // The words are the command line's, read before any run: a
        // limit stops nothing here, but would be said if one did.
        let decoded = skate_std::json::decode_form(vm, &parameter.ty, &text, false, Some(1))
            .map_err(|trap| refuse(trap.message, None))?;
        match decoded {
            Ok(value) => read.push(Some(value)),
            Err(issues) => {
                let (path, reason) = issues.list.into_iter().next().unwrap_or_default();
                let at = match path.trim_start_matches('/').parse::<usize>() {
                    Ok(index) if !path.is_empty() => {
                        format!("`{}`'s value {}", parameter.name, index + 1)
                    }
                    _ => format!("`{}`", parameter.name),
                };
                return Err(refuse(format!("{at} {reason}"), shape_help(&parameter.ty)));
            }
        }
    }
    Ok(read)
}

/// The values `main` is called with: what [`decode`] read, and each
/// default left out computed from the parameters before it, in order, on
/// `run`, the run that then calls `main`.
pub fn complete(
    run: &mut crate::Run<'_>,
    code: &Code,
    script: &CompiledScript,
    read: Vec<Option<Value>>,
) -> Result<Vec<Value>, Trap> {
    let mut values: Vec<Value> = Vec::with_capacity(read.len());
    for (parameter, value) in script.parameters.iter().zip(read) {
        let value = match value {
            Some(value) => value,
            None => {
                let symbol = parameter
                    .default
                    .as_ref()
                    .map_or("", |default| default.function.as_str());
                let function = code
                    .functions
                    .iter()
                    .position(|f| f.symbol == symbol)
                    .ok_or_else(|| {
                        Trap::new(
                            skate_vm::TrapKind::Unreachable,
                            format!(
                                "the default of `{}` wasn't compiled (a compiler bug)",
                                parameter.name
                            ),
                        )
                    })?;
                run.call(function as u32, values.clone())?
            }
        };
        values.push(value);
    }
    Ok(values)
}

/// How a value of `ty` is written on the command line, when its type is
/// one people mistype.
fn shape_help(ty: &TypeDesc) -> Option<String> {
    match ty {
        TypeDesc::Timestamp => {
            Some("a `Timestamp` is written as `2026-01-01T00:00:00Z`".to_string())
        }
        TypeDesc::Bool => Some("a `boolean` is `true` or `false`".to_string()),
        TypeDesc::Array(item) => shape_help(item),
        TypeDesc::Union(members) => members.iter().find_map(shape_help),
        _ => None,
    }
}
