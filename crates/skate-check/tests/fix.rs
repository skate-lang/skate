//! The fix stage: `skate check --write --no-format` on temporary files
//! and projects, so only fixes change the text.

use std::process::{Command, Output};

fn fix(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .args(["--write", "--no-format"])
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .unwrap()
}

/// Writes `before` to a file, fixes it, and returns the result. Whether
/// the run passes depends on what's left, which these tests don't need.
fn fixed(before: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.sk8");
    std::fs::write(&file, before).unwrap();
    fix(&[file.as_os_str()]);
    std::fs::read_to_string(&file).unwrap()
}

/// As `fixed`, for `src/<name>` in a project, so names are checked and
/// their fixes found. A test file is the only kind that can import
/// `@skate.test`.
fn fixed_in_project(name: &str, before: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let file = root.join("src").join(name);
    std::fs::write(&file, before).unwrap();
    fix(&[file.as_os_str()]);
    std::fs::read_to_string(&file).unwrap()
}

/// A standard-library name from before every function's name started
/// with a verb is moved to its new one, at the import and then at each
/// use, which the import's fix leaves unknown for the next round.
#[test]
fn moves_renamed_standard_library_names() {
    assert_eq!(
        fixed_in_project(
            "a.test.sk8",
            "import @skate.test [describe, it];\n\ndescribe('x', () => {\n    it('y', () => {});\n});\n"
        ),
        "import @skate.test [describe, test];\n\ndescribe('x', () => {\n    test('y', () => {});\n});\n"
    );
}

/// A name that moved to another standard-library file is imported from
/// there: the import is split, each name kept as written (`as` too), and
/// the project then checks. The nearest wrong answers: the moved names
/// dropped and not imported again, one import line per name, or
/// `Request` taken along with them.
#[test]
fn moves_imports_of_names_that_moved_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let index = root.join("src/index.sk8");
    std::fs::write(
        &index,
        "import @skate.http [Request, Response, Status as Code, WebSocket, WebSocketHandler];

type Count = { seen: integer };

constant answer = (socket: WebSocket, state: Count, text: string, context: {}): Result<Count, Error> => {
    try socket.sendText(text);
    return ok(Count({ seen: state.seen + 1 }));
};

constant counter = WebSocketHandler.create(onTextMessage = answer);

export constant handle = (request: Request, response: Response): Result<Response, Error> =>
    response.setStatus(Code.ok).upgrade(request, counter, {}, Count({ seen: 0 }));
",
    )
    .unwrap();
    let output = fix(&[index.as_os_str()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = std::fs::read_to_string(&index).unwrap();
    assert!(
        text.starts_with(
            "import @skate.http [Request, Response];
import @skate.http.status [Status as Code];
import @skate.http.websocket [WebSocket, WebSocketHandler];

type Count"
        ),
        "{text}"
    );
}

/// `ConnectionGroups` moved twice, from `@skate.http` to
/// `@skate.http.websocket` and then to `@skate.http.groups`: an import
/// from either old file goes straight to the new one, and the project
/// then checks. The nearest wrong answers: an import from
/// `@skate.http.websocket` left alone or sent back to `@skate.http`,
/// `as Groups` dropped, or the names that didn't move taken along.
#[test]
fn moves_imports_of_connection_groups_from_either_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let index = root.join("src/index.sk8");
    std::fs::write(
        &index,
        "import @skate.http [Request, Response];
import @skate.http.websocket [ConnectionGroups as Groups, WebSocket, WebSocketHandler];

type Context = { groups: Groups };

constant join = (socket: WebSocket, state: {}, context: Context): Result<{}, Error> => {
    context.groups.add(socket, 'room');
    return ok(state);
};

constant room = WebSocketHandler.create(onOpen = join);

export constant groups = Groups.create();

export constant handle = (request: Request, response: Response): Result<Response, Error> =>
    response.upgrade(request, room, Context({ groups }), {});
",
    )
    .unwrap();
    let feed = root.join("src/feed.sk8");
    std::fs::write(
        &feed,
        "import @skate.http [ConnectionGroups, EventStream];

export constant follow = (groups: ConnectionGroups, stream: EventStream): void =>
    groups.add(stream, 'feed');
",
    )
    .unwrap();
    let output = fix(&[index.as_os_str(), feed.as_os_str()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = std::fs::read_to_string(&index).unwrap();
    assert!(
        text.starts_with(
            "import @skate.http [Request, Response];
import @skate.http.websocket [WebSocket, WebSocketHandler];
import @skate.http.groups [ConnectionGroups as Groups];

type Context"
        ),
        "{text}"
    );
    let text = std::fs::read_to_string(&feed).unwrap();
    assert!(
        text.starts_with(
            "import @skate.http [EventStream];
import @skate.http.groups [ConnectionGroups];

export constant follow"
        ),
        "{text}"
    );
}

#[test]
fn adds_missing_semicolons() {
    assert_eq!(
        fixed("constant a = 1\nconstant b = 2\n"),
        "constant a = 1;\nconstant b = 2;\n"
    );
}

#[test]
fn rewrites_habits() {
    assert_eq!(fixed("const answer = 42;\n"), "constant answer = 42;\n");
    assert_eq!(
        fixed("constant u = new User({ id: 1 });\n"),
        "constant u = User({ id: 1 });\n"
    );
    assert_eq!(fixed("constant e = a === b;\n"), "constant e = a == b;\n");
    assert_eq!(
        fixed("constant u = loadUser(id)?;\n"),
        "constant u = try loadUser(id);\n"
    );
    assert_eq!(
        fixed("import @skate.html { html };\n"),
        "import @skate.html [ html ];\n"
    );
    assert_eq!(fixed("constant x = .5;\n"), "constant x = 0.5;\n");
}

/// A void element's start tag closes itself: ` />` is added, after a
/// space already there without another, an uppercase name is lowered
/// beside it, and an unquoted value that took the `/` is quoted so it
/// keeps it. A tag that already closes itself is left as written.
#[test]
fn closes_void_elements() {
    assert_eq!(
        fixed_in_project(
            "index.sk8",
            "import @skate.html [html];\n\nexport constant a = html`one<br>two<BR><hr /><input name=\"q\" required ><input value=a/><wbr/>`;\n"
        ),
        "import @skate.html [html];\n\nexport constant a = html`one<br />two<br /><hr /><input name=\"q\" required /><input value=\"a/\" /><wbr/>`;\n"
    );
}

#[test]
fn leaves_code_it_cant_safely_fix_alone() {
    // Each of these once got a "missing `;`" or "missing `,`" fix that
    // split the code.
    for text in [
        "constant b = 'it's fine';\n",
        "constant c = (a) ? b;\n",
        "constant f = () => {\n    echo 'hi';\n};\n",
        "constant d = { id = 1 };\n",
        "constant g = f(1, 2",
    ] {
        assert_eq!(fixed(text), text);
    }
}

#[test]
fn rewrites_lambda_habits() {
    assert_eq!(
        fixed("constant a = items.map(x => x + 1);\n"),
        "constant a = items.map((x) => x + 1);\n"
    );
    assert_eq!(
        fixed("constant c = (x) => { id: x };\n"),
        "constant c = (x) => ({ id: x });\n"
    );
}

#[test]
fn rewrites_loop_habits() {
    assert_eq!(
        fixed("constant f = () => {\n    for (const item of items) {}\n};\n"),
        "constant f = () => {\n    for (constant item in items) {}\n};\n"
    );
}

#[test]
fn removes_semicolons_after_blocks() {
    assert_eq!(
        fixed("constant f = () => {\n    if (x) {\n        y();\n    };\n};\n"),
        "constant f = () => {\n    if (x) {\n        y();\n    }\n};\n"
    );
}

#[test]
fn never_applies_fixes_that_need_a_decision() {
    // `let` could be `mutable` or `constant`; a leading zero could be octal
    // or decimal: both are left alone.
    let before = "let count = 0;\nconstant mode = 0755;\n";
    assert_eq!(fixed(before), before);
}

#[test]
fn running_twice_changes_nothing() {
    let once = fixed("constant a = 1\nconst b = 2\n");
    assert_eq!(fixed(&once), once);
}

#[test]
fn without_write_nothing_changes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.sk8");
    std::fs::write(&file, "constant a = 1\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .arg(&file)
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "constant a = 1\n");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("`skate check --write` can apply this"),
        "{stderr}"
    );
}

#[test]
fn a_fixed_project_passes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.sk8");
    std::fs::write(&file, "constant a = 1\n").unwrap();
    let output = fix(&[file.as_os_str()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("fixed 1 problem, formatted 0 files: wrote 1 file"),
        "{stderr}"
    );
}

#[test]
fn adds_an_import_when_one_file_offers_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src/lib")).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("src/lib/helpers.sk8"),
        "export constant helper = (): integer => 1;\n",
    )
    .unwrap();
    let index = root.join("src/index.sk8");
    std::fs::write(&index, "import lib.helpers [];\n\nconstant a = helper()\n").unwrap();
    fix(&[index.as_os_str()]);
    let text = std::fs::read_to_string(&index).unwrap();
    assert_eq!(
        text,
        "import lib.helpers [];\nimport lib.helpers [helper];\n\nconstant a = helper();\n"
    );
}

#[test]
fn removes_unused_imports() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let index = root.join("src/index.sk8");
    std::fs::write(
        &index,
        "import @skate.http [Request, Response];\nimport @skate.errors [MissingKey];\n\nexport constant path = (request: Request): string => request.url.path;\n",
    )
    .unwrap();
    let output = fix(&[index.as_os_str()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&index).unwrap(),
        "import @skate.http [Request];\n\nexport constant path = (request: Request): string => request.url.path;\n"
    );
}

/// The edits of every E0772 `skate check` reports in `src`, applied as
/// a reader who accepts them would: `--write` never does.
fn apply_context_fixes(root: &std::path::Path) -> usize {
    let output = Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .args(["--no-lint", "--no-format", "--format", "json"])
        .arg(root.join("src"))
        .current_dir(root)
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut edits: Vec<(String, usize, usize, String)> = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "E0772")
        .flat_map(|d| d["help"].as_array().cloned().unwrap_or_default())
        .flat_map(|h| h["edits"].as_array().cloned().unwrap_or_default())
        .map(|e| {
            let span = &e["span"];
            (
                span["file"].as_str().unwrap().to_string(),
                span["start"].as_u64().unwrap() as usize,
                span["end"].as_u64().unwrap() as usize,
                e["replacement"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    edits.sort();
    edits.dedup();
    let count = edits.len();
    for (file, start, end, replacement) in edits.into_iter().rev() {
        let path = root.join(&file);
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.replace_range(start..end, &replacement);
        std::fs::write(&path, text).unwrap();
    }
    count
}

/// Code written with the context first (E0772): `--write` leaves it, as
/// a reorder needs a reader, and each fix applied by hand moves the
/// context last, in the function and in the calls to it in another file,
/// until the project checks. The nearest wrong answers: the fix applied
/// by `--write`, a call left in the old order, or the arguments rotated
/// the wrong way.
#[test]
fn moves_the_context_last_when_its_fixes_are_applied() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let index = "import @skate.http [Application, Request, Response, Routes];

export type Context = { site: string };

constant handleHome = (context: Context, request: Request, response: Response): Result<Response, Error> =>
    ok(response.setText(`{context.site} {request.url.path}`));

constant pages = Routes.create(Context).add('GET', '/', handleHome).finish();

export constant app = Application.create(onRequest = respond, context = Context({ site: 'ours' }));

export constant respond = (context: Context, request: Request, response: Response): Response =>
    pages.dispatch(context, request, response).catch((error) => ok(response.answer(error)));
";
    let test = "import @skate.http [Request];
import @skate.test [assertEqual, createResponse, test];
import index [app, Context, respond];

test('home', () => {
    constant sent = respond(Context({ site: 'mine' }), Request.create('GET', '/'), createResponse());
    assertEqual(string(sent.body) ?? panic('text'), 'mine /');
    assertEqual(app.onRequest(app.context, Request.create('GET', '/'), createResponse()).status, 200);
});
";
    std::fs::write(root.join("src/index.sk8"), index).unwrap();
    std::fs::write(root.join("src/index.test.sk8"), test).unwrap();
    fix(&[root.join("src").as_os_str()]);
    assert_eq!(
        std::fs::read_to_string(root.join("src/index.sk8")).unwrap(),
        index
    );

    let mut rounds = 0;
    while apply_context_fixes(root) > 0 {
        rounds += 1;
        assert!(rounds < 5, "the fixes don't settle");
    }
    assert_eq!(
        std::fs::read_to_string(root.join("src/index.sk8")).unwrap(),
        "import @skate.http [Application, Request, Response, Routes];

export type Context = { site: string };

constant handleHome = (request: Request, response: Response, context: Context): Result<Response, Error> =>
    ok(response.setText(`{context.site} {request.url.path}`));

constant pages = Routes.create(Context).add('GET', '/', handleHome).finish();

export constant app = Application.create(onRequest = respond, context = Context({ site: 'ours' }));

export constant respond = (request: Request, response: Response, context: Context): Response =>
    pages.dispatch(request, response, context).catch((error) => ok(response.answer(error)));
"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("src/index.test.sk8")).unwrap(),
        "import @skate.http [Request];
import @skate.test [assertEqual, createResponse, test];
import index [app, Context, respond];

test('home', () => {
    constant sent = respond(Request.create('GET', '/'), createResponse(), Context({ site: 'mine' }));
    assertEqual(string(sent.body) ?? panic('text'), 'mine /');
    assertEqual(app.onRequest(Request.create('GET', '/'), createResponse(), app.context).status, 200);
});
"
    );
    let output = Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .args(["--no-lint", "--no-format"])
        .arg(root.join("src"))
        .current_dir(root)
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
