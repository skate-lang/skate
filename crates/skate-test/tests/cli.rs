//! Runs `skate-test` on the projects in `corpus/test`: the human report
//! is snapshotted, with the exit code; `--format=json` is checked for
//! its shape.

use std::path::Path;
use std::process::Command;

fn run(project: &Path, args: &[&str]) -> (String, i32) {
    let output = Command::new(env!("CARGO_BIN_EXE_skate-test"))
        .arg(project)
        .args(args)
        .env_remove("CI")
        .output()
        .expect("skate-test runs");
    let stdout = String::from_utf8(output.stdout).expect("UTF-8");
    (stdout, output.status.code().unwrap_or(-1))
}

#[test]
fn reports_passing_failing_and_stopped_files() {
    // What each project is *for*, so a Skate test breaking in one of
    // them fails on its own terms. Without this the only assertion is
    // the snapshot, and a project's tests going from passing to failing
    // reads as "a `skate test` CLI snapshot changed" -- measured: two
    // of `database`'s forty tests failed under a one-character change
    // to the standard library, and this test reported it as one
    // failure, named after the harness, four steps from the cause.
    // `database` is also the only place a whole class of defect is
    // caught (the bytes a driver binds), so it is the last project
    // whose failures should arrive under someone else's name.
    let expected = |name: &str| match name {
        "client" | "fixtures" | "folders" | "logging" | "mixed" | "secret" | "stopped" => 1,
        _ => 0,
    };
    insta::glob!("../../../corpus/test", "*/skate.toml", |config| {
        let (report, code) = run(config, &[]);
        let report = strip_kept_folders(&report);
        let name = config
            .parent()
            .and_then(|dir| dir.file_name())
            .map(|name| name.to_string_lossy().to_string())
            .expect("the project's directory name");
        assert_eq!(
            code,
            expected(&name),
            "`{name}` exited {code}, not {}. Its report:\n{report}",
            expected(&name)
        );
        insta::assert_snapshot!(format!("exit {code}\n{report}"));
    });
}

/// A test's temporary folder is removed when that test is done, not
/// when its file is: the folder they're made in is one `[files]` lists
/// by an absolute path, which every test shares, so the second test sees
/// whether the first's is still there.
// describes: "@skate.io.sk8"
#[test]
fn a_tests_temporary_folder_is_removed_when_the_test_is_done() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().canonicalize().unwrap().join("shared");
    std::fs::create_dir(&shared).unwrap();
    let shared = shared.to_str().unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n[files]\nwrite = ['{shared}/']\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("src/index.sk8"),
        "export constant main = (): void => {};\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("src/index.test.sk8"),
        format!(
            "import @skate.io [File];
import @skate.test [assertEqual, test];

test('makes one', () => {{
    constant made = File.createTemporaryFolder('{shared}') ?? panic('made');
    File.write(`{{made}}/work.txt`, bytes('working'), 'create') ?? panic('written');
    assertEqual(File.list('{shared}') ?? panic('listed'), [`{{made.slice('{shared}/'.length, made.length)}}/`]);
}});

test('finds the one before gone', () => {{
    assertEqual(File.list('{shared}') ?? panic('listed'), []);
}});
"
        ),
    )
    .unwrap();
    let (report, code) = run(dir.path(), &[]);
    assert_eq!(code, 0, "{report}");
    assert_eq!(
        std::fs::read_dir(dir.path().join("shared"))
            .unwrap()
            .count(),
        0
    );
}

/// The folders a report says it kept for failed tests, removed, and the
/// report with each path written as `<folder>`, which is new every run.
fn strip_kept_folders(report: &str) -> String {
    const KEPT: &str = "its files: ";
    report
        .lines()
        .map(|line| match line.split_once(KEPT) {
            Some((before, folder)) => {
                let _ = std::fs::remove_dir_all(folder);
                format!("{before}{KEPT}<folder>\n")
            }
            None => format!("{line}\n"),
        })
        .collect()
}

/// Each test runs in a fresh folder of its own (`corpus/test/folders`):
/// the passing ones' are removed, so the report shows only the failed
/// test's, which is kept as it left it, holding the file it wrote but
/// not its temporary folder. In
/// JSON it's the failed test's `folder`, and `null` for the others.
#[test]
fn a_failed_tests_folder_is_kept_and_shown() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/test/folders");
    let (report, code) = run(&project, &[]);
    assert_eq!(code, 1, "{report}");
    let shown: Vec<&str> = report
        .lines()
        .filter_map(|line| line.trim().strip_prefix("its files: "))
        .collect();
    let [folder] = shown[..] else {
        panic!("one folder kept, for the one failed test:\n{report}");
    };
    let folder = Path::new(folder);
    let kept = std::fs::read_to_string(folder.join("kept.txt"));
    // The temporary folder it made in `uploads/` went when it was done,
    // though the test's own folder is kept.
    let uploads = std::fs::read_dir(folder.join("uploads")).map(Iterator::count);
    std::fs::remove_dir_all(folder).expect("removed");
    assert_eq!(kept.expect("the file it wrote"), "left for a look");
    assert_eq!(uploads.expect("uploads/"), 0);

    let (report, _) = run(&project, &["--format=json"]);
    let json: serde_json::Value = serde_json::from_str(&report).expect("JSON");
    let tests = json["files"][0]["tests"].as_array().expect("tests");
    let folders: Vec<(bool, bool)> = tests
        .iter()
        .map(|test| (test["passed"] == true, test["folder"].is_string()))
        .collect();
    assert_eq!(folders.iter().filter(|(_, kept)| *kept).count(), 1);
    assert!(folders.iter().all(|(passed, kept)| passed != kept));
    for test in tests {
        if let Some(folder) = test["folder"].as_str() {
            std::fs::remove_dir_all(folder).expect("removed");
        }
    }
}

/// The examples that need a server of their own, and the test that
/// runs each one against it instead.
const ON_A_SERVER: &[(&str, &str)] = &[
    ("backoffice", "postgres.rs"),
    ("progress", "postgres.rs"),
    ("chat", "redis.rs"),
    ("inbox", "redis.rs"),
];

#[test]
fn the_examples_pass() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for (name, _) in ON_A_SERVER {
        assert!(
            examples.join(name).join("skate.toml").exists(),
            "`examples/{name}` is listed as needing a server, and isn't there"
        );
    }
    for entry in std::fs::read_dir(examples).expect("examples/") {
        let path = entry.expect("an entry").path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if ON_A_SERVER.iter().any(|(listed, _)| *listed == name) {
            continue;
        }
        for config in list_example_projects(&path) {
            let (report, code) = run(&config, &[]);
            assert_eq!(code, 0, "{}:\n{report}", config.display());
        }
    }
}

/// The repository's tools have tests of their own: the links between
/// pages that the book rewrites are the library `@local.docslinks` in
/// `tools/docs/links/`, which the root `skate.toml`'s scripts depend on
/// by its path, and the scripts' own are beside them in `tools/`. Run
/// here so the suite fails when they do.
#[test]
fn the_repository_s_tools_pass() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let config = root.join("tools/docs/links/skate.toml");
    let (report, code) = run(&config, &[]);
    assert_eq!(code, 0, "{}:\n{report}", config.display());
    assert!(report.contains(" passed, 0 failed"), "{report}");
    // The scripts load with the library read from its folder, and only
    // the files under `tools/` are the root project's: the link
    // library's tests are its own.
    let config = root.join("skate.toml");
    let (report, code) = run(&config, &[]);
    assert_eq!(code, 0, "{}:\n{report}", config.display());
    assert!(report.contains("tools/docs/book.test.sk8"), "{report}");
    assert!(report.contains("tools/retired.test.sk8"), "{report}");
    assert!(!report.contains("links/index.test.sk8"), "{report}");
}

/// The documentation site, `docs/skate.toml`, has tests of its own:
/// what it serves from the embedded version folders, and from versions
/// its tests write. Run here so the suite fails when they do; that the
/// site builds into a `.sk8r` that `skate check` passes is
/// `skate-check`'s `the_docs_site_builds_and_checks`.
#[test]
fn the_docs_site_passes() {
    let config = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/skate.toml");
    let (report, code) = run(&config, &[]);
    assert_eq!(code, 0, "{}:\n{report}", config.display());
    assert!(report.contains(" passed, 0 failed"), "{report}");
}

/// `skate test` runs only the project's own tests: a library it reads
/// through a path dependency has tests of its own, here one that fails,
/// which its own `skate test` runs and its dependent's doesn't.
// describes: "tools/packages#path-dependencies"
#[test]
fn a_path_dependency_s_tests_are_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let skate = skate_config::read_current_minor();
    let write = |path: &str, text: &str| {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    };
    write(
        "shared/skate.toml",
        &format!(
            "[project]\nskate = '{skate}'\nsource = '.'\n\n[package]\nname = '@local.shared'\nversion = '0.0.0'\nexports = ['index']\n"
        ),
    );
    write(
        "shared/index.sk8",
        "export constant double = (n: integer): integer => n * 2;\n",
    );
    write(
        "shared/index.test.sk8",
        "import @skate.test [assertEqual, test];\nimport index [double];\n\ntest('the library fails', () => {\n    assertEqual(double(2), 5);\n});\n",
    );
    write(
        "app/skate.toml",
        &format!(
            "[project]\nskate = '{skate}'\n\n[dependencies]\n'@local.shared' = {{ path = '../shared' }}\n"
        ),
    );
    write(
        "app/skate.lock",
        "{\n  \"version\": 2,\n  \"packages\": [\n    {\n      \"name\": \"@local.shared\",\n      \"path\": \"../shared\"\n    }\n  ]\n}\n",
    );
    write(
        "app/src/index.sk8",
        "import @local.shared [double];\nexport constant quadruple = (n: integer): integer => double(double(n));\n",
    );
    write(
        "app/src/index.test.sk8",
        "import @skate.test [assertEqual, test];\nimport index [quadruple];\n\ntest('the app passes', () => {\n    assertEqual(quadruple(2), 8);\n});\n",
    );
    let (report, code) = run(&dir.path().join("app/skate.toml"), &[]);
    assert_eq!(code, 0, "{report}");
    assert!(report.contains("1 passed, 0 failed"), "{report}");
    assert!(!report.contains("the library fails"), "{report}");
    let (report, code) = run(&dir.path().join("shared/skate.toml"), &[]);
    assert_eq!(code, 1, "{report}");
    assert!(report.contains("the library fails"), "{report}");
}

/// The `skate.toml` of the example project at `path`, or, for a folder
/// of projects such as `examples/first-app/`, each of its projects'.
fn list_example_projects(path: &Path) -> Vec<std::path::PathBuf> {
    let config = path.join("skate.toml");
    if config.exists() {
        return vec![config];
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return Vec::new();
    };
    let mut configs: Vec<_> = entries
        .map(|entry| entry.expect("an entry").path().join("skate.toml"))
        .filter(|config| config.exists())
        .collect();
    configs.sort();
    configs
}

/// The steps of *Your first app* are tested where they're kept, each a
/// project of its own in a folder of them: the test above runs every
/// one, so a step that stops passing fails it.
#[test]
fn the_first_app_steps_are_examples() {
    let steps = list_example_projects(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/first-app"),
    );
    assert_eq!(steps.len(), 8, "{steps:?}");
}

/// Run from inside a project, a bare `skate.toml` (or no argument at
/// all) is that project: its folder is the empty path, which once made
/// a working directory with no name ("the working directory  doesn't
/// exist") and an `embedFile` find nothing, where `.` and the full path
/// worked. `corpus/test/current_folder` does both: it embeds a file,
/// which without the fix to the project's folder finds none (E0651),
/// and configures a database listed under `[files]`, which without the
/// fix to the working directory fails to load.
#[test]
fn a_bare_skate_toml_is_the_project_in_the_current_directory() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/test/current_folder");
    for args in [&["skate.toml"][..], &[], &["."]] {
        let output = Command::new(env!("CARGO_BIN_EXE_skate-test"))
            .args(args)
            .current_dir(&project)
            .env_remove("CI")
            .output()
            .expect("skate-test runs");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(0),
            "`skate test {}`:\n{stdout}{stderr}",
            args.join(" ")
        );
        assert!(stdout.contains("passed, 0 failed"), "{stdout}");
    }
}

/// The project is written as a path, decided by its form and never by
/// what's on disk: a bare word is refused even with a project folder of
/// that name beside it, since a bare word will name an app once projects
/// can declare several; `skate build`'s and `skate serve`'s cases are
/// the same. A `.sk8r` is a path, but holds no tests, so it's refused
/// too, saying what to give instead.
#[test]
fn a_bare_word_is_refused_and_a_path_is_tested() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/test");
    let test = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_skate-test"))
            .args(args)
            .current_dir(&corpus)
            .env_remove("CI")
            .output()
            .expect("skate-test runs");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        (output.status.code(), stdout, stderr)
    };
    let (code, stdout, stderr) = test(&["passing"]);
    assert_eq!(code, Some(2), "{stdout}{stderr}");
    assert_eq!(
        stderr,
        "error: `passing` isn't a path. Skate keeps a name like this for an app, which a project can't declare yet. To use the folder, write `skate test ./passing`\n"
    );
    assert!(stdout.is_empty(), "{stdout}");
    for given in ["./passing", "passing/skate.toml"] {
        let (code, stdout, stderr) = test(&[given]);
        assert_eq!(code, Some(0), "`skate test {given}`:\n{stdout}{stderr}");
        assert!(stdout.contains("passed, 0 failed"), "{stdout}");
    }
    let (code, _, stderr) = test(&["app.sk8r"]);
    assert_eq!(code, Some(2), "{stderr}");
    assert_eq!(
        stderr,
        "error: `skate test` runs a project's tests from its source, and app.sk8r holds none: give the `skate.toml` it was built from, or that file's folder (`skate test ./guestbook`)\n"
    );
}

/// The `[files]` cases pass, and the statements refused there made no
/// file: a refusal that came only after SQLite had created the file
/// would pass the messages and fail this. (A read-only database's
/// refused insert is `skate-std`'s to show, since a test can't make a
/// file it may only read.)
#[test]
fn a_refused_file_is_never_made() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/test/files");
    let (report, code) = run(&project, &[]);
    assert_eq!(code, 0, "{report}");
    for folder in [project.clone(), std::env::current_dir().expect("a folder")] {
        for name in ["leaked.sqlite", "copied.sqlite", "other.sqlite"] {
            assert!(
                !folder.join(name).exists(),
                "{}",
                folder.join(name).display()
            );
        }
    }
}

#[test]
fn json_lists_every_test_with_its_failure() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/test/mixed");
    let (report, code) = run(&project, &["--format=json"]);
    assert_eq!(code, 1);
    let report: serde_json::Value = serde_json::from_str(&report).expect("JSON");
    assert_eq!(report["passed"], 2);
    assert_eq!(report["failed"], 2);
    let tests = report["files"][0]["tests"].as_array().expect("tests");
    assert_eq!(
        tests[0]["name"],
        serde_json::json!(["birthday", "adds a year"])
    );
    assert_eq!(tests[0]["passed"], true);
    let failure = &tests[1]["failure"];
    assert_eq!(failure["kind"], "Panic");
    assert_eq!(failure["stack"][0]["file"], "src/users.test.sk8");
    let cause = &tests[3]["failure"]["failure"];
    assert_eq!(cause["errorType"], "NotFound");
    assert_eq!(cause["trace"][0]["function"], "find");
}

#[test]
fn a_failing_test_shows_what_it_logged_and_a_passing_one_doesnt() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/test/logging");
    let (report, code) = run(&project, &[]);
    assert_eq!(code, 1, "{report}");
    assert!(
        report.contains(
            "      logged:\n        info    about to count (src/index.test.sk8:23)\n        debug   counting 1 names (src/index.sk8:6)\n"
        ),
        "{report}"
    );
    // The two passing tests logged too, and their entries stay out.
    assert!(!report.contains("counting 0 names"), "{report}");
    assert_eq!(report.matches("logged:").count(), 1, "{report}");

    let (report, _) = run(&project, &["--format=json"]);
    let report: serde_json::Value = serde_json::from_str(&report).expect("JSON");
    let tests = report["files"][0]["tests"].as_array().expect("tests");
    assert_eq!(
        tests[2]["log"],
        serde_json::json!([
            { "level": "info", "message": "about to count", "file": "src/index.test.sk8", "line": 23 },
            { "level": "debug", "message": "counting 1 names", "file": "src/index.sk8", "line": 6 },
        ])
    );
    assert_eq!(tests[0]["log"].as_array().map(Vec::len), Some(2));
}

#[test]
fn a_failed_comparison_redacts_secrets() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/test/secret");
    let (report, code) = run(&project, &[]);
    assert_eq!(code, 1, "{report}");
    assert!(
        report.contains("actual:   Account { name: 'ada', apiKey: [redacted] }"),
        "{report}"
    );
    assert!(
        report.contains("differ at: apiKey ([redacted] ≠ [redacted])"),
        "{report}"
    );
    // Neither secret, nor any part of one, is in the report.
    for part in ["sk_live", "4f1c", "9e7a"] {
        assert!(!report.contains(part), "`{part}` leaked:\n{report}");
    }
}

#[test]
fn a_project_with_errors_stops_before_running() {
    let dir = tempfile::tempdir().expect("a directory");
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("src/index.test.sk8"),
        "import @skate.test [test];\ntest('x', () => { missing(); });\n",
    )
    .unwrap();
    let (_, code) = run(dir.path(), &[]);
    assert_eq!(code, 1);
}

/// A test file is a root of what `skate test` loads: the file it
/// imports runs though the entrypoint never imports it, and its result
/// is the one written here (a wrong answer would fail). A file nothing
/// imports isn't loaded, so its type error doesn't stop the tests.
#[test]
fn a_test_files_imports_are_loaded_and_nothing_else() {
    let dir = tempfile::tempdir().expect("a directory");
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join("src/lib")).unwrap();
    std::fs::write(
        dir.path().join("src/index.sk8"),
        "export constant name = 'app';\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("src/lib/sums.sk8"),
        "export constant double = (n: integer): integer => n * 2;\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("src/lib/sums.test.sk8"),
        "import @skate.test [test, assertEqual];\nimport lib.sums [double];\n\ntest('doubles', () => {\n    assertEqual(double(21), 42);\n});\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("src/unused.sk8"),
        "export constant count: integer = 'three';\n",
    )
    .unwrap();
    let (report, code) = run(dir.path(), &[]);
    assert_eq!(code, 0, "{report}");
    assert!(report.contains("1 passed"), "{report}");
}

#[test]
fn a_mistake_in_the_settings_stops_before_running() {
    let dir = tempfile::tempdir().expect("a directory");
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\nsorce = 'src'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("src/index.test.sk8"),
        "import @skate.test [test];\ntest('x', () => {});\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_skate-test"))
        .arg(dir.path())
        .output()
        .expect("skate-test runs");
    let stderr = String::from_utf8(output.stderr).expect("UTF-8");
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr.contains("error[E0701]"), "{stderr}");
}

/// A project whose one test passes only under the profile whose
/// `payments` it expects: development's and production's differ, so the
/// result says which profile's parameters the program read.
fn write_parameters_project(expected: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a directory");
    std::fs::write(
        dir.path().join("skate.toml"),
        format!("[project]\nskate = '{}'\n\n[profiles.development.parameters]\npayments = 'sandbox'\n\n[profiles.production.parameters]\npayments = 'live'\n", skate_config::read_current_minor()),
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("src/index.test.sk8"),
        format!(
            "import @skate.test [test, assertEqual];
import @skate.process [ProfileParameters];

type Parameters = {{ payments: 'sandbox' | 'live' }};

constant parameters = try ProfileParameters.decode(Parameters, ProfileParameters.read());

test('reads its profile', () => {{
    assertEqual(parameters.payments, '{expected}');
}});
"
        ),
    )
    .unwrap();
    dir
}

/// Tests run under `development` unless a profile is named, so they never
/// read production's parameters by leaving the flag out.
#[test]
fn tests_read_development_parameters_unless_told_otherwise() {
    let (report, code) = run(write_parameters_project("sandbox").path(), &[]);
    assert_eq!(code, 0, "{report}");
    let (report, code) = run(write_parameters_project("live").path(), &[]);
    assert_eq!(code, 1, "not production by default:\n{report}");
    let (report, code) = run(
        write_parameters_project("live").path(),
        &["--profile", "production"],
    );
    assert_eq!(code, 0, "{report}");
}

#[test]
fn an_unknown_profile_stops_before_running() {
    let output = Command::new(env!("CARGO_BIN_EXE_skate-test"))
        .arg(write_parameters_project("sandbox").path())
        .args(["--profile", "staging"])
        .output()
        .expect("skate-test runs");
    let stderr = String::from_utf8(output.stderr).expect("UTF-8");
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr.contains("has no profile `staging`; its profiles are `development`, `production`"),
        "{stderr}"
    );
}

/// A project naming a later Skate runs no tests: the settings' error is
/// shown, and the code isn't read (its type error isn't reported).
#[test]
fn a_project_for_a_later_skate_runs_no_tests() {
    let (later, running) = (read_later_skate(), skate_config::read_current_minor());
    let dir = tempfile::tempdir().expect("a directory");
    std::fs::write(
        dir.path().join("skate.toml"),
        format!("[project]\nskate = '{later}'\n"),
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("src/index.test.sk8"),
        "export constant count: integer = 'three';\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_skate-test"))
        .arg(dir.path())
        .env("NO_COLOR", "1")
        .output()
        .expect("skate-test runs");
    let stderr = String::from_utf8(output.stderr).expect("UTF-8");
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr.contains(&format!(
            "error[E0717]: this project needs Skate {later} or later, and this is Skate {running}"
        )),
        "{stderr}"
    );
    assert!(!stderr.contains("E0304"), "{stderr}");
}

/// Under `skate test` no program is ever started. `Command.configure`
/// still checks `[commands] run` (an unlisted program is refused as it
/// is anywhere), but a listed one isn't looked for, so it needn't be
/// installed, and running it stops the test saying why: the program,
/// which would leave a file behind, never ran.
#[test]
fn a_test_never_starts_a_program() {
    let dir = tempfile::tempdir().expect("a directory");
    let root = dir.path().canonicalize().unwrap();
    let marker = root.join("marker");
    std::fs::write(&marker, "#!/bin/sh\n: > \"$(dirname \"$0\")/ran\"\n").unwrap();
    std::fs::set_permissions(&marker, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n[commands]\nrun = ['{}', 'skate-not-installed']\n",
            skate_config::read_current_minor(),
            marker.display()
        ),
    )
    .unwrap();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(
        root.join("src/index.test.sk8"),
        format!(
            "import @skate.command [Command];
import @skate.test [assertEqual, test];

test('an unlisted program is refused', () => {{
    constant refused = match (Command.configure('/bin/echo')) {{
        failed: Error => 'refused',
        Command => 'configured',
    }};
    assertEqual(refused, 'refused');
}});

test('a listed program that is not installed is configured', () => {{
    Command.configure('skate-not-installed') ?? panic('configured');
}});

test('a listed program never starts', () => {{
    constant marker = Command.configure('{}') ?? panic('configured');
    marker.run([]) ?? panic('ran');
}});
",
            marker.display()
        ),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_skate-test"))
        .arg(&root)
        .env("NO_COLOR", "1")
        .output()
        .expect("skate-test runs");
    let report = String::from_utf8(output.stdout).expect("UTF-8");
    assert_eq!(output.status.code(), Some(1), "{report}");
    assert!(
        report.contains("2 passed") && report.contains("1 failed"),
        "{report}"
    );
    assert!(
        report.contains(&format!(
            "a test ran `{}` without `interceptCommand`: under `skate test` no program is ever started",
            marker.display()
        )),
        "{report}"
    );
    assert!(!root.join("ran").exists(), "the program ran");
}

/// `interceptCommand` answers a command's runs in a test: the handler
/// gets what `run` was given and returns what `run` returns, a failure
/// included, after the checks a run makes before it starts anything.
/// For a command with `fixedArguments` and a `directory`, it gets the
/// whole list and the folder the run starts in, the command's own when
/// the run names none. The program never starts, and the handler lasts
/// only the test that set it.
#[test]
fn a_test_answers_a_command_with_its_handler() {
    let dir = tempfile::tempdir().expect("a directory");
    let root = dir.path().canonicalize().unwrap();
    let marker = root.join("marker");
    std::fs::write(&marker, "#!/bin/sh\n: > \"$(dirname \"$0\")/ran\"\n").unwrap();
    std::fs::set_permissions(&marker, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n[commands]\nrun = ['{}']\n\n[files]\nread = ['repository/']\n",
            skate_config::read_current_minor(),
            marker.display()
        ),
    )
    .unwrap();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(
        root.join("src/index.test.sk8"),
        format!(
            "import @skate.command [Command, CommandOutput, ExitError, RunError, StartError, StopError];
import @skate.test [assertEqual, interceptCommand, test];
import @skate.timestamp [Duration];

constant marker = Command.configure('{0}') ?? panic('configured');
constant fetch = Command.configure(
    '{0}',
    fixedArguments = ['fetch', '--'],
    directory = 'repository',
) ?? panic('configured');

constant show = (ran: Result<CommandOutput, RunError>): string => match (ran) {{
    failed: ExitError => `ExitError {{failed.status}} {{string(failed.errorOutput) ?? panic('text')}}`,
    failed: StartError => `StartError {{failed.reason}}`,
    failed: StopError => `StopError {{failed.reason}}`,
    done: CommandOutput => string(done.output) ?? panic('text'),
}};

test('the handler gets what run was given', () => {{
    interceptCommand(marker, (arguments, input, directory) => ok(CommandOutput({{
        output: bytes(`{{arguments.join('|')}} / {{string(input) ?? panic('text')}} / {{directory ?? 'none'}}`),
        errorOutput: bytes(''),
        duration: Duration.fromSeconds(0),
    }})));
    assertEqual(show(marker.run(['log', '--', 'a b'])), 'log|--|a b /  / none');
    assertEqual(
        show(marker.run(['cat-file'], input = bytes('ref'), directory = 'repository')),
        'cat-file / ref / repository',
    );
}});

test('the handler gets the whole list and the folder the run starts in', () => {{
    interceptCommand(fetch, (arguments, input, directory) => ok(CommandOutput({{
        output: bytes(`{{arguments.join('|')}} / {{directory ?? 'none'}}`),
        errorOutput: bytes(''),
        duration: Duration.fromSeconds(0),
    }})));
    assertEqual(show(fetch.run(['--upload-pack=x', 'origin'])), 'fetch|--|--upload-pack=x|origin / repository');
    assertEqual(
        show(fetch.run(['origin', `b{{'\\u{{0}}'}}c`])),
        'StartError argument 4 holds a NUL, which no program can be given',
    );
}});

test('the handler can fail as the program would', () => {{
    interceptCommand(marker, (arguments, input, directory) => failure(ExitError({{
        program: 'marker',
        status: 128,
        output: bytes(''),
        errorOutput: bytes(`fatal: {{arguments[0] ?? 'nothing'}}`),
    }})));
    assertEqual(show(marker.run(['fetch'])), 'ExitError 128 fatal: fetch');
}});

test('a run is checked before the handler is called', () => {{
    interceptCommand(marker, (arguments, input, directory) => panic('the handler was called'));
    assertEqual(
        show(marker.run(['a', `b{{'\\u{{0}}'}}c`])),
        'StartError argument 2 holds a NUL, which no program can be given',
    );
    assertEqual(show(marker.run([], directory = 'elsewhere')).startsWith('StartError `elsewhere` isn\\'t a folder'), true);
}});

test('a handler lasts only its own test', () => {{
    marker.run([]) ?? panic('ran');
}});
",
            marker.display()
        ),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_skate-test"))
        .arg(&root)
        .env("NO_COLOR", "1")
        .output()
        .expect("skate-test runs");
    let report = String::from_utf8(output.stdout).expect("UTF-8");
    assert_eq!(output.status.code(), Some(1), "{report}");
    assert!(
        report.contains("4 passed") && report.contains("1 failed"),
        "{report}"
    );
    assert!(
        report.contains("a handler lasts only its own test")
            && report.contains("without `interceptCommand`"),
        "{report}"
    );
    assert!(!root.join("ran").exists(), "the program ran");
}

/// A Skate later than this one: a project naming it is refused.
fn read_later_skate() -> skate_config::SkateVersion {
    let running = skate_config::read_current_minor();
    skate_config::SkateVersion {
        minor: running.minor + 1,
        ..running
    }
}

/// A check that refuses the program as it loads stops `skate test`
/// before any test runs, its diagnostic shown as a checker error is: the
/// startup check of `corpus/test/startup_check`, given a grant to a role
/// that isn't one, says so at the line that granted it, after `app/`.
// describes: "@skate.diagnostics.sk8"
#[test]
fn a_refusal_as_the_program_loads_stops_the_tests() {
    let dir = tempfile::tempdir().unwrap();
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/test/startup_check");
    for file in [
        "skate.toml",
        "src/lib/permissions.sk8",
        "src/lib/permissions.test.sk8",
    ] {
        let at = dir.path().join(file);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::copy(corpus.join(file), at).unwrap();
    }
    std::fs::write(
        dir.path().join("src/index.sk8"),
        "import lib.permissions [Permissions];

export constant permissions = Permissions.create()
    .allow('editor', 'posts.write')
    .allow('edtor', 'posts.delete')
    .check(['reader', 'editor']);
",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_skate-test"))
        .arg(dir.path())
        .env("NO_COLOR", "1")
        .output()
        .expect("skate-test runs");
    let stdout = String::from_utf8(output.stdout).expect("UTF-8");
    let stderr = String::from_utf8(output.stderr).expect("UTF-8");
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert_eq!(stdout, "", "no test ran");
    assert!(
        stderr.starts_with(
            "error[app/unknownRole]: posts.delete is allowed to the role edtor, which isn't a role\n  ╭▸ src/index.sk8:5:6\n"
        ),
        "{stderr}"
    );
    assert!(stderr.contains("no role named edtor"), "{stderr}");
    assert!(
        stderr.contains("help: use one of those roles, or add edtor to the roles"),
        "{stderr}"
    );
}

/// The tests of [`set_limits_in_a_test_is_held_to_the_profile`].
const LIMITED_TESTS: &str = "import @skate.process [setLimits];
import @skate.test [assertEqual, test];
import @skate.timestamp [Duration];
import index [fill];

test('within the maximum', () => {
    setLimits(memory = 4_000_000);
    assertEqual(fill(), 2_000_000);
});
test('lowered', () => {
    setLimits(memory = 1_000_000);
    assertEqual(fill(), 2_000_000);
});
test('past the maximum', () => {
    setLimits(time = Duration.fromSeconds(3));
});
test('only its own', () => {
    assertEqual(fill(), 2_000_000);
});
";

// describes: "@skate.process.sk8"
/// Under `skate test`, `setLimits` is held to the profile's maximum as a
/// request is, though the test started with its own generous limits:
/// what it asks for within the maximum becomes the test's limit, asking
/// past it fails the test with the line to write, and a limit one test
/// set is gone by the next.
#[test]
fn set_limits_in_a_test_is_held_to_the_profile() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n[profiles.development.limits]\ntime = {{ default = '1s', maximum = '2s' }}\nmemory = {{ default = '1MB', maximum = '4MB' }}\nbody = '1MB'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("src/index.sk8"),
        "// Two million characters: two million bytes of values.\nexport constant fill = (): integer => ''.padEnd(2_000_000, '=').length;\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("src/index.test.sk8"), LIMITED_TESTS).unwrap();
    let (report, code) = run(&dir.path().join("skate.toml"), &[]);
    assert_eq!(code, 1, "{report}");
    assert_eq!(
        report,
        "src/index.test.sk8
  ✓ within the maximum
  ✗ lowered
      stopped when its values took more than 976.6 KB, the memory limit for a run
          at fill (src/index.sk8:2:42)
          at test('lowered') (src/index.test.sk8:12:17)
  ✗ past the maximum
      `setLimits` asked for 3s of time, but the `development` profile allows at most 2s: to allow it, write `time = { default = '1s', maximum = '3s' }` under `[profiles.development.limits]` in `skate.toml`. Each request still starts with 1s, and only one that calls `setLimits` gets more
          at test('past the maximum') (src/index.test.sk8:15:5)
  ✓ only its own

4 tests in 1 file: 2 passed, 2 failed
"
    );
}
