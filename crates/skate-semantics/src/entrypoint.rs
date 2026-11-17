//! What the server reads from the entrypoint (decisions: *Application
//! value*): the constant it exports as `app`, an `Application` from
//! `@skate.http`, holding the context and the functions the server
//! calls.
//!
//! `skate check` judges what it can see in the file: an `app` that isn't
//! an `Application` (E0710), a `main` of the old request shape left in
//! its place (E0725), and an `Application` the server will never read
//! (E0726). An entrypoint with no trace of an application isn't judged
//! here: the checker doesn't know which command will run the file, and a
//! library's has none. `skate serve` and `skate build` refuse that one
//! (E0727), with the line [`serving`] builds.

use std::collections::HashSet;

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId};
use skate_syntax::SyntaxKind::{IMPORT_ITEM, NAME, NAME_REF};

use crate::collect::span;
use crate::types::{TypeId, TypeKind};
use crate::{Analysis, DefId, DefKind, Program};

/// Whether `ty` is `@skate.http`'s type `name`.
fn is_http(program: &Program, analysis: &Analysis, ty: TypeId, name: &str) -> bool {
    match analysis.types.kind(ty) {
        TypeKind::Named(decl, _) => {
            let decl = analysis.types.decl(*decl);
            decl.name == name && program.info(decl.file).module == "@skate.http"
        }
        _ => false,
    }
}

/// The index among the program's top-level constants of the one the
/// server serves: the entrypoint's exported `app`, when it's an
/// `Application`.
pub fn app_global(program: &Program, analysis: &Analysis) -> Option<u32> {
    let entry = program.entrypoint?;
    analysis
        .module
        .globals
        .iter()
        .position(|global| {
            let def = analysis.def(global.def);
            def.file == entry
                && def.name == "app"
                && def.exported
                && is_http(program, analysis, global.ty, "Application")
        })
        .map(|index| index as u32)
}

/// A top-level function of the entrypoint that could answer requests.
struct Handler {
    name: String,
    /// It takes a context first, of this type, then the request and the
    /// response; or only the request and the response.
    context: Option<TypeId>,
    /// Its parameters' names, which its file can't have taken.
    params: Vec<String>,
    /// It returns a `Result<Response, …>` rather than a `Response`.
    returns_result: bool,
}

fn handlers(program: &Program, analysis: &Analysis, entry: FileId) -> Vec<Handler> {
    let mut found = Vec::new();
    for function in &analysis.module.functions {
        let Some(def) = function.def.filter(|_| function.file == entry) else {
            continue;
        };
        let def = analysis.def(def);
        if def.kind != DefKind::Function {
            continue;
        }
        let params: Vec<_> = function
            .params
            .iter()
            .map(|&p| &function.locals[p.0 as usize])
            .collect();
        let response = |ty| is_http(program, analysis, ty, "Response");
        let returns_result = matches!(
            *analysis.types.kind(function.ret),
            TypeKind::Result(value, _) if response(value)
        );
        if !response(function.ret) && !returns_result {
            continue;
        }
        let tail = |at: usize| {
            params.len() == at + 2
                && is_http(program, analysis, params[at].ty, "Request")
                && response(params[at + 1].ty)
        };
        let context = if tail(0) {
            None
        } else if tail(1) {
            Some(params[0].ty)
        } else {
            continue;
        };
        found.push(Handler {
            name: def.name.clone(),
            context,
            params: params.iter().map(|p| p.name.clone()).collect(),
            returns_result,
        });
    }
    // One taking a context is already the shape `onRequest` wants.
    found.sort_by_key(|handler| handler.context.is_none());
    found
}

/// The names the entrypoint declares or imports: a suggested lambda's
/// parameter can't be one of them, as Skate doesn't shadow.
fn taken(program: &Program, analysis: &Analysis, entry: FileId) -> HashSet<String> {
    let mut names: HashSet<String> = analysis
        .defs
        .iter()
        .filter(|def| def.file == entry)
        .map(|def| def.name.clone())
        .collect();
    let parsed = skate_syntax::parse(&program.files.get(entry).text);
    for item in parsed
        .syntax_node()
        .descendants()
        .filter(|n| n.kind() == IMPORT_ITEM)
    {
        for name in item
            .descendants()
            .filter(|n| n.kind() == NAME || n.kind() == NAME_REF)
        {
            names.insert(name.text().to_string().trim().to_string());
        }
    }
    names
}

/// The first of `names` the file hasn't taken.
fn free(taken: &HashSet<String>, names: &[&str]) -> String {
    names
        .iter()
        .find(|name| !taken.contains(**name))
        .copied()
        .unwrap_or(names[names.len() - 1])
        .to_string()
}

/// What serves an entrypoint that exports no `app`, built from what it
/// has: the line to add, the function it names when the file has none
/// that answers requests, and which of `@skate.http`'s names it needs
/// the file doesn't import.
pub struct Serving {
    pub line: String,
    pub function: Option<String>,
    pub imports: Vec<&'static str>,
}

/// [`Serving`] for the entrypoint: one of its functions that takes the
/// context, the request and the response is the app's `onRequest`; one
/// taking only the request and the response is called from one that
/// takes the context too. `except` is a function not to build it from
/// (`app` itself, when it's one).
pub fn serving(
    program: &Program,
    analysis: &Analysis,
    entry: FileId,
    except: Option<&str>,
) -> Serving {
    let taken = taken(program, analysis, entry);
    let handler = handlers(program, analysis, entry)
        .into_iter()
        .find(|handler| Some(handler.name.as_str()) != except);
    let mut imports: Vec<&'static str> = ["Application"]
        .into_iter()
        .filter(|name| !taken.contains(*name))
        .collect();
    let Some(handler) = handler else {
        let respond = free(&taken, &["respond", "answer", "handleRequest"]);
        let context = free(&taken, &["context", "appContext"]);
        let request = free(&taken, &["request", "incoming"]);
        let response = free(&taken, &["response", "reply"]);
        imports.extend(
            ["Request", "Response"]
                .into_iter()
                .filter(|name| !taken.contains(*name)),
        );
        return Serving {
            line: format!(
                "export constant app = Application.create(context = {{}}, onRequest = {respond});"
            ),
            function: Some(format!(
                "constant {respond} = ({context}: {{}}, {request}: Request, {response}: Response): Response => {response}.setText('hello');"
            )),
            imports,
        };
    };
    Serving {
        line: line_for(analysis, entry, &handler, &taken),
        function: None,
        imports,
    }
}

/// `export constant app = …;` serving `handler`.
fn line_for(
    analysis: &Analysis,
    entry: FileId,
    handler: &Handler,
    taken: &HashSet<String>,
) -> String {
    let name = &handler.name;
    let (context, call_params) = match handler.context {
        Some(ty) => (context_value(analysis, entry, ty), handler.params.clone()),
        None => {
            let mut params = vec![free(taken, &["context", "appContext"])];
            params.extend(handler.params.iter().cloned());
            ("{}".to_string(), params)
        }
    };
    let passed = if handler.context.is_some() {
        call_params.join(", ")
    } else {
        call_params[1..].join(", ")
    };
    let on_request = if handler.context.is_some() && !handler.returns_result {
        name.clone()
    } else {
        let call = format!("{name}({passed})");
        let call = if handler.returns_result {
            let response = call_params.last().expect("a response parameter");
            let error = free(taken, &["error", "failed"]);
            format!("{call}.catch(({error}) => ok({response}.answer({error})))")
        } else {
            call
        };
        format!("({}) => {call}", call_params.join(", "))
    };
    format!(
        "export constant app = Application.create(context = {context}, onRequest = {on_request});"
    )
}

/// What to pass as the context of type `ty`: `{}`, a top-level constant
/// of the entrypoint holding one, or the type built from fields the
/// reader fills in.
fn context_value(analysis: &Analysis, entry: FileId, ty: TypeId) -> String {
    if ty == analysis.types.empty_record {
        return "{}".to_string();
    }
    let held = analysis
        .module
        .globals
        .iter()
        .find(|global| global.ty == ty && analysis.def(global.def).file == entry);
    if let Some(global) = held {
        return global.name.clone();
    }
    match analysis.types.kind(ty) {
        TypeKind::Named(..) => format!("{}({{ … }})", analysis.types.display(ty)),
        _ => "…".to_string(),
    }
}

/// E0710, E0725 and E0726: the entrypoint's application as far as the
/// checker can see it.
pub(crate) fn check(program: &Program, analysis: &mut Analysis) {
    let Some(entry) = program.entrypoint else {
        return;
    };
    let exported = |name: &str| {
        analysis
            .defs
            .iter()
            .position(|def| def.file == entry && def.name == name && def.exported)
            .map(|i| DefId(i as u32))
    };
    if let Some(app) = exported("app") {
        if let Some(diagnostic) = not_an_application(program, analysis, entry, app) {
            analysis.diagnostics.push(diagnostic);
        }
        return;
    }
    let mut found = Vec::new();
    if let Some(main) = exported("main")
        && let Some(diagnostic) = old_main(program, analysis, entry, main)
    {
        found.push(diagnostic);
    }
    found.extend(never_served(program, analysis, entry));
    analysis.diagnostics.extend(found);
}

/// E0710: the entrypoint exports an `app` that isn't an `Application`.
fn not_an_application(
    program: &Program,
    analysis: &Analysis,
    entry: FileId,
    app: DefId,
) -> Option<Diagnostic> {
    let def = analysis.def(app);
    let ty = match def.kind {
        DefKind::Function => {
            let function = analysis
                .module
                .functions
                .iter()
                .find(|f| f.def == Some(app))?;
            let params: Vec<String> = function
                .params
                .iter()
                .map(|&p| {
                    let local = &function.locals[p.0 as usize];
                    format!("{}: {}", local.name, analysis.types.display(local.ty))
                })
                .collect();
            if function.params.iter().any(|&p| {
                analysis
                    .types
                    .involves_error(function.locals[p.0 as usize].ty)
            }) || analysis.types.involves_error(function.ret)
            {
                return None;
            }
            format!(
                "({}) => {}",
                params.join(", "),
                analysis.types.display(function.ret)
            )
        }
        _ => {
            let global = analysis.module.globals.iter().find(|g| g.def == app)?;
            if is_http(program, analysis, global.ty, "Application")
                || analysis.types.involves_error(global.ty)
            {
                return None;
            }
            analysis.types.display(global.ty)
        }
    };
    let is_function = def.kind == DefKind::Function;
    let serving = serving(program, analysis, entry, Some("app"));
    let mut help = if is_function {
        let taken = taken(program, analysis, entry);
        let respond = free(&taken, &["respond", "answer", "handleRequest"]);
        // `app` itself answers requests: renamed, it's what the app
        // serves.
        let renamed = handlers(program, analysis, entry)
            .into_iter()
            .find(|handler| handler.name == "app")
            .map(|handler| Handler {
                name: respond.clone(),
                ..handler
            });
        match renamed {
            Some(handler) => format!(
                "name this function `{respond}`, and build `app` from it: `{}`",
                line_for(analysis, entry, &handler, &taken)
            ),
            None => format!("build it with `Application.create`: `{}`", serving.line),
        }
    } else {
        format!("build it with `Application.create`: `{}`", serving.line)
    };
    if let Some(function) = &serving.function
        && !is_function
    {
        help.push_str(&format!(", with the function it serves: `{function}`"));
    }
    if !serving.imports.is_empty() {
        help.push_str(&format!(
            ", importing {} from `@skate.http`",
            listed(&serving.imports)
        ));
    }
    Some(
        Diagnostic::error("E0710", "`app` has to be an `Application`")
            .primary(span(entry, def.name_range.clone()), format!("this is `{ty}`"))
            .note("The server serves the entrypoint's exported `app`, an `Application` that holds the context every request is given and the function that answers each one.")
            .help(help),
    )
}

/// E0725: the entrypoint exports a `main` taking a request and a
/// response, the shape the server used to call, and no `app`.
fn old_main(
    program: &Program,
    analysis: &Analysis,
    entry: FileId,
    main: DefId,
) -> Option<Diagnostic> {
    let taken = taken(program, analysis, entry);
    let handler = handlers(program, analysis, entry)
        .into_iter()
        .find(|handler| handler.name == "main" && handler.context.is_none())?;
    let line = line_for(analysis, entry, &handler, &taken);
    let mut help = format!("serve it from an application: add `{line}`");
    if !taken.contains("Application") {
        help.push_str(", and `Application` to what this file imports from `@skate.http`");
    }
    let def = analysis.def(main);
    Some(
        Diagnostic::error("E0725", "the server no longer calls `main`: it reads `app`")
            .primary(
                span(entry, def.name_range.clone()),
                "the server used to call this for each request",
            )
            .note("A web program exports an `Application` named `app`: the context every request is given, and the function that answers one. Run `skate explain E0725` for the whole change.")
            .help(help),
    )
}

/// E0726: an `Application` the entrypoint holds in a constant the
/// server doesn't read, when it exports no `app`.
fn never_served(program: &Program, analysis: &Analysis, entry: FileId) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for global in &analysis.module.globals {
        let def = analysis.def(global.def);
        if def.file != entry
            || def.kind == DefKind::Type
            || !is_http(program, analysis, global.ty, "Application")
        {
            continue;
        }
        let at = span(entry, def.name_range.clone());
        let diagnostic = Diagnostic::error("E0726", "this application is never served")
            .note("The server reads one value from the entrypoint: the `Application` it exports under the name `app`.");
        let diagnostic = if def.name == "app" {
            diagnostic
                .primary(at, "not exported, so the server can't read it")
                .suggest(
                    "export it",
                    [Edit::insert(
                        span(entry, def.range.start..def.range.start),
                        "export ",
                    )],
                    Applicability::Mechanical,
                )
        } else {
            let name = &def.name;
            diagnostic
                .primary(
                    at,
                    format!("the server reads `app`, and this is `{name}`"),
                )
                .help(format!(
                    "serve it: add `export constant app = {name};`, or rename it to `app` and export it"
                ))
        };
        found.push(diagnostic);
    }
    found
}

/// `Application`, `Application` and `Request`, or a longer list.
fn listed(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    match quoted.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Every line these diagnostics tell a reader to add is added here, and
/// the result checked: help that doesn't compile is worse than none.
#[cfg(test)]
mod tests {
    use skate_diagnostics::Level;

    use super::*;

    /// The entrypoint `text`, analysed.
    fn analysed(text: &str) -> (Program, Analysis) {
        let mut program = Program::new();
        let index = program.add_file("index", "src/index.sk8", text.into());
        program.entrypoint = Some(index);
        let analysis = crate::analyze(&program);
        (program, analysis)
    }

    fn errors(text: &str) -> Vec<Diagnostic> {
        let (_, analysis) = analysed(text);
        analysis
            .diagnostics
            .into_iter()
            .filter(|d| d.level == Level::Error)
            .collect()
    }

    /// The one error `text` has, which must be `code`, and its help.
    fn only(text: &str, code: &str) -> String {
        let found = errors(text);
        assert_eq!(
            found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(),
            [code],
            "{text}"
        );
        found[0].help[0].message.clone()
    }

    /// The code the help quotes after `after`.
    fn quoted<'a>(help: &'a str, after: &str) -> &'a str {
        let at = help.find(after).unwrap_or_else(|| panic!("{help}"));
        let rest = &help[at + after.len()..];
        &rest[..rest.find('`').unwrap()]
    }

    /// `text` importing `Application` from `@skate.http` too.
    fn importing_application(text: &str) -> String {
        text.replacen(
            "import @skate.http [",
            "import @skate.http [Application, ",
            1,
        )
    }

    /// `text`, fixed by the line, checked clean, with an `app` the server
    /// would serve.
    fn served(text: &str) {
        let (program, analysis) = analysed(text);
        let found: Vec<&str> = analysis
            .diagnostics
            .iter()
            .filter(|d| d.level == Level::Error)
            .map(|d| d.message.as_str())
            .collect();
        assert!(found.is_empty(), "{found:?}\n{text}");
        assert!(app_global(&program, &analysis).is_some(), "{text}");
    }

    /// E0725's line serves the old `main` as it was, a `main` that gave
    /// up included, with names the file hasn't taken.
    #[test]
    fn the_line_for_an_old_main_serves_it() {
        for text in [
            "import @skate.http [Request, Response];\n\nexport constant main = (request: Request, response: Response): Response => response.setText('hi');\n",
            "import @skate.http [NotFound, Request, Response];\n\nexport constant main = (request: Request, response: Response): Result<Response, Error> => {\n    fail NotFound({ reason: 'gone' });\n};\n",
            // A top-level `context`, so the lambda's can't be called that.
            "import @skate.http [Request, Response];\n\nconstant context = 'mine';\n\nexport constant main = (request: Request, response: Response): Response => response.setText(context);\n",
        ] {
            let help = only(text, "E0725");
            assert!(
                help.contains("and `Application` to what this file imports"),
                "{help}"
            );
            let line = quoted(&help, "add `");
            served(&format!("{}\n{line}\n", importing_application(text)));
        }
    }

    /// E0710's line builds an `Application` from what `app` was: a
    /// request function, renamed, or one the file has beside it.
    #[test]
    fn the_line_for_an_app_that_isnt_an_application_serves_it() {
        let function = "import @skate.http [Request, Response];\n\nexport constant app = (request: Request, response: Response): Response => response.setText('hi');\n";
        let help = only(function, "E0710");
        assert!(help.starts_with("name this function `respond`"), "{help}");
        let renamed = function.replace("export constant app", "constant respond");
        served(&format!(
            "{}\n{}\n",
            importing_application(&renamed),
            quoted(&help, "build `app` from it: `")
        ));

        let beside = "import @skate.http [Request, Response];\n\ntype Context = { name: string };\n\nconstant context: Context = { name: 'Ada' };\n\nconstant respond = (given: Context, request: Request, response: Response): Response => response.setText(given.name);\n\nexport constant app = 'not yet';\n";
        let help = only(beside, "E0710");
        let line = quoted(&help, "build it with `Application.create`: `");
        assert_eq!(
            line,
            "export constant app = Application.create(context = context, onRequest = respond);"
        );
        let without = beside.replace("export constant app = 'not yet';\n", "");
        served(&format!("{}\n{line}\n", importing_application(&without)));
    }

    /// E0726's line serves an application held under another name.
    #[test]
    fn the_line_for_an_application_under_another_name_serves_it() {
        let text = "import @skate.http [Application, Request, Response];\n\nconstant respond = (context: {}, request: Request, response: Response): Response => response.setText('hi');\n\nconstant site = Application.create(context = {}, onRequest = respond);\n";
        let help = only(text, "E0726");
        served(&format!("{text}\n{}\n", quoted(&help, "add `")));
    }

    /// Nothing is judged here of an entrypoint with no trace of an
    /// application: a library's, or a script's.
    #[test]
    fn an_entrypoint_with_no_application_is_not_judged() {
        for text in [
            "export constant double = (n: integer): integer => n * 2;\n",
            "export constant main = (): integer => 1;\n",
            // `main` beside an `app` is a function like any other.
            "import @skate.http [Application, Request, Response];\n\nexport constant main = (request: Request, response: Response): Response => response;\n\nexport constant app = Application.create(context = {}, onRequest = (context, request, response) => main(request, response));\n",
        ] {
            assert_eq!(errors(text), [], "{text}");
        }
    }
}
