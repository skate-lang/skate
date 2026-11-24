//! Steps and route groups, as the checker sees them: the fixes E0728
//! offers compile, and a table is read with each route's steps, groups
//! followed into the files they're imported from. The feature's cases
//! are in `corpus/features/request_pipeline`, its rejections beside it.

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
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/features/request_pipeline/rejects")
        .join(name)
        .join("skate.toml");
    let project = Project::from_config(&config).unwrap();
    let program = Program::load(&project).unwrap();
    let analysis = analyze(&program);
    let text = std::fs::read_to_string(config.with_file_name("src/index.sk8")).unwrap();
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

/// The steps E0728 says to add, applied as its edit writes them, leave a
/// program with no errors at all, not just without the E0728: the
/// fix's code is the reader's next step, so it has to be right.
#[test]
fn each_step_e0728_says_to_add_makes_the_program_compile() {
    for (name, offered) in [
        (
            "handler_without_step",
            ".addStep(requireUser).add('GET', '/account', handleAccount)",
        ),
        (
            "group_without_step",
            ".addStep(requireUser).addStep(requireAdmin).addRoutes(adminPages, prefix = '/admin')",
        ),
        (
            "step_out_of_order",
            ".addStep(requireUser).addStep(requireAdmin)",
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
        // Generic in its context, it hands on the `UserContext`.
        (
            "step_keeping_its_type",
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
            "no_step_makes_it",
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

/// What `skate routes` lists: each route's whole pattern with the steps
/// it runs inside, in the order they run, then its handler. The group
/// is a constant in another file, its own group nested in it.
#[test]
fn the_checker_reads_each_route_with_its_steps() {
    let common = "import @skate.http [Handler, Request, Response, Routes];

export type Context = { site: string };
export type UserContext extends Context = { name: string };

export constant requireUser = (
    request: Request,
    response: Response,
    next: Handler<UserContext>,
    context: Context,
): Result<Response, Error> => next(request, response, UserContext({ ...context, name: 'ada' }));

export constant timed = (
    request: Request,
    response: Response,
    next: Handler<$Context>,
    context: $Context,
): Result<Response, Error> => next(request, response, context);

export constant handleUsers = (
    request: Request<{ id: integer }>,
    response: Response,
    context: UserContext,
): Result<Response, Error> => ok(response);

export constant handleReports = (
    request: Request,
    response: Response,
    context: UserContext,
): Result<Response, Error> => ok(response);
";
    let admin = "import @skate.http [Routes];
import common [handleReports, handleUsers, timed, UserContext];

constant reports = Routes.create(UserContext).add('GET', '/', handleReports);

export constant adminPages = Routes.create(UserContext)
    .addStep(timed)
    .add('GET', '/users/:id', handleUsers)
    .addRoutes(reports, prefix = '/reports');

";
    let index = "import @skate.http [Request, Response, Routes];
import admin [adminPages];
import common [Context, handleUsers, requireUser, timed];

constant handleHome = (request: Request, response: Response, context: Context): Result<Response, Error> =>
    ok(response);

export constant pages = Routes.create(Context)
    .add('GET', '/', handleHome)
    .addStep(timed)
    .addStep(requireUser)
    .add('GET', '/account/:id', handleUsers)
    .addRoutes(adminPages, prefix = '/admin')
    .add('POST', '/lambda', (request: Request, response: Response, context: Context): Result<Response, Error> => ok(response));
";
    let mut program = Program::new();
    program.add_file("common", "src/common.sk8", common.to_string());
    program.add_file("admin", "src/admin.sk8", admin.to_string());
    program.add_file("index", "src/index.sk8", index.to_string());
    let analysis = analyze(&program);
    let problems = errors(&analysis);
    assert!(
        problems.is_empty(),
        "{}",
        render_human(&problems, &program.files, false)
    );
    let table = |name: &str| {
        analysis
            .route_tables
            .iter()
            .find(|table| table.name == name)
            .unwrap_or_else(|| panic!("no table `{name}`: {:?}", analysis.route_tables))
    };
    let lines = |name: &str| -> Vec<String> {
        table(name)
            .routes
            .iter()
            .map(|route| route.line())
            .collect()
    };
    assert_eq!(
        lines("pages"),
        [
            "GET /  handleHome",
            "GET /account/:id  timed → requireUser → handleUsers",
            "GET /admin/users/:id  timed → requireUser → timed → handleUsers",
            "GET /admin/reports  timed → requireUser → timed → handleReports",
            "POST /lambda  timed → requireUser → (lambda)",
        ]
    );
    assert_eq!(table("pages").unread, None);
    assert_eq!(
        lines("adminPages"),
        [
            "GET /users/:id  timed → handleUsers",
            "GET /reports  timed → handleReports",
        ]
    );
    // A route through two groups names both `addRoutes`, innermost
    // first, each with its prefix.
    let nested = &table("pages").routes[3];
    let prefixes: Vec<&str> = nested
        .via
        .iter()
        .map(|(_, _, prefix)| prefix.as_str())
        .collect();
    assert_eq!(prefixes, ["/reports", "/admin"]);
}

/// A table built in a way the checker can't follow says where it
/// stopped, and lists what it read before.
#[test]
fn a_table_the_checker_cannot_read_says_where_it_stopped() {
    let text = "import @skate.http [Request, Response, Routes];

constant handleHome = (request: Request, response: Response, context: {}): Result<Response, Error> =>
    ok(response);

constant path = (): string => '/later';

export constant pages = Routes.create(type {})
    .add('GET', '/', handleHome)
    .add('GET', path(), handleHome)
    .add('GET', '/after', handleHome);
";
    let mut program = Program::new();
    program.add_file("index", "src/index.sk8", text.to_string());
    let analysis = analyze(&program);
    assert!(errors(&analysis).is_empty());
    let [table] = &analysis.route_tables[..] else {
        panic!("one table: {:?}", analysis.route_tables);
    };
    let lines: Vec<String> = table.routes.iter().map(|route| route.line()).collect();
    assert_eq!(lines, ["GET /  handleHome", "GET /after  handleHome"]);
    let (_, at) = table.unread.clone().expect("where it stopped");
    assert_eq!(&text[at], "path()", "the pattern it couldn't read");
}

/// A route path computed from an embedded file is listed as the path it
/// folds to, the file's name, not the pattern it was found by. The case
/// is `corpus/features/embedded_patterns`.
#[test]
fn a_path_computed_from_an_embedded_file_is_listed_as_its_value() {
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/features/embedded_patterns/skate.toml");
    let project = Project::from_config(&config).unwrap();
    let program = Program::load(&project).unwrap();
    let analysis = analyze(&program);
    assert!(errors(&analysis).is_empty());
    let table = analysis
        .route_tables
        .iter()
        .find(|table| table.name == "files")
        .expect("the table `files`");
    assert_eq!(table.unread, None, "read to the end");
    let lines: Vec<String> = table.routes.iter().map(|route| route.line()).collect();
    assert_eq!(
        lines,
        [
            "GET /app.3f9a1c.css  css",
            "GET /assets/app.3f9a1c.css  css"
        ]
    );
}
