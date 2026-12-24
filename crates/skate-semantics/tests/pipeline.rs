//! Middleware and route groups, as the checker sees them: the fixes E0728
//! offers compile. The feature's cases are in
//! `corpus/features/request_pipeline`, its rejections beside it.

use skate_diagnostics::{Level, render_human};
use skate_semantics::{Analysis, Program, Project, analyze};

fn errors(analysis: &Analysis) -> Vec<skate_diagnostics::Diagnostic> {
    analysis
        .diagnostics
        .iter()
        .filter(|d| d.level == Level::Error)
        .cloned()
        .collect()
}

/// A rejection's source, its program and analysis.
fn rejection(name: &str) -> (String, Program, Analysis) {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/features/request_pipeline/rejects")
        .join(name);
    let project = Project::load_case(&folder).unwrap();
    let program = Program::load(&project).unwrap();
    let analysis = analyze(&program);
    let text = std::fs::read_to_string(folder.join("src/index.sk8")).unwrap();
    (text, program, analysis)
}

/// `text` as one file, with no errors.
fn assert_compiles(what: &str, text: &str) {
    let mut program = Program::new();
    program.add_file("index", "src/index.sk8", text.to_string());
    let analysis = analyze(&program);
    let problems = errors(&analysis);
    assert!(
        problems.is_empty(),
        "{what}:\n{text}\n{}",
        render_human(&problems, &program.files, false)
    );
}

/// The middleware E0728 says to add, applied as its edit writes them, leave a
/// program with no errors at all, not just without the E0728: the
/// fix's code is the reader's next middleware, so it has to be right.
#[test]
fn each_step_e0728_says_to_add_makes_the_program_compile() {
    for (name, offered) in [
        (
            "handler_without_middleware",
            ".addMiddleware(requireUser).add('GET', '/account', handleAccount)",
        ),
        (
            "group_without_middleware",
            ".addMiddleware(requireUser).addMiddleware(requireAdmin).addRoutes(adminPages, prefix = '/admin')",
        ),
        (
            "middleware_out_of_order",
            ".addMiddleware(requireUser).addMiddleware(requireAdmin)",
        ),
    ] {
        let (text, _, analysis) = rejection(name);
        let problems = errors(&analysis);
        let [diagnostic] = &problems[..] else {
            panic!("{name}: one error, got {problems:?}");
        };
        assert_eq!(diagnostic.code, "E0728", "{name}");
        let [help] = &diagnostic.help[..] else {
            panic!("{name}: one fix, got {:?}", diagnostic.help);
        };
        assert!(
            help.message.ends_with(&format!("`{offered}`")),
            "{name}: {}",
            help.message
        );
        let mut fixed = text.clone();
        let mut edits = help.edits.clone();
        edits.sort_by_key(|edit| std::cmp::Reverse(edit.span.start));
        for edit in edits {
            fixed.replace_range(edit.span.start..edit.span.end, &edit.replacement);
        }
        assert!(
            fixed.contains(offered),
            "{name}: the edit writes what the help shows"
        );
        assert_compiles(name, &fixed);
    }
}

/// The fixes E0728 gives as code to write rather than as an edit
/// compile too, written into the rejection where the help says.
#[test]
fn each_fix_e0728_writes_out_compiles() {
    for (name, help_has, from, to) in [
        // Generic in its context, it passes on the `UserContext`.
        (
            "middleware_keeping_its_type",
            "`(request: Request, response: Response, next: Handler<$Context>, context: $Context)`",
            "    request: Request,\n    response: Response,\n    next: Handler<Context>,\n    context: Context,",
            "    request: Request,\n    response: Response,\n    next: Handler<$Context>,\n    context: $Context,",
        ),
        // The group made for the context it's added where.
        (
            "group_for_another_context",
            "`Routes.create(UserContext)`",
            "Routes.create(Context).add('GET', '/help'",
            "Routes.create(UserContext).add('GET', '/help'",
        ),
        // A handler that doesn't read `user` takes the context given.
        (
            "no_middleware_makes_it",
            "take `context: Context`",
            "    context: UserContext,",
            "    context: Context,",
        ),
    ] {
        let (text, _, analysis) = rejection(name);
        let problems = errors(&analysis);
        let [diagnostic] = &problems[..] else {
            panic!("{name}: one error, got {problems:?}");
        };
        assert_eq!(diagnostic.code, "E0728", "{name}");
        assert!(
            diagnostic
                .help
                .iter()
                .any(|help| help.message.contains(help_has)),
            "{name}: {:?}",
            diagnostic.help
        );
        assert!(text.contains(from), "{name}: the case has `{from}`");
        assert_compiles(name, &text.replacen(from, to, 1));
    }
}
