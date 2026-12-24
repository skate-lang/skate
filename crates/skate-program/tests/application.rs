//! What a server reads from a program: the entrypoint's exported `app`
//! (decisions: *Application value*), called as `skate serve` calls it.
//! The language side, `Application.create` and calling its functions
//! from Skate, is `corpus/features/application`; serving one, with its
//! `onStart` at startup and on reload, is `skate-serve`'s `reload.rs`.

use skate_semantics::Project;
use skate_vm::{Limits, TrapKind};

/// A project whose `src/index.sk8` is `index`.
fn project(index: &str) -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), index).unwrap();
    let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
    (dir, project)
}

fn load(project: &Project) -> skate_program::Loaded {
    skate_program::load_with(
        project,
        skate_std::natives(),
        Limits::default().enable_checks(),
        &Default::default(),
        skate_program::Tests::LeaveOut,
    )
    .unwrap()
}

const GREETING: &str = "import @skate.errors [SimpleError];
import @skate.http [Application, Request, Response];

type Context = { greeting: string };

constant respond = (request: Request, response: Response, context: Context): Response =>
    response.setText(`{context.greeting} {request.url.path}`);

constant prepare = (context: Context): Result<void, Error> => {
    if (context.greeting == 'quiet') {
        fail SimpleError({ reason: 'nothing to say' });
    }
    return ok();
};

export constant app = Application.create(onRequest = respond, context = Context({ greeting: 'GREETING' }), onStart = prepare);
";

/// The server calls `onRequest` with the context the app holds, the
/// request and the initial response, and sends what it returns.
#[test]
fn on_request_is_called_with_the_apps_context() {
    let (_dir, built) = project(&GREETING.replace("GREETING", "hello"));
    let loaded = load(&built);
    let app = *loaded.app.as_ref().expect("an app");
    let mut run = loaded.run(Limits::default().enable_checks());
    let request = skate_std::http::request(
        run.vm(),
        "GET",
        "/visitors",
        &[],
        Vec::new(),
        skate_std::http::Arrival::default(),
    );
    let initial = skate_std::http::initial_response(run.vm());
    let response = run.on_request(app, request, initial).unwrap();
    let sent = skate_std::http::sent(run.vm(), response);
    assert_eq!(sent.status, 200);
    assert_eq!(&sent.body[..], b"hello /visitors");
}

/// An `onRequest` that leaves off the context is called as the server
/// calls any: with the request, the initial response and the context, the
/// last dropped. The nearest wrong answer, the arguments passed in the
/// old order, would hand it the context as its request.
#[test]
fn on_request_may_leave_off_the_context() {
    let (_dir, built) = project(
        "import @skate.http [Application];

export constant app = Application.create(
    onRequest = (request, response) => response.setText(`hello {request.url.path}`),
);
",
    );
    let loaded = load(&built);
    let app = *loaded.app.as_ref().expect("an app");
    let mut run = loaded.run(Limits::default().enable_checks());
    let request = skate_std::http::request(
        run.vm(),
        "GET",
        "/visitors",
        &[],
        Vec::new(),
        skate_std::http::Arrival::default(),
    );
    let initial = skate_std::http::initial_response(run.vm());
    let response = run.on_request(app, request, initial).unwrap();
    let sent = skate_std::http::sent(run.vm(), response);
    assert_eq!(sent.status, 200);
    assert_eq!(&sent.body[..], b"hello /visitors");
}

/// `onStart` is called with the app's context; what it fails with is a
/// trap naming it, the error's message and where it failed, which is
/// how the server reports a load that failed.
#[test]
fn on_start_reports_its_failure() {
    let (_dir, built) = project(&GREETING.replace("GREETING", "hello"));
    let loaded = load(&built);
    let app = *loaded.app.as_ref().unwrap();
    assert_eq!(
        loaded.run(Limits::default().enable_checks()).on_start(app),
        Ok(())
    );

    let (_dir, built) = project(&GREETING.replace("GREETING", "quiet"));
    let loaded = load(&built);
    let app = *loaded.app.as_ref().unwrap();
    let trap = loaded
        .run(Limits::default().enable_checks())
        .on_start(app)
        .unwrap_err();
    assert_eq!(trap.kind, TrapKind::StartFailure);
    assert_eq!(
        trap.message,
        "the application's `onStart` failed: nothing to say"
    );
    let failure = trap.failure.expect("the failure it returned");
    assert_eq!(failure.trace[0].function, "prepare");
    assert_eq!(
        (failure.trace[0].file.as_str(), failure.trace[0].line),
        ("src/index.sk8", 11)
    );
}

/// What E0727 tells a reader to add, added: the program then has an
/// `app`. Each of the three forms the line takes, from what the file has.
#[test]
fn the_line_for_nothing_to_serve_serves_it() {
    for index in [
        // A function taking the context, the request and the response.
        "import @skate.http [Request, Response];\n\nconstant respond = (request: Request, response: Response, context: {}): Response => response.setText('hi');\n\nexport constant unused = respond;\n",
        // One taking only the request and the response.
        "import @skate.http [Request, Response];\n\nexport constant respond = (request: Request, response: Response): Response => response.setText('hi');\n",
        // Neither: the line comes with a function to start from, its
        // parameters named so as not to take the file's names.
        "export constant greeting = 'hi';\n",
        "export constant request = 'hi';\n",
    ] {
        let (dir, built) = project(index);
        let (compiled, _) = skate_program::compile_to_run(&built).unwrap();
        let nothing = compiled.app.expect_err("nothing to serve");
        let diagnostic = nothing.diagnostic();
        assert_eq!(diagnostic.code, "E0727");
        assert_eq!(diagnostic.message, "src/index.sk8 has nothing to serve");
        let mut fixed = index.to_string();
        let imports = nothing.imports.join(", ");
        fixed = if fixed.contains("import @skate.http [") {
            fixed.replacen(
                "import @skate.http [",
                &format!("import @skate.http [{imports}, "),
                1,
            )
        } else {
            format!("import @skate.http [{imports}];\n\n{fixed}")
        };
        fixed.push_str(&format!("\n{}\n", nothing.line));
        if let Some(function) = &nothing.function {
            fixed.push_str(&format!("\n{function}\n"));
        }
        std::fs::write(dir.path().join("src/index.sk8"), &fixed).unwrap();
        let (compiled, _) = skate_program::compile_to_run(&built)
            .unwrap_or_else(|error| panic!("{error}\n{fixed}"));
        assert!(compiled.app.is_ok(), "{fixed}");
    }
}
