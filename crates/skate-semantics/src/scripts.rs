//! What `skate run` needs of a script (decisions: *Scripts: entry point*,
//! *Scripts: arguments*, *Scripts: shebang*): a file that exports `main`,
//! whose parameters can each be filled from the command line, and whose
//! result it can report as an exit status.
//!
//! The checker judges a file that is a script by declaration: one
//! `skate.toml` names under `[scripts]`, or one starting with `#!`. Its
//! `main`'s parameters must each come from the command line (E0736), and
//! its result must be one `skate run` can report (E0739). Any other file's
//! `main` (a library's, a test harness's) isn't checked until something
//! runs it: `skate run` then asks [`problems`] the same.

use std::ops::Range;

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Span};
use skate_syntax::SyntaxKind::{BINDING_DECL, LAMBDA_EXPR, PARAM, PARAM_LIST};
use skate_syntax::{SyntaxNode, trimmed_range};

use crate::capabilities::classify;
use crate::collect::span;
use crate::ir::FunctionId;
use crate::types::{TypeId, TypeKind};
use crate::{Analysis, DefId, DefKind, Program};

/// A script's `main`, as `skate run` calls it.
#[derive(Debug, Clone)]
pub struct Main {
    pub def: DefId,
    pub params: Vec<Param>,
    /// It returns a `Result` (of nothing), rather than nothing.
    pub returns_result: bool,
    /// Its `///` comment, as Markdown.
    pub doc: Option<String>,
}

/// One of `main`'s parameters: one command-line argument.
#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: TypeId,
    /// Given a default: an option (`--name value`), left out at will.
    /// Without one: a positional argument, in order. The default as
    /// written, for `--help`.
    pub default: Option<String>,
    /// Where it's written, for a message about it.
    pub range: Range<usize>,
}

/// The `main` that `file` exports, if it exports one that is a function.
pub fn main_of(program: &Program, analysis: &Analysis, file: FileId) -> Option<Main> {
    let (index, def) = analysis.defs.iter().enumerate().find(|(_, def)| {
        def.file == file && def.name == "main" && def.exported && def.kind == DefKind::Function
    })?;
    let def_id = DefId(index as u32);
    let function = analysis
        .module
        .functions
        .iter()
        .find(|function| function.def == Some(def_id))?;
    let written = written_params(program, file, &def.range);
    let params = function
        .params
        .iter()
        .enumerate()
        .map(|(i, local)| {
            let local = &function.locals[local.0 as usize];
            let (range, default) = written.get(i).cloned().unwrap_or((0..0, None));
            Param {
                name: local.name.clone(),
                ty: local.ty,
                default,
                range,
            }
        })
        .collect();
    let returns_result = matches!(analysis.types.kind(function.ret), TypeKind::Result(..));
    let doc = analysis
        .docs
        .item_of(program, def)
        .and_then(|item| item.doc.as_ref())
        .map(|doc| doc.markdown.clone());
    Some(Main {
        def: def_id,
        params,
        returns_result,
        doc,
    })
}

/// Each parameter of the `main` declared at `range` in `file`: where it's
/// written, and its default as written, if it has one.
fn written_params(
    program: &Program,
    file: FileId,
    range: &Range<usize>,
) -> Vec<(Range<usize>, Option<String>)> {
    let parse = skate_syntax::parse(&program.files.get(file).text);
    let Some(decl) = parse.syntax_node().children().find(|node| {
        node.kind() == BINDING_DECL && {
            let at = trimmed_range(node);
            at.start <= range.start && range.end <= at.end
                || range.start <= at.start && at.end <= range.end
        }
    }) else {
        return Vec::new();
    };
    let Some(list) = decl
        .children()
        .find(|c| c.kind() == LAMBDA_EXPR)
        .and_then(|lambda| lambda.children().find(|c| c.kind() == PARAM_LIST))
    else {
        return Vec::new();
    };
    list.children()
        .filter(|c| c.kind() == PARAM)
        .map(|param: SyntaxNode| {
            let default = param
                .children()
                .find(|c| c.kind() == skate_syntax::SyntaxKind::DEFAULT)
                .and_then(|default| {
                    default
                        .children()
                        .last()
                        .map(|value| value.text().to_string().trim().to_string())
                });
            (trimmed_range(&param), default)
        })
        .collect()
}

/// Why a parameter's type can't come from the command line.
enum Refused {
    /// `Secret<…>`: it would show in `ps` and the shell's history.
    Secret,
    /// Anything else: the kind of thing it is, for the message.
    Other(String),
}

/// Whether `ty` is one a command-line argument can be read into: the
/// types a form field takes, read by the same decoder.
fn argument_type(analysis: &Analysis, ty: TypeId) -> Result<(), Refused> {
    let types = &analysis.types;
    match types.kind(ty) {
        TypeKind::Array(item) => match scalar(analysis, *item) {
            Ok(()) => Ok(()),
            Err(Refused::Secret) => Err(Refused::Secret),
            Err(Refused::Other(_)) => Err(Refused::Other(format!(
                "a list of `{}`",
                types.display(*item)
            ))),
        },
        TypeKind::Union(members) if members.contains(&types.null) => {
            for &member in members.iter().filter(|&&m| m != types.null) {
                scalar(analysis, member)?;
            }
            Ok(())
        }
        _ => scalar(analysis, ty),
    }
}

/// One value a single argument's text can be read as.
fn scalar(analysis: &Analysis, ty: TypeId) -> Result<(), Refused> {
    let types = &analysis.types;
    match types.kind(ty) {
        TypeKind::Int(_) | TypeKind::Float(_) | TypeKind::Decimal | TypeKind::Bool => Ok(()),
        TypeKind::Literal(_) => Ok(()),
        _ if ty == types.string => Ok(()),
        TypeKind::Named(decl, _) if Some(*decl) == types.timestamp_decl => Ok(()),
        TypeKind::Named(decl, _) if Some(*decl) == types.secret_decl => Err(Refused::Secret),
        TypeKind::Union(members)
            if members
                .iter()
                .all(|&m| matches!(types.kind(m), TypeKind::Literal(_))) =>
        {
            Ok(())
        }
        TypeKind::Named(decl, _) if types.decl(*decl).native => Err(Refused::Other(format!(
            "a `{}`, which the program makes",
            types.display(ty)
        ))),
        TypeKind::Named(..) | TypeKind::Record(_) => Err(Refused::Other("a record".into())),
        TypeKind::Map(..) => Err(Refused::Other("a `Map`".into())),
        TypeKind::Set(_) => Err(Refused::Other("a `Set`".into())),
        TypeKind::Function(_) => Err(Refused::Other("a function".into())),
        TypeKind::Array(_) => Err(Refused::Other("a list of lists".into())),
        TypeKind::Union(_) => Err(Refused::Other("a union of other types".into())),
        TypeKind::Bytes => Err(Refused::Other("`bytes`".into())),
        _ => Err(Refused::Other(format!("a `{}`", types.display(ty)))),
    }
}

/// The types a command-line argument may have, for a note.
const ARGUMENT_TYPES: &str = "`string`, an integer type, `float`, `decimal`, `boolean`, a union of literals such as `'list' | 'remove'`, a `Timestamp`, any of them `| null`, or a list of one of them";

/// E0736 for every exported `main`'s parameters, and the rules for a
/// file that is a script by declaration: one starting with `#!` must
/// export a `main` (E0024), and a script's `main` must return nothing or
/// a `Result` of nothing (E0739).
pub(crate) fn check(program: &Program, analysis: &mut Analysis) {
    for info in &program.infos {
        if info.is_std || info.is_test {
            continue;
        }
        let file = info.id;
        let main = main_of(program, analysis, file);
        let shebang = program.files.get(file).text.starts_with("#!");
        let declared = program.scripts.iter().any(|(_, f)| *f == file);
        let Some(main) = main else {
            if shebang {
                analysis
                    .diagnostics
                    .push(no_main_for_shebang(program, file));
            }
            continue;
        };
        if shebang || declared {
            let found = parameter_problems(analysis, file, &main);
            analysis.diagnostics.extend(found);
            if let Some(problem) = result_problem(program, analysis, file, &main) {
                analysis.diagnostics.push(problem);
            }
        }
    }
    let found = top_level_problems(program, analysis);
    analysis.diagnostics.extend(found);
}

/// The capabilities a script's table can grant beyond the program's:
/// `[scripts.<name>.files]`, `.network` and `.commands`.
const SCRIPT_GRANTS: &[&str] = &["files", "network", "commands"];

/// E0783 for each top-level constant of a project file that only scripts
/// reach whose computation reaches a standard-library function needing
/// what a script's table grants (decisions: *A script's top level needs
/// no grant*). Every command that loads the project computes those
/// values, with the program's grants; a script's own apply only from
/// its `main` on, under `skate run`. A file the program reaches too is
/// the program's, and its top level rightly runs with its grants.
fn top_level_problems(program: &Program, analysis: &Analysis) -> Vec<Diagnostic> {
    if program.scripts.is_empty() {
        return Vec::new();
    }
    let programs = program
        .entrypoint
        .map(|entry| program.reached(&[entry]))
        .unwrap_or_default();
    // Each file only scripts reach, with the first script, in
    // `skate.toml`'s order, that reaches it.
    let mut owners: Vec<(FileId, &str)> = Vec::new();
    for (name, script) in &program.scripts {
        for file in program.reached(&[*script]) {
            let info = program.info(file);
            if info.is_std || info.is_test || info.package.is_some() || programs.contains(&file) {
                continue;
            }
            if !owners.iter().any(|(f, _)| *f == file) {
                owners.push((file, name));
            }
        }
    }
    let module = &analysis.module;
    // Another top-level constant's computation is its own: each is
    // reported where it calls, once.
    let inits: std::collections::HashSet<FunctionId> =
        module.globals.iter().map(|g| g.init).collect();
    let mut found = Vec::new();
    for global in &module.globals {
        let def = analysis.def(global.def);
        let Some(&(_, script)) = owners.iter().find(|(f, _)| *f == def.file) else {
            continue;
        };
        let root = global.init;
        let trace =
            crate::reach::trace_from(module, &[root], &|id| id == root || !inits.contains(&id));
        let needing = (0..module.functions.len())
            .map(|i| FunctionId(i as u32))
            .filter(|&id| trace.reached[id.0 as usize] && !inits.contains(&id))
            .filter(|&id| {
                classify(module.symbol(id))
                    .iter()
                    .any(|c| SCRIPT_GRANTS.contains(c))
            })
            .map(|id| trace.trace_path(id))
            .min_by_key(Vec::len);
        let Some(path) = needing else {
            continue;
        };
        found.push(top_level_problem(program, analysis, global, script, &path));
    }
    found
}

/// E0783 for `global`, in the file of `script`, whose value reaches a
/// standard-library function needing a grant along `path`, from its
/// computation to that function.
fn top_level_problem(
    program: &Program,
    analysis: &Analysis,
    global: &crate::ir::Global,
    script: &str,
    path: &[FunctionId],
) -> Diagnostic {
    let module = &analysis.module;
    let def = analysis.def(global.def);
    let is_std = |id: FunctionId| program.info(module.function(id).file).is_std;
    // The calls as the reader wrote them: their own named functions, up
    // to the first of the standard library's, which is what they called.
    let cut = path
        .iter()
        .position(|&id| is_std(id))
        .unwrap_or(path.len() - 1);
    let called = shown_std_name(module.symbol(path[cut]));
    let own: Vec<FunctionId> = path[1..cut]
        .iter()
        .copied()
        .filter(|&id| module.function(id).def.is_some())
        .collect();
    let mut chain = vec![format!("`{}`", def.name)];
    chain.extend(
        own.iter()
            .map(|&id| format!("`{}`", analysis.def(module.function(id).def.unwrap()).name)),
    );
    chain.push(format!("`{called}`"));
    let at = span(def.file, def.name_range.clone());
    let mut diagnostic = Diagnostic::error(
        "E0783",
        format!(
            "compute `{}` inside `main`, where the `{script}` script's permissions apply: at the top level it calls `{called}`",
            def.name
        ),
    )
    .primary(
        at,
        if own.is_empty() {
            format!("calls `{called}` as the project loads")
        } else {
            format!("calls {} as the project loads", chain[1..].join(" → "))
        },
    );
    for &id in &own {
        let callee = analysis.def(module.function(id).def.unwrap());
        diagnostic = diagnostic.secondary(
            span(callee.file, callee.name_range.clone()),
            format!("called at the top level, calls `{called}`"),
        );
    }
    let text = &program.files.get(def.file).text;
    let written = text
        .get(def.range.clone())
        .map(|t| t.trim().trim_start_matches("export ").trim_end_matches(';'))
        .filter(|t| !t.contains('\n') && t.len() <= 100);
    let help = match written {
        Some(written) => format!(
            "move the declaration into `main`'s body, `{written};`, and pass `{}` to anything else that uses it",
            def.name
        ),
        None => format!(
            "move the declaration of `{}` into `main`'s body, and pass `{}` to anything else that uses it",
            def.name, def.name
        ),
    };
    diagnostic
        .note(format!(
            "Every command that loads the project, including `skate serve` and `skate test`, computes each script's top-level constants with the program's permissions. The permissions in `[scripts.{script}]` apply only once `main` starts, under `skate run {script}`."
        ))
        .help(help)
}

/// `Command.configure` for `@skate.command.Command.configure`: the name
/// a reader writes.
fn shown_std_name(symbol: &str) -> &str {
    symbol
        .trim_start_matches('@')
        .splitn(3, '.')
        .nth(2)
        .unwrap_or(symbol)
}

/// What stops `skate run` running `file`: no `main` (E0738), a
/// parameter the command line can't give (E0736), or a result it can't
/// report (E0739). The checker has said so already for a file that is a
/// script by declaration; this says it for any file run.
pub fn problems(program: &Program, analysis: &Analysis, file: FileId) -> Vec<Diagnostic> {
    match main_of(program, analysis, file) {
        None => vec![no_main(program, file)],
        Some(main) => {
            let mut found = parameter_problems(analysis, file, &main);
            found.extend(result_problem(program, analysis, file, &main));
            // Each said once, though a declared script's are in the
            // analysis too.
            found.retain(|problem| {
                !analysis
                    .diagnostics
                    .iter()
                    .any(|d| d.code == problem.code && d.primary_span() == problem.primary_span())
            });
            found
        }
    }
}

fn parameter_problems(analysis: &Analysis, file: FileId, main: &Main) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for param in &main.params {
        let at = span(file, param.range.clone());
        if param.name == "help" {
            found.push(
                Diagnostic::error(
                    "E0736",
                    "rename `main`'s parameter `help`: `skate run` keeps `--help` for itself",
                )
                .primary(at, "the parameter `help`")
                .note("`skate run <script> --help` prints the script's usage, built from `main`'s parameters and its `///` comment, and runs nothing, so no parameter can be given as `--help`.")
                .help("give it another name, such as `topic`"),
            );
            continue;
        }
        let shown = analysis.types.display(param.ty);
        match argument_type(analysis, param.ty) {
            Ok(()) => {}
            Err(Refused::Secret) => found.push(
                Diagnostic::error(
                    "E0736",
                    format!(
                        "read `{}` from the environment: a `{shown}` can't come from the command line",
                        param.name
                    ),
                )
                .primary(at, "a secret, as an argument")
                .note("Command-line arguments show in `ps` and stay in the shell's history, so a secret given as one is no longer a secret.")
                .help(format!(
                    "drop the parameter and decode it at the top level: `type Settings = {{ {}: {shown} }};` then `constant settings = try Environment.decode(Settings, Environment.read());`, with `Environment` from `@skate.process`",
                    param.name
                )),
            ),
            Err(Refused::Other(what)) => found.push(
                Diagnostic::error(
                    "E0736",
                    format!(
                        "give `main` arguments it can read from the command line: `{}` is {what}",
                        param.name
                    ),
                )
                .primary(at, format!("`{shown}` can't come from the command line"))
                .note(format!(
                    "`skate run` fills each of `main`'s parameters from one command-line argument, which is text. It reads text as {ARGUMENT_TYPES}."
                ))
                .help(match fields_as_parameters(analysis, param.ty) {
                    Some((parameters, built)) => format!(
                        "give `main` a parameter for each field, `{parameters}`, and build the `{shown}` inside it: `{built}`"
                    ),
                    None => format!(
                        "give `main` one parameter for each value it needs, of those types, and build the `{shown}` inside it"
                    ),
                }),
            ),
        }
    }
    found
}

/// A record type's fields as `main`'s parameters, `title: string, body:
/// string`, and the record built from them, `Entry({ title, body })`:
/// when every field can come from the command line.
fn fields_as_parameters(analysis: &Analysis, ty: TypeId) -> Option<(String, String)> {
    let TypeKind::Named(decl, args) = analysis.types.kind(ty) else {
        return None;
    };
    let decl_info = analysis.types.decl(*decl);
    if !args.is_empty() || decl_info.fields.is_empty() || decl_info.native {
        return None;
    }
    let mut parameters = Vec::new();
    let mut names = Vec::new();
    for field in &decl_info.fields {
        argument_type(analysis, field.ty).ok()?;
        parameters.push(format!(
            "{}: {}",
            field.name,
            analysis.types.display(field.ty)
        ));
        names.push(field.name.clone());
    }
    Some((
        parameters.join(", "),
        format!("{}({{ {} }})", decl_info.name, names.join(", ")),
    ))
}

/// E0739: a script's `main` returns something `skate run` can't report.
fn result_problem(
    program: &Program,
    analysis: &Analysis,
    file: FileId,
    main: &Main,
) -> Option<Diagnostic> {
    let types = &analysis.types;
    let function = analysis
        .module
        .functions
        .iter()
        .find(|function| function.def == Some(main.def))?;
    let ret = function.ret;
    let fine = match types.kind(ret) {
        TypeKind::Void => true,
        TypeKind::Result(value, _) => matches!(types.kind(*value), TypeKind::Void),
        _ => false,
    };
    if fine {
        return None;
    }
    let def = analysis.def(main.def);
    let name = program.files.get(file).name.clone();
    Some(
        Diagnostic::error(
            "E0739",
            format!(
                "make `main` in {name} return `void` or `Result<void, Error>`: `skate run` can't report the `{}` it returns",
                types.display(ret)
            ),
        )
        .primary(span(file, def.name_range.clone()), "run by `skate run`")
        .note("`skate run` reports how a script ended as its exit status: 0 when `main` succeeds, 1 with the failure it returns. Nothing would read a value that `main` returned.")
        .help("show the value instead of returning it: `print(`{value}`)`, with `print` from `@skate.io`, then return nothing"),
    )
}

/// E0738: `skate run`'s file exports no `main`.
fn no_main(program: &Program, file: FileId) -> Diagnostic {
    let name = program.files.get(file).name.clone();
    let end = program.files.get(file).text.len();
    Diagnostic::error(
        "E0738",
        format!("export a `main` from {name} for `skate run` to call"),
    )
    .primary(span(file, end..end), "no `main` here")
    .note("`skate run` computes the file's top-level constants, then calls the `main` it exports, with the command line as its arguments.")
    .suggest(
        "add one",
        [Edit::insert(
            Span {
                file,
                start: end,
                end,
            },
            ADD_MAIN,
        )],
        Applicability::NeedsReview,
    )
}

/// What a script with nothing in it yet exports.
const ADD_MAIN: &str =
    "\nexport constant main = (): Result<void, Error> => {\n    // what the script does\n};\n";

/// E0024: a file starting with `#!` that exports no `main` to run.
fn no_main_for_shebang(program: &Program, file: FileId) -> Diagnostic {
    let text = &program.files.get(file).text;
    let line = text.find('\n').unwrap_or(text.len());
    let end = text.len();
    Diagnostic::error(
        "E0024",
        "export a `main` for the `#!` line to run, or remove the line",
    )
    .primary(span(file, 0..line), "runs the file as a script")
    .note("`#!` asks the system to run the file with `skate-run`, which calls the `main` the file exports. This file exports none, so running it could only fail.")
    .suggest(
        "add a `main`",
        [Edit::insert(
            Span {
                file,
                start: end,
                end,
            },
            ADD_MAIN,
        )],
        Applicability::NeedsReview,
    )
    .suggest(
        "remove the line",
        [Edit::replace(
            Span {
                file,
                start: 0,
                end: (line + 1).min(end),
            },
            "",
        )],
        Applicability::NeedsReview,
    )
}

/// What `skate.toml`'s `[scripts]` gets wrong about the code, for `skate
/// check`: a script whose `entrypoint` names no file (E0737), or a file
/// that exports no `main` (E0738). `config_file` is `skate.toml`'s id,
/// which the spans are in.
pub fn check_declared(
    program: &Program,
    analysis: &Analysis,
    config: &skate_config::Config,
    config_file: FileId,
) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for script in &config.scripts {
        let at = Span {
            file: config_file,
            start: script.entrypoint_at.start,
            end: script.entrypoint_at.end,
        };
        let heading = format!("[scripts.{}]", script.name);
        let source = config.project.source.trim_end_matches('/');
        let Some((_, file)) = program
            .scripts
            .iter()
            .find(|(name, _)| *name == script.name)
        else {
            let wanted = format!("{source}/{}", script.entrypoint);
            let stem = std::path::Path::new(&script.entrypoint)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let near = program
                .infos
                .iter()
                .filter(|info| !info.is_std && info.package.is_none() && !info.is_test)
                .map(|info| program.files.get(info.id).name.clone())
                .find(|name| name.ends_with(&format!("/{stem}")));
            let diagnostic = Diagnostic::error(
                "E0737",
                format!("point `{heading} entrypoint` at the script's file: there's no `{wanted}`"),
            )
            .primary(at, "no such file")
            .note(format!(
                "A script's `entrypoint` is relative to `[project] source`, `{source}/`, as the project's own `entrypoint` is."
            ));
            let relative =
                near.and_then(|name| name.strip_prefix(&format!("{source}/")).map(str::to_string));
            found.push(match relative {
                Some(relative) => diagnostic.suggest(
                    format!("name `{source}/{relative}`"),
                    [Edit::replace(at, format!("'{relative}'"))],
                    Applicability::NeedsReview,
                ),
                None => diagnostic.help(format!(
                    "create `{wanted}`, exporting the `main` it runs, or name an existing file under `{source}/`"
                )),
            });
            continue;
        };
        if main_of(program, analysis, *file).is_none() {
            let name = program.files.get(*file).name.clone();
            found.push(
                Diagnostic::error(
                    "E0738",
                    format!(
                        "export a `main` from {name} for `skate run {}` to call",
                        script.name
                    ),
                )
                .primary(at, "a file with no `main`")
                .note("`skate run` computes the file's top-level constants, then calls the `main` it exports, with the command line as its arguments.")
                .help(format!(
                    "add `export constant main = (): Result<void, Error> => {{}};` to {name}, with what the script does in its body"
                )),
            );
        }
    }
    found
}
