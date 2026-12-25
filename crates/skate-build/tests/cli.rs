//! `skate build` as a program: what it writes and where, the level rule
//! (from a project, or from a `.sk8r`, which holds the source), and
//! each refusal's fix. That a `.sk8r` runs the same as its source is
//! `skate-program`'s `programs_produce_their_results`;
//! serving one is `skate-serve`'s
//! `serves_a_compiled_file_without_the_source_or_its_settings`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A copy of a corpus project in a fresh directory named `app`, so what
/// `skate build` writes beside it lands in the copy.
fn project(name: &str) -> (tempfile::TempDir, PathBuf) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus")
        .join(name);
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("app");
    copy(&from, &to);
    (dir, to)
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn build(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_skate-build"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Refused as a usage error; returns the message.
fn refused(dir: &Path, args: &[&str]) -> String {
    let output = build(dir, args);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(!dir.join("app.sk8r").exists() || args.contains(&"app.sk8r"));
    stderr(&output)
}

/// Bare `skate build` writes `<project>.sk8r` beside `skate.toml`, named
/// after the project's directory, and says how to serve and read it.
#[test]
fn builds_the_current_project_beside_its_settings() {
    let (_dir, app) = project("semantic/ok/app");
    let output = build(&app, &[]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        "wrote app.sk8r: serve it with `skate serve app.sk8r`; `skate check app.sk8r` says what it may open and reach\n"
    );
    let bytes = std::fs::read(app.join("app.sk8r")).unwrap();
    assert!(bytes.starts_with(b"SK8R"));
    assert!(stdout(&output).is_empty());
}

/// A library is used from its source and has no `app`, so a `.sk8r` of
/// one could never be served: it's refused, saying what the project is
/// and what to run. Its listing can still be read.
#[test]
fn a_library_is_not_built_into_a_program() {
    let (_dir, app) = project("semantic/ok/app");
    let config = app.join("skate.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("\n[package]\nname = '@acme.billing'\nversion = '0.1.0'\nexports = ['index']\n");
    std::fs::write(&config, text).unwrap();
    let output = build(&app, &[]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        "error: this project is a library, `@acme.billing`, so there's nothing to build: other projects use its source, after `skate package add @acme.billing <git url>`. Check it with `skate check`, and run its tests with `skate test`\n"
    );
    assert!(!app.join("app.sk8r").exists());
    let output = build(&app, &["--emit", "listing"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(app.join("app.sk8listing").exists());
}

/// A built program runs under the `skate.toml` built into it, so a setting
/// with an error stops the build, rather than the server that runs it.
#[test]
fn a_settings_file_with_errors_stops_the_build() {
    let (_dir, app) = project("semantic/ok/app");
    let config = app.join("skate.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("\n[profiles.production]\nworkingDirectory = '~/data'\n");
    std::fs::write(&config, text).unwrap();
    let output = build(&app, &[]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let said = stderr(&output);
    assert!(
        said.contains("`~/data` starts with `~`, which isn't expanded to a home folder here"),
        "{said}"
    );
    assert!(
        said.ends_with("not built: skate.toml has errors\n"),
        "{said}"
    );
    assert!(!app.join("app.sk8r").exists());
}

/// Every form is written to a file: the text forms too, under their
/// own extensions, and `-o` names another place.
#[test]
fn every_form_writes_a_file() {
    let (_dir, app) = project("semantic/ok/app");
    assert!(build(&app, &["--emit", "listing"]).status.success());
    let listing = std::fs::read_to_string(app.join("app.sk8listing")).unwrap();
    let header = format!(
        "; bytecode from Skate {}, serves `app`, 2 files, 15 functions\n",
        env!("CARGO_PKG_VERSION")
    );
    assert!(listing.starts_with(&header), "{listing}");
    assert!(
        listing.contains("fn index.respond (src/index.sk8)"),
        "{listing}"
    );
    assert!(build(&app, &["--emit", "intermediate"]).status.success());
    let intermediate = std::fs::read_to_string(app.join("app.sk8intermediate")).unwrap();
    assert!(
        intermediate.contains(
            "fn index.respond(request%0: Request, response%1: Response, context%2: {}): Response"
        ),
        "{intermediate}"
    );
    let output = build(&app, &["-o", "elsewhere.bin"]);
    assert_eq!(
        stderr(&output),
        "wrote elsewhere.bin: serve it with `skate serve elsewhere.bin`; `skate check elsewhere.bin` says what it may open and reach\n"
    );
    assert!(app.join("elsewhere.bin").is_file() && !app.join("app.sk8r").exists());
}

/// `-o -` writes to standard output, and nothing else is printed.
#[test]
fn a_dash_writes_to_standard_output() {
    let (_dir, app) = project("semantic/ok/app");
    let output = build(&app, &["--emit", "listing", "-o", "-"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).starts_with("; bytecode from Skate"));
    assert!(stderr(&output).is_empty(), "{}", stderr(&output));
    assert!(!app.join("app.sk8listing").exists());
    // Not a terminal here, so the binary form goes through too.
    let output = build(&app, &["-o", "-"]);
    assert!(output.stdout.starts_with(b"SK8R"));
}

/// `--only` narrows a text form to one function and those written inside
/// it (a lambda, `index.respond#1`), not another whose name starts the same.
#[test]
fn only_narrows_to_one_function() {
    let (_dir, app) = project("semantic/ok/app");
    let output = build(
        &app,
        &["--emit", "listing", "--only", "index.respond", "-o", "-"],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    let functions: Vec<&str> = text.lines().filter(|l| l.starts_with("fn ")).collect();
    assert_eq!(
        functions,
        ["fn index.respond (src/index.sk8) params=3 captures=0 frame=10"],
        "{text}"
    );
    let output = build(
        &app,
        &[
            "--emit",
            "intermediate",
            "--only",
            "lib.users.findUser",
            "-o",
            "-",
        ],
    );
    let text = stdout(&output);
    let functions: Vec<&str> = text.lines().filter(|l| l.starts_with("fn ")).collect();
    assert_eq!(functions.len(), 1, "{text}");
    assert!(functions[0].starts_with("fn lib.users.findUser("), "{text}");
}

/// A name without its file is refused with the full one to use.
#[test]
fn only_suggests_the_name_with_its_file() {
    let (_dir, app) = project("semantic/ok/app");
    assert_eq!(
        refused(&app, &["--emit", "listing", "--only", "respond"]),
        "error: there's no function `respond` in the program: did you mean `--only index.respond`?\n"
    );
    assert!(
        refused(&app, &["--emit", "listing", "--only", "nowhere"])
            .contains("functions are named by file and name, as the listing names them")
    );
    assert_eq!(
        refused(&app, &["--only", "index.respond"]),
        "error: `--only` writes one function of a listing or of the intermediate representation, and a `.sk8r` must hold the whole program to run. To read one function, run `skate build --emit listing --only index.respond`\n"
    );
}

/// A `.sk8r`'s listing is the listing its project gives, so the file lost
/// nothing a listing shows.
#[test]
fn a_compiled_file_lists_as_its_source_does() {
    let (_dir, app) = project("semantic/ok/app");
    assert!(build(&app, &[]).status.success());
    let from_file = build(&app, &["app.sk8r", "--emit", "listing", "-o", "-"]);
    assert!(from_file.status.success(), "{}", stderr(&from_file));
    let from_source = build(&app, &["--emit", "listing", "-o", "-"]);
    assert_eq!(stdout(&from_file), stdout(&from_source));
    // Written beside it by default.
    assert!(
        build(&app, &["app.sk8r", "--emit", "listing"])
            .status
            .success()
    );
    assert!(app.join("app.sk8listing").is_file());
}

/// A `.sk8r` holds the source, so its intermediate representation is the
/// one its project gives, with the project's folder gone. Building one
/// from one makes nothing new, so it's refused.
// describes: "tools/build"
#[test]
fn a_built_file_gives_the_intermediate_form_of_its_source() {
    let (_dir, app) = project("semantic/ok/app");
    let from_source = build(&app, &["--emit", "intermediate", "-o", "-"]);
    assert!(build(&app, &[]).status.success());
    std::fs::remove_dir_all(app.join("src")).unwrap();
    let from_file = build(&app, &["app.sk8r", "--emit", "intermediate", "-o", "-"]);
    assert!(from_file.status.success(), "{}", stderr(&from_file));
    assert!(stdout(&from_file).contains("fn index.respond("));
    assert_eq!(stdout(&from_file), stdout(&from_source));
    assert_eq!(
        refused(&app, &["app.sk8r"]),
        "error: `app.sk8r` is already built: to read its bytecode, run `skate build app.sk8r --emit listing`\n"
    );
}

/// The names people reach for are corrected to the ones Skate uses, and
/// what isn't built yet says so.
#[test]
fn emit_corrects_other_names() {
    let (_dir, app) = project("semantic/ok/app");
    assert_eq!(
        refused(&app, &["--emit", "ir"]),
        "error: the intermediate representation is `--emit intermediate`: run `skate build --emit intermediate`\n"
    );
    assert!(refused(&app, &["--emit", "assembly"]).contains("run `skate build --emit listing`"));
    // The default's name until 0.5, when a `.sk8r` held bytecode.
    assert!(refused(&app, &["--emit", "bytecode"]).contains("the form is `--emit bundle`"));
    assert!(refused(&app, &["--emit", "native"]).contains("native binaries come later"));
    assert!(
        refused(&app, &["--emit", "pdf"])
            .contains("`--emit` takes `bundle`, `listing`, or `intermediate`, not `pdf`")
    );
    assert!(refused(&app, &["src/index.sk8"]).contains("builds a project, not one file"));
}

/// A project with errors isn't built: they're reported, and no file is
/// left behind to serve.
#[test]
fn a_project_with_errors_is_not_built() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    std::fs::create_dir_all(app.join("src")).unwrap();
    std::fs::write(
        app.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(
        app.join("src/index.sk8"),
        "export constant count: integer = 'three';\n",
    )
    .unwrap();
    let output = build(&app, &[]);
    assert_eq!(output.status.code(), Some(1));
    let text = stderr(&output);
    assert!(text.contains("error[E0304]"), "{text}");
    assert!(
        text.ends_with("not built: the project has errors\n"),
        "{text}"
    );
    assert!(!app.join("app.sk8r").exists());
}

/// The text forms show what the program can reach: its own functions,
/// even one nothing calls yet, and the standard library's that they
/// call, through a lambda too, but not their neighbours in the same
/// standard-library file. `--only` shows any function, reached or not.
#[test]
fn text_forms_show_what_the_program_can_reach() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    std::fs::create_dir_all(app.join("src")).unwrap();
    std::fs::write(
        app.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(
        app.join("src/index.sk8"),
        "import @skate.http [Application, Request, Response];

constant unused = (text: string): string => text.trim();

export constant app = Application.create(onRequest = respond, context = {});

constant respond = (request: Request, response: Response, context: {}): Response => {
    constant starts = (text: string): boolean => text.startsWith('/');
    return response.setText((starts(request.url.path)) ? 'yes' : 'no');
};
",
    )
    .unwrap();
    for (emit, function) in [("listing", "fn {} ("), ("intermediate", "fn {}(")] {
        let output = build(&app, &["--emit", emit, "-o", "-"]);
        assert!(output.status.success(), "{}", stderr(&output));
        let text = stdout(&output);
        let has = |name: &str| text.contains(&function.replace("{}", name));
        for reached in [
            "index.unused",
            "index.respond",
            "@skate.string.string.trim",
            "@skate.string.string.startsWith",
            "@skate.http.$M extends Message.setText",
        ] {
            assert!(has(reached), "{emit} lacks {reached}:\n{text}");
        }
        for unreached in [
            "@skate.string.string.toUpperCase",
            "@skate.string.string.contains",
            "@skate.sql.Database.configure",
        ] {
            assert!(!has(unreached), "{emit} has {unreached}:\n{text}");
        }
    }
    let output = build(
        &app,
        &[
            "--emit",
            "listing",
            "--only",
            "@skate.string.string.toUpperCase",
            "-o",
            "-",
        ],
    );
    assert!(
        stdout(&output).contains("fn @skate.string.string.toUpperCase ("),
        "{}",
        stderr(&output)
    );
}

/// A project's test files aren't built: a `.sk8r` has no tests in it, nor
/// the standard library's testing functions, and the text forms show
/// what it's made from. Nothing imports a test file, so it's never
/// reached: one with an error doesn't stop the build (`skate check` and
/// `skate test` report it).
#[test]
fn tests_are_not_built() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    std::fs::create_dir_all(app.join("src")).unwrap();
    std::fs::write(
        app.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(
        app.join("src/index.sk8"),
        "import @skate.http [Application, Request, Response];

export constant double = (n: integer): integer => n * 2;

export constant app = Application.create(onRequest = respond, context = {});

constant respond = (request: Request, response: Response, context: {}): Response => response.setText('hi');
",
    )
    .unwrap();
    let test = "import @skate.test [test, assertEqual];
import index [double];

constant expected = 4;

test('doubles', () => assertEqual(double(2), expected));
";
    std::fs::write(app.join("src/index.test.sk8"), test).unwrap();
    for emit in ["listing", "intermediate"] {
        let output = build(&app, &["--emit", emit, "-o", "-"]);
        assert!(output.status.success(), "{}", stderr(&output));
        let text = stdout(&output);
        assert!(text.contains("index.double"), "{emit}:\n{text}");
        assert!(
            !text.contains("index.test"),
            "{emit} has the tests:\n{text}"
        );
        assert!(
            !text.contains("@skate.test"),
            "{emit} has the testing functions:\n{text}"
        );
    }
    assert!(build(&app, &[]).status.success());
    let bytes = std::fs::read(app.join("app.sk8r")).unwrap();
    let compiled = skate_program::Bundle::from_bytes(&bytes, skate_config::LARGEST_BUILD_SIZE)
        .unwrap()
        .compile()
        .unwrap()
        .0;
    assert!(
        compiled
            .files
            .iter()
            .all(|(module, _)| module != "index.test")
    );
    assert!(compiled.code.test_files.is_empty());

    std::fs::write(
        app.join("src/index.test.sk8"),
        test.replace(
            "constant expected = 4;",
            "constant expected: integer = 'four';",
        ),
    )
    .unwrap();
    let output = build(&app, &[]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        !stderr(&output).contains("src/index.test.sk8"),
        "{}",
        stderr(&output)
    );
}

/// A program larger than `[project] buildSize` isn't built: the refusal
/// says the size it needs, rounded up to a whole kilobyte here, and the
/// line to write. That line builds it, and a kilobyte less doesn't, so
/// the size named is the one it needs. The header records the setting.
// describes: "tools/skate-toml/project#buildSize"
#[test]
fn a_program_over_its_build_size_is_not_built() {
    let (_dir, app) = project("semantic/ok/app");
    let config = app.join("skate.toml");
    let write = |size: &str| {
        std::fs::write(
            &config,
            format!(
                "[project]\nskate = '{}'\nbuildSize = '{size}'\n",
                skate_config::read_current_minor()
            ),
        )
        .unwrap();
    };
    write("1KB");
    let output = build(&app, &[]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let said = stderr(&output);
    let (shown, rest) = said
        .strip_prefix("error: the program is ")
        .and_then(|rest| rest.split_once(" once built, "))
        .unwrap_or_else(|| panic!("{said}"));
    let needed = rest
        .strip_prefix(
            "more than `[project] buildSize = '1KB'` allows; to build it, write `buildSize = '",
        )
        .and_then(|rest| {
            rest.strip_suffix(
                "KB'` under `[project]` in `skate.toml`, or embed fewer or smaller files\n",
            )
        })
        .unwrap_or_else(|| panic!("{said}"));
    let needed: u64 = needed.parse().unwrap();
    // A small program's size is shown in whole kilobytes, rounded up.
    assert_eq!(shown, format!("{needed} KB"));
    assert!(!app.join("app.sk8r").exists());

    write(&format!("{}KB", needed - 1));
    let output = build(&app, &[]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(
        stderr(&output).contains(&format!("write `buildSize = '{needed}KB'`")),
        "{}",
        stderr(&output)
    );
    write(&format!("{needed}KB"));
    let output = build(&app, &[]);
    assert!(output.status.success(), "{}", stderr(&output));
    let bytes = std::fs::read(app.join("app.sk8r")).unwrap();
    let length = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
    let recorded = &bytes[14 + length..14 + length + 8];
    assert_eq!(recorded, (needed << 10).to_le_bytes());
}

/// A project naming a later Skate isn't built, and its code isn't read
/// (its type error isn't reported): the refusal says which Skate it needs.
#[test]
fn a_project_for_a_later_skate_is_not_built() {
    let (later, running) = (later_skate(), skate_config::read_current_minor());
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    std::fs::create_dir_all(app.join("src")).unwrap();
    std::fs::write(
        app.join("skate.toml"),
        format!("[project]\nskate = '{later}'\n"),
    )
    .unwrap();
    std::fs::write(
        app.join("src/index.sk8"),
        "export constant count: integer = 'three';\n",
    )
    .unwrap();
    let output = build(&app, &[]);
    assert_eq!(output.status.code(), Some(1));
    let text = stderr(&output);
    assert!(
        text.contains(&format!("this project needs Skate {later} or later, and this is Skate {running}; install Skate {later} or later")),
        "{text}"
    );
    assert!(!text.contains("E0304"), "{text}");
    assert!(!app.join("app.sk8r").exists());
}

/// A `.sk8r` holds what the entrypoint reaches, and nothing else: a
/// file reached through a chain of imports is in it, and a file nothing
/// imports isn't, even with a type error in it, which doesn't stop the
/// build (`skate check` reports it: `skate-check`'s
/// `a_file_nothing_imports_is_checked_but_not_built`).
#[test]
fn only_the_files_the_entrypoint_reaches_are_built() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    std::fs::create_dir_all(app.join("src/lib")).unwrap();
    std::fs::write(
        app.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(
        app.join("src/index.sk8"),
        "import @skate.http [Application];\nimport lib.first [greeting];\n\n\
         export constant app = Application.create(\n    \
         context = {},\n    \
         onRequest = (request, response, context) => response.setText(greeting),\n\
         );\n",
    )
    .unwrap();
    std::fs::write(
        app.join("src/lib/first.sk8"),
        "import lib.second [name];\n\nexport constant greeting = `hello, {name}`;\n",
    )
    .unwrap();
    std::fs::write(
        app.join("src/lib/second.sk8"),
        "export constant name = 'world';\n",
    )
    .unwrap();
    std::fs::write(
        app.join("src/unused.sk8"),
        "export constant count: integer = 'three';\n",
    )
    .unwrap();
    let output = build(&app, &[]);
    assert!(output.status.success(), "{}", stderr(&output));
    let bytes = std::fs::read(app.join("app.sk8r")).unwrap();
    let compiled = skate_program::Bundle::from_bytes(&bytes, skate_config::LARGEST_BUILD_SIZE)
        .unwrap()
        .compile()
        .unwrap()
        .0;
    let own: Vec<&str> = compiled
        .files
        .iter()
        .map(|(_, name)| name.as_str())
        .filter(|name| !name.starts_with('<'))
        .collect();
    assert_eq!(
        own,
        ["src/index.sk8", "src/lib/first.sk8", "src/lib/second.sk8"]
    );
}

/// A Skate later than this one: a project naming it is refused.
fn later_skate() -> skate_config::SkateVersion {
    let running = skate_config::read_current_minor();
    skate_config::SkateVersion {
        minor: running.minor + 1,
        ..running
    }
}

/// The project is written as a path, decided by its form and never by
/// what's on disk: a bare word is refused even with a project folder of
/// that name beside it, with the path to write instead, since a bare
/// word will name an app once projects can declare several. The same
/// rule, and the same cases, are `skate serve`'s and `skate test`'s.
#[test]
fn a_bare_word_is_refused_and_a_path_is_built() {
    let (dir, app) = project("semantic/ok/app");
    let parent = dir.path();
    assert_eq!(
        refused(parent, &["app"]),
        "error: `app` isn't a path. Skate keeps a name like this for an app, which a project can't declare yet. To use the folder, write `skate build ./app`\n"
    );
    assert!(!app.join("app.sk8r").exists());
    // A folder with a `/`, then `skate.toml` with none: each builds the
    // project.
    for (folder, given) in [(parent, "./app"), (app.as_path(), "skate.toml")] {
        let output = build(folder, &[given]);
        assert!(output.status.success(), "{given}: {}", stderr(&output));
        assert!(app.join("app.sk8r").is_file(), "{given}");
        std::fs::remove_file(app.join("app.sk8r")).unwrap();
    }
    // A `.sk8r` with no `/` is a path too: its listing is written.
    assert!(build(&app, &[]).status.success());
    let output = build(&app, &["app.sk8r", "--emit", "listing", "-o", "-"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(!stdout(&output).is_empty());
}
