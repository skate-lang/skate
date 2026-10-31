//! Runs the `skate-fix` binary on temporary files and projects.

use std::process::{Command, Output};

fn fix(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_skate-fix"))
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .unwrap()
}

/// Writes `before` to a file, runs `skate fix` on it, and returns the
/// result.
fn fixed(before: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.sk8");
    std::fs::write(&file, before).unwrap();
    let output = fix(&[file.as_os_str()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::read_to_string(&file).unwrap()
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
fn dry_run_shows_a_diff_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.sk8");
    std::fs::write(&file, "constant a = 1\n").unwrap();
    let output = fix(&["--dry-run".as_ref(), file.as_os_str()]);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("-constant a = 1\n+constant a = 1;\n"),
        "{stdout}"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "constant a = 1\n");
}

#[test]
fn adds_an_import_when_one_file_offers_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src/lib")).unwrap();
    std::fs::write(root.join("skate.toml"), "[project]\n").unwrap();
    std::fs::write(
        root.join("src/lib/helpers.sk8"),
        "export constant helper = (): integer => 1;\n",
    )
    .unwrap();
    let index = root.join("src/index.sk8");
    std::fs::write(&index, "import lib.helpers [];\n\nconstant a = helper()\n").unwrap();
    let output = fix(&[index.as_os_str()]);
    assert!(output.status.success());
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
    std::fs::write(root.join("skate.toml"), "[project]\n").unwrap();
    let index = root.join("src/index.sk8");
    std::fs::write(
        &index,
        "import @skate.http [Request, Status];\nimport @skate.errors [MissingKey];\n\nexport constant path = (request: Request): string => request.url.path;\n",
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
