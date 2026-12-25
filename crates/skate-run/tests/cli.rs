//! `skate run` as a program, end to end: how a script is named, how its
//! command line reaches `main`, each exit status, what it writes where,
//! its grants, working directory, limits and signals. The checks on a
//! script's file are the conformance corpus's (`corpus/features/scripts`).

use std::io::{BufRead, BufReader};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// A project in a new folder: `skate.toml` with `config` after its
/// `[project]` table, and `files` under it.
fn project(config: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n{config}",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    for (path, text) in files {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    dir
}

fn command(cwd: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_skate-run"));
    command.args(args).current_dir(cwd).env("NO_COLOR", "1");
    command
}

fn run(cwd: &Path, args: &[&str]) -> Output {
    command(cwd, args).output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A log line's message: everything from column 47.
fn messages(log: &str) -> Vec<String> {
    log.lines()
        .map(|line| line.get(46..).unwrap_or_default().to_string())
        .collect()
}

const ARGUMENTS: &str = "import @skate.io [print];

// A top-level constant that stops: computed only once a run gets that far.
constant guard: integer = panic('the top-level constants were computed');

/// Shows what it was given.
///
/// Its arguments, as `main` got them.
export constant main = (
    first: string,
    second: string,
    batch: integer = 500,
    dryRun: boolean = false,
    tag: string[] = [],
    rest: string[],
): void => {
    constant dry = (dryRun) ? 'yes' : 'no';
    print(`first={first} second={second} batch={batch} dryRun={dry} tag={tag.join(',')} rest={rest.join(',')} guard={guard}`);
};
";

const ECHO: &str = "import @skate.io [print];

export constant main = (
    first: string,
    second: string,
    batch: integer = 500,
    dryRun: boolean = false,
    tag: string[] = [],
    rest: string[],
): void => {
    constant dry = (dryRun) ? 'yes' : 'no';
    print(`first={first} second={second} batch={batch} dryRun={dry} tag={tag.join(',')} rest={rest.join(',')}`);
};
";

/// Each rule of the command line, with values that tell a swap, a
/// default and a flag's absence from the right answer: two positionals
/// of one type in their order, an option before and after them, an
/// array from repeats in order, and `--` ending the options.
#[test]
fn the_command_line_fills_mains_parameters() {
    let dir = project("", &[("src/scripts/echo.sk8", ECHO)]);
    let output = run(dir.path(), &["src/scripts/echo.sk8", "a", "b"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "first=a second=b batch=500 dryRun=no tag= rest=\n"
    );
    let output = run(
        dir.path(),
        &[
            "src/scripts/echo.sk8",
            "--batch",
            "7",
            "b",
            "a",
            "--tag",
            "x",
            "--dryRun",
            "--tag=y",
            "c",
            "--",
            "--batch",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "first=b second=a batch=7 dryRun=yes tag=x,y rest=c,--batch\n"
    );
    let output = run(
        dir.path(),
        &["src/scripts/echo.sk8", "a", "b", "--dryRun=false"],
    );
    assert_eq!(
        stdout(&output),
        "first=a second=b batch=500 dryRun=no tag= rest=\n"
    );
}

/// An option is named by a parameter, in any script, and the name typed
/// is composed like any name, since pasted text may spell `é` as `e`
/// and an accent. Its value is data, kept exactly as given: the
/// decomposed value stays two characters longer than the composed one.
#[test]
fn an_option_is_named_in_any_script_and_composed() {
    let script = "import @skate.io [print];\n\nexport constant main = (prénom: string = 'personne'): void => {\n    \
                  print(`{prénom} {prénom.length}`);\n};\n";
    let dir = project("", &[("src/scripts/salut.sk8", script)]);
    for option in ["--pr\u{e9}nom", "--pre\u{301}nom"] {
        let output = run(dir.path(), &["src/scripts/salut.sk8", option, "Zoe\u{301}"]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{option}: {}",
            stderr(&output)
        );
        assert_eq!(stdout(&output), "Zoe\u{301} 4\n", "{option}");
    }
}

/// `--help` prints the usage from the signature and the `///` comment,
/// and runs nothing: not even the top-level constant that would stop.
#[test]
fn help_describes_main_and_runs_nothing() {
    let dir = project("", &[("src/scripts/arguments.sk8", ARGUMENTS)]);
    let output = run(dir.path(), &["src/scripts/arguments.sk8", "--help"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "Shows what it was given.

Its arguments, as `main` got them.

Usage: skate run src/scripts/arguments.sk8 <first> <second> [--batch <integer>] [--dryRun] [--tag <string>]... [<rest>...]

Arguments:
  <first>             a `string`
  <second>            a `string`
  [<rest>...]         the remaining arguments

Options:
  --batch <integer>   default: 500
  --dryRun            default: false
  --tag <string>      given once for each; default: []
  --help              show this and run nothing
"
    );
    assert_eq!(stderr(&output), "");
}

/// A line that doesn't fit `main` is refused with status 2, saying what
/// to do and that nothing ran, and the top-level constants aren't computed.
#[test]
fn a_command_line_that_doesnt_fit_runs_nothing() {
    let dir = project("", &[("src/scripts/arguments.sk8", ARGUMENTS)]);
    let refused = |args: &[&str], says: &str| {
        let mut all = vec!["src/scripts/arguments.sk8"];
        all.extend(args);
        let output = run(dir.path(), &all);
        let text = stderr(&output);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {text}");
        assert!(
            text.starts_with(&format!("error: {says}")),
            "{args:?}: {text}"
        );
        assert!(
            text.contains("\nUsage: skate run src/scripts/arguments.sk8 <first>"),
            "{text}"
        );
        assert!(text.contains("Nothing was run."), "{text}");
        assert!(!text.contains("computed"), "{text}");
        assert_eq!(stdout(&output), "");
    };
    refused(
        &["a", "b", "--dry-run"],
        "`--dry-run` must be spelt as the parameter is: `--dryRun`",
    );
    refused(
        &["a", "b", "--batsh", "2"],
        "`main` in src/scripts/arguments.sk8 has no option `--batsh`",
    );
    refused(
        &["a"],
        "`second` is missing: `main` needs a `string` for it",
    );
    refused(
        &["a", "b", "--batch", "lots"],
        "`batch` should be `integer`, but it's the string \"lots\"",
    );
    refused(&["a", "b", "-n"], "`-n` isn't an option");
    refused(&["--first", "a", "b"], "`first` is given by its place");
}

/// A failure `main` returns is status 1, reported as an `error` entry
/// whose every line carries the run's reference: the failure, the path
/// it passed through and a help line. What the script printed went to
/// standard output, and nothing else did.
#[test]
fn a_returned_failure_is_an_error_entry() {
    let dir = project(
        "",
        &[(
            "src/scripts/fails.sk8",
            "import @skate.errors [SimpleError];
import @skate.io [print];
import @skate.log [log];

constant step = (): Result<void, Error> => {
    fail SimpleError({ reason: 'the disk is full' });
};

export constant main = (): Result<void, Error> => {
    print('before');
    log('info', 'stepping');
    try step();
};
",
        )],
    );
    let output = run(dir.path(), &["src/scripts/fails.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stdout(&output), "before\n");
    let log = stderr(&output);
    assert_eq!(
        messages(&log),
        [
            "stepping (src/scripts/fails.sk8:11)",
            "src/scripts/fails.sk8 failed: the disk is full",
            "  failed at step (src/scripts/fails.sk8:6:5)",
            "  passed on at main (src/scripts/fails.sk8:12:5)",
            "  help: `main` returned this failure. To continue instead, handle the failure where it happens, with `.catch((error) => …)`, or `??` and a value to use instead",
        ],
        "{log}"
    );
    let references: std::collections::BTreeSet<&str> =
        log.lines().map(|line| &line[33..45]).collect();
    assert_eq!(references.len(), 1, "{log}");
    assert_ne!(references.first(), Some(&"-           "), "{log}");
    assert!(
        log.lines()
            .skip(1)
            .all(|line| line[25..32].trim() == "error"),
        "{log}"
    );

    // With `--format json`, the stage it stopped at.
    let output = run(dir.path(), &["--format", "json", "src/scripts/fails.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    let last = stderr(&output).lines().last().unwrap().to_string();
    let document: serde_json::Value = serde_json::from_str(&last).unwrap();
    assert_eq!(document["stage"], "run");
    assert_eq!(
        document["failure"]["failure"]["message"],
        "the disk is full"
    );
}

/// A `ScriptExit` from `main` is the ending the script chose: the
/// status it names, and on standard error its reason as it is and
/// nothing else, with no log entry, under either format; an empty
/// reason writes nothing. A status a script may not choose (0, 2, 126
/// and up) is reported in full as a failure, status 1, saying why. The
/// witnesses are 3 and 1, which tell a chosen status from the status
/// of a failure, and a `ScriptExit` passed on through `try`.
#[test]
fn a_script_exit_ends_with_its_status_and_only_its_reason() {
    let script = |status: &str, reason: &str| {
        format!(
            "import @skate.errors [ScriptExit];
import @skate.io [print];

constant check = (): Result<void, Error> => {{
    fail ScriptExit({{ status: {status}, reason: '{reason}' }});
}};

export constant main = (): Result<void, Error> => {{
    print('before');
    try check();
}};
"
        )
    };
    let dir = project(
        "",
        &[
            ("src/scripts/three.sk8", &script("3", "2 names are retired")),
            ("src/scripts/quiet.sk8", &script("1", "")),
            ("src/scripts/zero.sk8", &script("0", "fine")),
            ("src/scripts/two.sk8", &script("2", "usage")),
            ("src/scripts/high.sk8", &script("126", "")),
        ],
    );
    for format in ["human", "json"] {
        let output = run(dir.path(), &["--format", format, "src/scripts/three.sk8"]);
        assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
        assert_eq!(stdout(&output), "before\n");
        assert_eq!(stderr(&output), "2 names are retired\n", "{format}");
    }
    let output = run(dir.path(), &["src/scripts/quiet.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stdout(&output), "before\n");
    assert_eq!(stderr(&output), "");
    for (file, help) in [
        (
            "src/scripts/zero.sk8",
            "  help: a `ScriptExit`'s status must be 1, or 3 to 125, and this one is 0; 0 says the script succeeded, which a failure can't: return from `main` instead",
        ),
        (
            "src/scripts/two.sk8",
            "  help: a `ScriptExit`'s status must be 1, or 3 to 125, and this one is 2; 2 says the command line was wrong and nothing ran",
        ),
        (
            "src/scripts/high.sk8",
            "  help: a `ScriptExit`'s status must be 1, or 3 to 125, and this one is 126; 126 and up are the shell's and the signals'",
        ),
    ] {
        let output = run(dir.path(), &[file]);
        assert_eq!(output.status.code(), Some(1), "{file}");
        let log = messages(&stderr(&output));
        assert!(log[0].starts_with(&format!("{file} failed: ")), "{log:?}");
        assert_eq!(log.last().map(String::as_str), Some(help), "{log:?}");
    }
}

/// A panic is status 1 with its stack, a top-level constant that stops is
/// status 1 before `main` runs, and code that doesn't compile is status
/// 1 with its diagnostics: each said apart.
#[test]
fn a_panic_a_top_level_failure_and_an_error_are_status_one() {
    let dir = project(
        "",
        &[
            (
                "src/scripts/panics.sk8",
                "export constant main = (): void => {\n    panic('the ledger is out of balance');\n};\n",
            ),
            (
                "src/scripts/early.sk8",
                "import @skate.io [print];\n\nconstant port: integer = panic('no port configured');\n\nexport constant main = (): void => {\n    print(`{port}`);\n};\n",
            ),
            (
                "src/scripts/wrong.sk8",
                "export constant main = (): void => {\n    constant count: integer = 'three';\n};\n",
            ),
        ],
    );
    let output = run(dir.path(), &["src/scripts/panics.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    let log = messages(&stderr(&output));
    assert_eq!(
        log[0],
        "src/scripts/panics.sk8 stopped: the ledger is out of balance"
    );
    assert_eq!(
        log.last().unwrap(),
        "  This is a panic: a bug in the program, not a failure it reported."
    );
    let output = run(dir.path(), &["src/scripts/early.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stdout(&output), "");
    assert!(
        messages(&stderr(&output))[0].starts_with("src/scripts/early.sk8 wasn't run: "),
        "{}",
        stderr(&output)
    );
    let output = run(dir.path(), &["--format", "json", "src/scripts/early.sk8"]);
    let last = stderr(&output).lines().last().unwrap().to_string();
    let document: serde_json::Value = serde_json::from_str(&last).unwrap();
    assert_eq!(document["stage"], "load");
    let output = run(dir.path(), &["src/scripts/wrong.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("error[E0304]"),
        "{}",
        stderr(&output)
    );
    let output = run(dir.path(), &["--format", "json", "src/scripts/wrong.sk8"]);
    let document: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(document["stage"], "check");
}

const RECORD: &str = "import @skate.io [print];
import @skate.sql [sql, Database];

export constant main = (note: string): Result<void, Error> => {
    constant db = try Database.configure('sqlite:notes.sqlite');
    try db.execute(sql`CREATE TABLE IF NOT EXISTS notes (text TEXT)`);
    try db.execute(sql`INSERT INTO notes (text) VALUES ({note})`);
    constant count = try db.fetchOne(integer, sql`SELECT count(*) FROM notes`);
    print(`{count} notes`);
};
";

const NOTES: &str = "[scripts.record]
entrypoint = 'scripts/record.sk8'

[scripts.record.files]
write = ['notes.sqlite']

[profiles.production]
workingDirectory = 'var'
";

/// A declared script runs by its name and, from anywhere, by its path,
/// with its own grants, in the profile's working directory: both runs
/// write the one database, under `var/`. Another script has only the
/// program's grants, and may not open it. A name nobody declared is
/// refused, listing the ones declared.
#[test]
fn a_declared_script_has_its_name_its_grants_and_the_profiles_directory() {
    let dir = project(
        NOTES,
        &[
            ("src/scripts/record.sk8", RECORD),
            (
                "src/scripts/peek.sk8",
                &RECORD.replace("(note: string)", "(note: string = 'peek')"),
            ),
            ("var/.keep", ""),
        ],
    );
    let output = run(dir.path(), &["record", "first"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "1 notes\n");
    let elsewhere = tempfile::tempdir().unwrap();
    let path = dir.path().join("src/scripts/record.sk8");
    let output = run(elsewhere.path(), &[path.to_str().unwrap(), "second"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "2 notes\n");
    assert!(dir.path().join("var/notes.sqlite").is_file());
    assert!(!elsewhere.path().join("notes.sqlite").exists());

    let output = run(dir.path(), &["src/scripts/peek.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("notes.sqlite"),
        "{}",
        stderr(&output)
    );

    let output = run(dir.path(), &["prune"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("there's no script `prune` under `[scripts]`")
            && stderr(&output).contains("its scripts are `record`"),
        "{}",
        stderr(&output)
    );
}

const APP_INDEX: &str = "import @skate.http [Application, Request, Response];
import @skate.sql [sql, Database];

export type Context = { db: Database };

constant respond = (request: Request, response: Response, context: Context): Response =>
    response.setText('served');

// Starting the app would stop here: a script must never start it.
constant start = (context: Context): Result<void, Error> => {
    panic('onStart ran');
};

export constant app = Application.create(
    onRequest = respond,
    context = Context({ db: try Database.configure('sqlite:app.sqlite') }),
    onStart = start,
);
";

const MIGRATE: &str = "import @skate.io [print];
import @skate.sql [sql];
import index [app];

export constant main = (): Result<void, Error> => {
    constant db = app.context.db;
    try db.execute(sql`CREATE TABLE IF NOT EXISTS entries (id INTEGER PRIMARY KEY)`);
    try db.execute(sql`INSERT INTO entries DEFAULT VALUES`);
    constant count = try db.fetchOne(integer, sql`SELECT count(*) FROM entries`);
    print(`{count} entries`);
};
";

/// A script imports the app and uses its database through
/// `app.context`, the migration case: the app's top-level constants are
/// computed, its `onStart` never runs, and the database is the one the
/// server opens, in the profile's working directory.
#[test]
fn a_script_uses_the_apps_handles_without_starting_it() {
    let dir = project(
        "[scripts.migrate]\nentrypoint = 'scripts/migrate.sk8'\n\n[files]\nwrite = ['app.sqlite']\n",
        &[
            ("src/index.sk8", APP_INDEX),
            ("src/scripts/migrate.sk8", MIGRATE),
        ],
    );
    let output = run(dir.path(), &["migrate"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "1 entries\n");
    assert!(
        !stderr(&output).contains("onStart ran"),
        "{}",
        stderr(&output)
    );
    let output = run(dir.path(), &["migrate"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "2 entries\n");
    assert!(dir.path().join("app.sqlite").is_file());
}

/// A built program runs its declared scripts by name, under the
/// `skate.toml` built into it, from the folder holding it: the same
/// database the source run wrote. A script it doesn't hold is refused,
/// naming the ones it does.
#[test]
fn a_built_program_runs_its_scripts_by_name() {
    let dir = project(
        NOTES,
        &[("src/scripts/record.sk8", RECORD), ("var/.keep", "")],
    );
    let output = run(dir.path(), &["record", "from source"]);
    assert_eq!(stdout(&output), "1 notes\n", "{}", stderr(&output));
    let project = skate_semantics::Project::from_config(&dir.path().join("skate.toml")).unwrap();
    let (bundle, compiled) = skate_program::bundle(&project).unwrap();
    assert_eq!(compiled.scripts.len(), 1);
    std::fs::write(
        dir.path().join("app.sk8r"),
        bundle.to_bytes(skate_config::DEFAULT_BUILD_SIZE).unwrap(),
    )
    .unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let built = dir.path().join("app.sk8r");
    let output = run(
        elsewhere.path(),
        &[built.to_str().unwrap(), "record", "built"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "2 notes\n");
    let output = run(elsewhere.path(), &[built.to_str().unwrap(), "peek"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("its scripts are `record`"),
        "{}",
        stderr(&output)
    );
}

/// A program built with a raised `buildSize` and larger than the default
/// runs its scripts: `skate run` trusts the size a `.sk8r` was built
/// with, as it trusts its code. The program is a byte or so past 256 MB,
/// from an embedded file of zeros; `skate-serve`'s
/// `serves_a_program_built_larger_than_the_default` is the server's case.
/// A header claiming more than any `.sk8r` may hold is refused.
// describes: "tools/skate-toml/project#buildSize"
#[test]
fn a_built_program_larger_than_the_default_runs() {
    let dir = project(
        "[scripts.hello]\nentrypoint = 'scripts/hello.sk8'\n",
        &[(
            "src/scripts/hello.sk8",
            "import @skate.io [print];\n\nexport constant main = (): Result<void, Error> => {\n    print('large');\n};\n",
        )],
    );
    let config = dir.path().join("skate.toml");
    let text = std::fs::read_to_string(&config).unwrap().replacen(
        "[project]\n",
        "[project]\nbuildSize = '512MB'\n",
        1,
    );
    std::fs::write(&config, text).unwrap();
    let project = skate_semantics::Project::from_config(&config).unwrap();
    let (mut bundle, _) = skate_program::bundle(&project).unwrap();
    let contents = vec![0; skate_config::DEFAULT_BUILD_SIZE as usize];
    bundle
        .contents
        .embedded
        .push(skate_program::bundle::BundledEmbed {
            written: "padding.bin".to_string(),
            path: "padding.bin".to_string(),
            package: None,
            hash: skate_semantics::embed::sha256(&contents),
            contents,
        });
    let built = dir.path().join("app.sk8r");
    let mut bytes = bundle.to_bytes(512 << 20).unwrap();
    std::fs::write(&built, &bytes).unwrap();
    let output = run(dir.path(), &[built.to_str().unwrap(), "hello"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "large\n");

    // The size, after `SK8R`, the format and the version: 4 GB and a
    // kilobyte.
    let length = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
    bytes[14 + length..14 + length + 8].copy_from_slice(&((4u64 << 30) + 1024).to_le_bytes());
    std::fs::write(&built, &bytes).unwrap();
    let output = run(dir.path(), &[built.to_str().unwrap(), "hello"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stderr(&output),
        format!(
            "error: {}: this `.sk8r` is damaged or incomplete (its header says it unpacks to as much as 4194305KB, more than the 4GB a `.sk8r` may hold); run `skate build` again\n",
            built.display()
        )
    );
}

/// A program built from an app with a path dependency holds the
/// library's code and its embedded file, so it runs with the library's
/// folder gone. The library embeds from its own folder: the app holds a
/// file at the same path with other bytes, 4 against the library's 3.
// describes: "tools/packages#path-dependencies"
#[test]
fn a_built_program_runs_without_its_path_dependency() {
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
    write("shared/assets/note.txt", "hi\n");
    write(
        "shared/index.sk8",
        "import @skate.embed [embedFile];\n\nexport constant measure = (): integer => embedFile('assets/note.txt').contents.length;\n",
    );
    write(
        "app/skate.toml",
        &format!(
            "[project]\nskate = '{skate}'\n\n[dependencies]\n'@local.shared' = {{ path = '../shared' }}\n\n[scripts.measure]\nentrypoint = 'scripts/measure.sk8'\n"
        ),
    );
    write(
        "app/skate.lock",
        "{\n  \"version\": 2,\n  \"packages\": [\n    {\n      \"name\": \"@local.shared\",\n      \"path\": \"../shared\"\n    }\n  ]\n}\n",
    );
    write("app/assets/note.txt", "app\n");
    write(
        "app/src/scripts/measure.sk8",
        "import @local.shared [measure];\nimport @skate.io [print];\n\nexport constant main = (): void => {\n    print(`{measure()} bytes`);\n};\n",
    );
    let app = dir.path().join("app");
    let output = run(&app, &["measure"]);
    assert_eq!(stdout(&output), "3 bytes\n", "{}", stderr(&output));

    let project = skate_semantics::Project::from_config(&app.join("skate.toml")).unwrap();
    let (bundle, _) = skate_program::bundle(&project).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let built = elsewhere.path().join("app.sk8r");
    std::fs::write(
        &built,
        bundle.to_bytes(skate_config::DEFAULT_BUILD_SIZE).unwrap(),
    )
    .unwrap();
    std::fs::remove_dir_all(dir.path().join("shared")).unwrap();
    let output = run(elsewhere.path(), &[built.to_str().unwrap(), "measure"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "3 bytes\n");
}

/// An executable file whose first line is `#!/usr/bin/env skate-run`
/// runs as `./hello.sk8`, its arguments reaching `main`.
#[test]
fn a_shebang_line_runs_the_file() {
    let dir = project(
        "",
        &[(
            "src/hello.sk8",
            "#!/usr/bin/env skate-run\nimport @skate.io [print];\n\nexport constant main = (name: string): void => {\n    print(`hello, {name}`);\n};\n",
        )],
    );
    let file = dir.path().join("src/hello.sk8");
    let mut permissions = std::fs::metadata(&file).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
    std::fs::set_permissions(&file, permissions).unwrap();
    let programs = Path::new(env!("CARGO_BIN_EXE_skate-run")).parent().unwrap();
    let path = format!(
        "{}:{}",
        programs.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let output = Command::new("./src/hello.sk8")
        .arg("Ada")
        .current_dir(dir.path())
        .env("PATH", path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "hello, Ada\n");
}

/// SIGINT stops the run at its next step: the transaction it left open
/// is rolled back, one `interrupted` line is logged, and the process
/// ends by the signal.
#[test]
fn a_signal_stops_the_run_and_rolls_back() {
    let dir = project(
        "[files]\nwrite = ['spin.sqlite']\n",
        &[
            (
                "src/scripts/spin.sk8",
                "import @skate.io [print];
import @skate.sql [sql, Database];

export constant main = (): Result<void, Error> => {
    constant db = try Database.configure('sqlite:spin.sqlite');
    try db.execute(sql`CREATE TABLE IF NOT EXISTS rows (n INTEGER)`);
    try db.beginTransaction();
    try db.execute(sql`INSERT INTO rows (n) VALUES (1)`);
    print('started');
    mutable turns = 0;
    while (true) {
        turns += 1;
    }
};
",
            ),
            (
                "src/scripts/count.sk8",
                "import @skate.io [print];
import @skate.sql [sql, Database];

export constant main = (): Result<void, Error> => {
    constant db = try Database.configure('sqlite:spin.sqlite');
    constant count = try db.fetchOne(integer, sql`SELECT count(*) FROM rows`);
    print(`{count} rows`);
};
",
            ),
        ],
    );
    let mut child = command(dir.path(), &["src/scripts/spin.sk8"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "started\n");
    Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.signal(), Some(2), "{}", stderr(&output));
    assert_eq!(
        messages(&stderr(&output)),
        ["src/scripts/spin.sk8 interrupted by SIGINT"]
    );
    let output = run(dir.path(), &["src/scripts/count.sk8"]);
    assert_eq!(stdout(&output), "0 rows\n", "{}", stderr(&output));
}

/// A reader of standard output that has gone ends the run quietly, by
/// SIGPIPE, with no report.
#[test]
fn a_reader_that_has_gone_ends_the_run_quietly() {
    let dir = project(
        "",
        &[(
            "src/scripts/many.sk8",
            "import @skate.io [print];\n\nexport constant main = (): void => {\n    mutable n = 0;\n    while (true) {\n        n += 1;\n        print(`line {n}`);\n    }\n};\n",
        )],
    );
    let mut child = command(dir.path(), &["src/scripts/many.sk8"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    reader.read_line(&mut line).unwrap();
    assert_eq!(line, "line 1\n");
    drop(reader);
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.signal(), Some(13), "{}", stderr(&output));
    assert_eq!(stderr(&output), "");
}

/// No time limit: a run longer than the profile's `limits.time` ends
/// well. The memory limit holds, and its report names the setting.
#[test]
fn a_script_has_the_memory_limit_and_no_time_limit() {
    let dir = project(
        "[profiles.production.limits]\ntime = '1s'\nmemory = '1MB'\n",
        &[
            (
                "src/scripts/slow.sk8",
                "import @skate.io [print];
import @skate.timestamp [Duration, Timestamp];

export constant main = (): void => {
    constant until = Timestamp.now() + Duration.fromMilliseconds(1500);
    mutable turns = 0;
    while (Timestamp.now() < until) {
        turns += 1;
    }
    print('done');
};
",
            ),
            (
                "src/scripts/greedy.sk8",
                "export constant main = (): void => {
    mutable kept: string[] = [];
    while (true) {
        kept.push(`a line of text to keep, number {kept.length}`);
    }
};
",
            ),
        ],
    );
    let output = run(dir.path(), &["src/scripts/slow.sk8"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "done\n");
    let output = run(dir.path(), &["src/scripts/greedy.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    let log = messages(&stderr(&output));
    assert!(log[0].contains("the memory limit for a run"), "{log:?}");
    assert!(
        log.last()
            .unwrap()
            .contains("`memory` under `[profiles.production.limits]`"),
        "{log:?}"
    );
}

// describes: "@skate.process.sk8"
/// A script's `setLimits` is held to the profile's maximum, as a
/// request's is: within it, the script gets what it asks for, memory
/// past the default and a time limit where it had none; past it, the
/// script stops at the call with the line to write. A script out of
/// memory under a `maximum` it hasn't asked for is told it can.
#[test]
fn a_script_changes_its_own_limits_up_to_the_maximum() {
    let fill = "// Two million characters: two million bytes of values.
constant fill = (): integer => ''.padEnd(2_000_000, '=').length;
";
    let dir = project(
        "[profiles.production.limits]\ntime = '1s'\nmemory = { default = '1MB', maximum = '4MB' }\nbody = '1MB'\n",
        &[
            (
                "src/scripts/raised.sk8",
                &format!(
                    "import @skate.io [print];
import @skate.process [setLimits];

{fill}
export constant main = (): void => {{
    setLimits(memory = 4_000_000);
    print(`{{fill()}}`);
}};
"
                ),
            ),
            (
                "src/scripts/greedy.sk8",
                &format!(
                    "import @skate.io [print];

{fill}
export constant main = (): void => {{
    print(`{{fill()}}`);
}};
"
                ),
            ),
            (
                "src/scripts/past.sk8",
                "import @skate.process [setLimits];

export constant main = (): void => {
    setLimits(memory = 5_000_000);
};
",
            ),
            (
                "src/scripts/timed.sk8",
                "import @skate.process [setLimits];
import @skate.timestamp [Duration, Timestamp];

export constant main = (): void => {
    setLimits(time = Duration.fromMilliseconds(200));
    constant until = Timestamp.now() + Duration.fromMilliseconds(600);
    mutable turns = 0;
    while (Timestamp.now() < until) {
        turns += 1;
    }
};
",
            ),
        ],
    );
    let output = run(dir.path(), &["src/scripts/raised.sk8"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "2000000\n");

    let output = run(dir.path(), &["src/scripts/greedy.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    let log = messages(&stderr(&output));
    assert_eq!(
        log.last().unwrap().trim(),
        "help: the run's values went past `memory` under `[profiles.production.limits]` in `skate.toml`, 1MB: have the script work in batches, raise it there, or start the script with `setLimits(memory = 4194304)`, which its `maximum` (4MB) allows",
        "{log:?}"
    );

    let output = run(dir.path(), &["src/scripts/past.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    let log = messages(&stderr(&output));
    assert_eq!(
        log[0],
        "src/scripts/past.sk8 stopped: `setLimits` asked for 5000000 bytes of memory (4.8MB), but the `production` profile allows at most 4MB: to allow it, write `memory = { default = '1MB', maximum = '5MB' }` under `[profiles.production.limits]` in `skate.toml`. Each request still starts with 1MB, and only one that calls `setLimits` gets more",
        "{log:?}"
    );

    // A script has no time limit until it gives itself one.
    let output = run(dir.path(), &["src/scripts/timed.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    let log = messages(&stderr(&output));
    assert_eq!(
        log[0], "src/scripts/timed.sk8 stopped: stopped after 200 ms, the time limit for a run",
        "{log:?}"
    );
}

/// A timer set during a run never fires: it's dropped as the run ends,
/// and logged.
#[test]
fn a_timer_set_in_a_script_is_dropped_and_logged() {
    let dir = project(
        "",
        &[(
            "src/scripts/remind.sk8",
            "import @skate.io [print];
import @skate.process [Timers];
import @skate.timestamp [Duration, Timestamp];

constant reminders = Timers.create();

constant remind = (note: string): Result<void, Error> => {
    print(note);
    return ok();
};

export constant main = (): void => {
    reminders.set('reminder', Timestamp.now() + Duration.fromSeconds(3600), 'late', remind);
    print('set');
};
",
        )],
    );
    let output = run(dir.path(), &["src/scripts/remind.sk8"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "set\n");
    assert_eq!(
        messages(&stderr(&output)),
        ["1 timer that hadn't fired was dropped (reminder)"]
    );
}

/// A script's name means the nearest `skate.toml` above the shell's
/// folder, whatever its `source` holds: from a repository's `corpus/`,
/// outside its root project's `source = 'tools'`, `skate run echo` is
/// still the root's script, and from `docs/`, which has a `skate.toml`
/// of its own, it's that project's (which declares none).
// describes: "tools/run"
#[test]
fn a_name_is_the_nearest_project_s_wherever_its_source_is() {
    // Still in `[project]`, after its `skate`.
    let dir = project(
        "source = 'tools'\n\n[scripts.echo]\nentrypoint = 'echo.sk8'\n",
        &[("tools/echo.sk8", ECHO), ("corpus/case.sk8", "")],
    );
    let output = run(&dir.path().join("corpus"), &["echo", "a", "b"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "first=a second=b batch=500 dryRun=no tag= rest=\n"
    );
    std::fs::create_dir(dir.path().join("docs")).unwrap();
    std::fs::write(
        dir.path().join("docs/skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let output = run(&dir.path().join("docs"), &["echo", "a", "b"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("there's no script `echo`")
            && stderr(&output).contains("which declares none"),
        "{}",
        stderr(&output)
    );
}

/// Refusals of what was named: a test file, an unknown profile, and a
/// file that exports no `main`.
#[test]
fn what_cant_be_run_is_refused() {
    let dir = project(
        "",
        &[
            ("src/scripts/echo.sk8", ECHO),
            ("src/lib/sums.sk8", "export constant one = 1;\n"),
            (
                "src/lib/sums.test.sk8",
                "import @skate.test [test];\ntest('x', () => {});\n",
            ),
        ],
    );
    let output = run(dir.path(), &["src/lib/sums.test.sk8"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("a test file, which `skate test` runs"),
        "{}",
        stderr(&output)
    );
    let output = run(
        dir.path(),
        &["--profile", "qa", "src/scripts/echo.sk8", "a", "b"],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("there's no profile `qa`"),
        "{}",
        stderr(&output)
    );
    let output = run(dir.path(), &["src/lib/sums.sk8"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("error[E0738]"),
        "{}",
        stderr(&output)
    );
}

const BACKFILL: &str = "import @skate.errors [SimpleError];
import @skate.io [print];

/// Fills `batches` batches; with `--holds`, first runs until a signal
/// stops it.
export constant main = (batches: integer, holds: boolean = false, fails: boolean = false): Result<void, Error> => {
    mutable turns = 0;
    while (holds) {
        turns += 1;
    }
    mutable done = 0;
    while (done < batches) {
        done += 1;
        print(`filled {done}`);
    }
    if (fails) {
        fail SimpleError({ reason: 'the batch table is locked' });
    }
};
";

const BACKGROUND: &str = "[scripts.backfill]
entrypoint = 'scripts/backfill.sk8'

[scripts.backfill.daemon]
logFile = 'backfill.log'
pidFile = 'backfill.pid'
";

/// What the log at `path` holds once its last line says how the run
/// ended: `ended: …`, a failure's entry and its lines, or
/// `interrupted by …`.
fn finished_log(path: &Path) -> String {
    let started = std::time::Instant::now();
    loop {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        if text.contains(" ended: ")
            || text.contains("help: `main` returned")
            || text.contains(" interrupted by ")
        {
            return text;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "the run didn't end:\n{text}"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// `-d` returns once the script is ready, saying where it logs; the log
/// holds its start line, what it printed and, last, how it ended. A
/// failure's entry is the last line of a run that fails.
#[test]
fn a_script_in_the_background_logs_its_output_and_how_it_ended() {
    let dir = project(BACKGROUND, &[("src/scripts/backfill.sk8", BACKFILL)]);
    let output = run(dir.path(), &["-d", "backfill", "2"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let line = stderr(&output);
    let log_path = dir.path().join("backfill.log");
    assert!(
        line.starts_with("started backfill in the background: process ")
            && line.ends_with(&format!(
                "logging to {}\n",
                dir.path()
                    .canonicalize()
                    .unwrap()
                    .join("backfill.log")
                    .display()
            )),
        "{line}"
    );
    let pid: u32 = line["started backfill in the background: process ".len()..]
        .split(',')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let log = finished_log(&log_path);
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 4, "{log}");
    assert_eq!(
        &lines[0][46..],
        format!("src/scripts/backfill.sk8 started in the background (process {pid}, production)")
    );
    assert_eq!(lines[1..3], ["filled 1", "filled 2"]);
    assert!(
        lines[3][46..].starts_with("src/scripts/backfill.sk8 ended: ok after "),
        "{log}"
    );

    std::fs::remove_file(&log_path).unwrap();
    let output = run(dir.path(), &["-d", "backfill", "1", "--fails"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let log = finished_log(&log_path);
    let messages = messages(&log);
    assert_eq!(
        messages[2], "src/scripts/backfill.sk8 failed: the batch table is locked",
        "{log}"
    );
    assert!(
        messages
            .last()
            .unwrap()
            .starts_with("  help: `main` returned"),
        "{log}"
    );
}

/// Ready means the arguments were read and the top-level constants
/// computed: a bad argument, or a value that stops, is reported in the
/// terminal, and nothing is left running (the pid file is gone).
#[test]
fn a_script_that_cant_start_says_so_in_the_terminal() {
    let dir = project(
        BACKGROUND,
        &[
            ("src/scripts/backfill.sk8", BACKFILL),
            (
                "src/scripts/early.sk8",
                "constant port: integer = panic('no port configured');\n\nexport constant main = (): void => {\n    constant copy = port;\n};\n",
            ),
        ],
    );
    let output = run(dir.path(), &["-d", "backfill", "lots"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("Nothing was run."),
        "{}",
        stderr(&output)
    );
    assert!(!dir.path().join("backfill.log").exists());

    let output = run(
        dir.path(),
        &[
            "-d",
            "--log",
            "early.log",
            "--pid-file",
            "early.pid",
            "src/scripts/early.sk8",
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).starts_with("error: src/scripts/early.sk8 wasn't run: "),
        "{}",
        stderr(&output)
    );
    assert!(
        stderr(&output).contains("no port configured"),
        "{}",
        stderr(&output)
    );
    assert!(!dir.path().join("early.pid").exists());
    let log = std::fs::read_to_string(dir.path().join("early.log")).unwrap();
    assert!(log.contains("wasn't run"), "{log}");
}

/// Sends SIGTERM to the process it names when it's dropped: a script
/// that runs until it's stopped is stopped however its test ends.
struct Stopping(String);

impl Drop for Stopping {
    fn drop(&mut self) {
        let _ = Command::new("kill").args(["-TERM", &self.0]).status();
    }
}

/// A table's `pidFile` means one at a time: a second launch while the
/// first runs is refused, naming the first's process id. The first
/// runs until the test stops it, so it's still running however slowly
/// the second launch comes.
#[test]
fn a_held_pid_file_refuses_a_second_launch() {
    let dir = project(BACKGROUND, &[("src/scripts/backfill.sk8", BACKFILL)]);
    let output = run(dir.path(), &["-d", "backfill", "1", "--holds"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let pid = std::fs::read_to_string(dir.path().join("backfill.pid")).unwrap();
    let pid = pid.trim();
    let holding = Stopping(pid.to_string());
    let output = run(dir.path(), &["-d", "backfill", "1"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stderr(&output),
        format!(
            "error: process {pid} is already running with the pid file {}: wait for it to end, or stop it with `kill {pid}`\n",
            dir.path()
                .canonicalize()
                .unwrap()
                .join("backfill.pid")
                .display()
        )
    );
    drop(holding);
    let log = finished_log(&dir.path().join("backfill.log"));
    assert_eq!(
        log.matches(" started in the background").count(),
        1,
        "{log}"
    );
    assert!(
        log.contains("src/scripts/backfill.sk8 interrupted by SIGTERM"),
        "{log}"
    );
    assert!(!dir.path().join("backfill.pid").exists());
}

/// One source for each file: a flag for a file the script's table
/// names is refused, naming the table's line. `--log` asks for `-d`, and
/// `-d` for somewhere to log.
#[test]
fn a_flag_for_a_file_the_table_names_is_refused() {
    let dir = project(
        BACKGROUND,
        &[
            ("src/scripts/backfill.sk8", BACKFILL),
            ("src/scripts/echo.sk8", ECHO),
        ],
    );
    let output = run(dir.path(), &["-d", "--log", "other.log", "backfill", "1"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).starts_with(
            "error: `--log` names a file that `[scripts.backfill.daemon]` already names, `logFile = 'backfill.log'`"
        ),
        "{}",
        stderr(&output)
    );
    let output = run(
        dir.path(),
        &["-d", "--pid-file", "other.pid", "backfill", "1"],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("`pidFile = 'backfill.pid'`"),
        "{}",
        stderr(&output)
    );
    let output = run(
        dir.path(),
        &["--log", "echo.log", "src/scripts/echo.sk8", "a", "b"],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("Add `-d`"), "{}", stderr(&output));
    let output = run(dir.path(), &["-d", "src/scripts/echo.sk8", "a", "b"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).starts_with("error: name the file `skate run -d` writes to: `skate run -d --log script.log src/scripts/echo.sk8`"),
        "{}",
        stderr(&output)
    );
    assert!(!dir.path().join("other.log").exists());
}

/// Opens the database at the path it's given, which only a grant allows.
const OPEN: &str = "import @skate.io [print];
import @skate.sql [sql, Database];

export constant main = (path: string): Result<void, Error> => {
    constant db = try Database.configure(`sqlite:{path}`);
    try db.execute(sql`CREATE TABLE IF NOT EXISTS notes (text TEXT)`);
    print('opened');
};
";

/// The message of the failure a run's log reports, after the script's
/// name.
fn failure(output: &Output) -> String {
    messages(&stderr(output))
        .into_iter()
        .find_map(|line| line.split_once(" failed: ").map(|(_, why)| why.to_string()))
        .unwrap_or_else(|| panic!("no failure in {}", stderr(output)))
}

/// A file outside its project's `source` is no project's, so it runs on
/// its own, as a file with no `skate.toml` above it does: it opens the
/// database the project grants, by the same full path, no more than a
/// file in no project can, while a script under `src/` opens it. The
/// refusal says how to grant it: move it under that project's `source`,
/// named from the shell's folder, and list the file there, since it has
/// no `skate.toml` of its own to add a line to.
// describes: "tools/run"
#[test]
fn a_file_outside_its_projects_source_runs_on_its_own() {
    let dir = project(
        "[files]\nwrite = ['notes.sqlite']\n",
        &[("src/scripts/open.sk8", OPEN), ("bin/open.sk8", OPEN)],
    );
    let database = dir.path().canonicalize().unwrap().join("notes.sqlite");
    let database = database.to_str().unwrap();
    let output = run(dir.path(), &["bin/open.sk8", database]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(stdout(&output), "");
    assert_eq!(
        failure(&output),
        format!(
            "`bin/open.sk8` is outside `src/`, the source folder of `./skate.toml`, so it's in no project and may open no files: to let it open `{database}`, move it under `src/` and add `'{database}'` to `[files] write` in `./skate.toml`"
        )
    );
    // From below, the paths lead up.
    let output = run(&dir.path().join("bin"), &["./open.sk8", database]);
    assert_eq!(
        failure(&output),
        format!(
            "`./open.sk8` is outside `../src/`, the source folder of `../skate.toml`, so it's in no project and may open no files: to let it open `{database}`, move it under `../src/` and add `'{database}'` to `[files] write` in `../skate.toml`"
        )
    );
    assert!(!dir.path().join("notes.sqlite").exists());
    let output = run(dir.path(), &["src/scripts/open.sk8", database]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "opened\n");
    assert!(dir.path().join("notes.sqlite").is_file());
}

/// The project a file runs in is the one whose `source` holds it, which
/// may be further up than the nearest `skate.toml`: a file in
/// `site/pages/`, below `site/skate.toml` (whose `source` is `src`), is
/// the root project's, with `source = 'site/pages'`, and has the root's
/// grant.
// describes: "tools/run"
#[test]
fn a_file_runs_in_the_project_whose_source_holds_it() {
    let dir = project(
        "source = 'site/pages'\n\n[files]\nwrite = ['notes.sqlite']\n",
        &[
            ("site/pages/open.sk8", OPEN),
            (
                "site/skate.toml",
                &format!(
                    "[project]\nskate = '{}'\n",
                    skate_config::read_current_minor()
                ),
            ),
        ],
    );
    let output = run(
        &dir.path().join("site/pages"),
        &["./open.sk8", "notes.sqlite"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "opened\n");
    assert!(dir.path().join("notes.sqlite").is_file());
}

/// A file with no `skate.toml` above it that opens a file is refused,
/// told to put it in a project, since there's no `skate.toml` to add
/// the line to; a project's own script is still given the line.
// describes: "tools/run"
#[test]
fn a_file_with_no_project_is_told_to_move_into_one() {
    const READ: &str = "import @skate.io [print, File];

export constant main = (): Result<void, Error> => {
    constant text = try string(try File.read('rows.csv'));
    print(text);
};
";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("import.sk8"), READ).unwrap();
    std::fs::write(dir.path().join("rows.csv"), "a,b\n").unwrap();
    let output = run(dir.path(), &["import.sk8"]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(
        failure(&output),
        "couldn't open `rows.csv`: `import.sk8` is in no project (there's no `skate.toml` in its folder or one above it), so it may open no files: to let it read `rows.csv`, put it in a project's source folder and add `'rows.csv'` to that project's `[files] read`; `skate init` starts a project, whose source folder is `src/`"
    );
    let dir = project("", &[("src/import.sk8", READ)]);
    let output = run(dir.path(), &["src/import.sk8"]);
    assert_eq!(
        failure(&output),
        "couldn't open `rows.csv`: `rows.csv` isn't in `skate.toml`'s `[files] read`, so the program may not read it: add a `[files]` section with `read = ['rows.csv']`"
    );
}

/// A file in no project may connect nowhere, and the refusal says so as
/// a file's does: move it into a project, whose `[network]
/// destinations` would list it, naming the nearest `skate.toml` when
/// there is one. The same script under the project's `source` is
/// granted, and one in a project that doesn't list the destination keeps
/// the line to add.
// describes: "tools/run"
#[test]
fn a_file_in_no_project_is_told_how_to_reach_a_destination() {
    const FETCH: &str = "import @skate.http [HttpClient];
import @skate.io [print];

export constant main = (): Result<void, Error> => {
    try HttpClient.configure('https://api.example.com');
    print('configured');
};
";
    let dir = project(
        "[network]\ndestinations = ['https://api.example.com']\n",
        &[("src/fetch.sk8", FETCH), ("bin/fetch.sk8", FETCH)],
    );
    let output = run(dir.path(), &["bin/fetch.sk8"]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(
        failure(&output),
        "`bin/fetch.sk8` is outside `src/`, the source folder of `./skate.toml`, so it's in no project and may connect nowhere: to let it send to `https://api.example.com`, move it under `src/` and add `'https://api.example.com'` to `[network] destinations` in `./skate.toml`"
    );
    let output = run(dir.path(), &["src/fetch.sk8"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "configured\n");

    let alone = tempfile::tempdir().unwrap();
    std::fs::write(alone.path().join("fetch.sk8"), FETCH).unwrap();
    let output = run(alone.path(), &["fetch.sk8"]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(
        failure(&output),
        "`fetch.sk8` is in no project (there's no `skate.toml` in its folder or one above it), so it may connect nowhere: to let it send to `https://api.example.com`, put it in a project's source folder and add `'https://api.example.com'` to that project's `[network] destinations`; `skate init` starts a project, whose source folder is `src/`"
    );

    let unlisted = project("", &[("src/fetch.sk8", FETCH)]);
    let output = run(unlisted.path(), &["src/fetch.sk8"]);
    assert_eq!(
        failure(&output),
        "`https://api.example.com` isn't in `skate.toml`'s `[network] destinations`, so the program may not send to it: add `'https://api.example.com'` there"
    );
}

/// A file with no `skate.toml` above it runs on its own, with no grants.
#[test]
fn a_file_with_no_project_runs_on_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let file: PathBuf = dir.path().join("alone.sk8");
    std::fs::write(
        &file,
        "import @skate.io [print];\n\nexport constant main = (times: integer): void => {\n    print(`{times * 2}`);\n};\n",
    )
    .unwrap();
    let output = run(dir.path(), &["./alone.sk8", "21"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "42\n");
}

const BIG_WRITE: &str = "import @skate.io [File, FileDetails, FileError, WriteError, print];

// Writes more than the process may put in a file, with `mode`, and says
// how that went and what's left at the path.
constant write = (path: string, mode: 'create' | 'append'): void => {
    constant written = match (File.write(path, bytes.generateRandom(65536), mode)) {
        void => 'written',
        error: FileError => error.message,
        error: WriteError => 'failed',
    };
    constant left = match (File.inspect(path)) {
        found: FileDetails => (found.size > 0 && found.size < 65536) ? 'part of it' : `{found.size} bytes`,
        null => 'nothing',
        error: FileError => error.message,
    };
    print(`{mode}: {written}, leaving {left}`);
};

export constant main = (): void => {
    write('out/created.bin', 'create');
    write('out/appended.bin', 'append');
};
";

/// A `File.write` with `'create'` that fails part way removes the file
/// it made, so no part of one is left; one with `'append'` leaves what
/// it wrote, as a writer does. The write fails at the file size limit
/// (`ulimit -f 1`: 512 or 1024 bytes, by the shell), with the signal
/// that would stop the process ignored, so the write is told `EFBIG`
/// instead.
// describes: "@skate.io.sk8"
#[test]
fn a_failed_create_write_leaves_no_part_of_a_file() {
    let dir = project(
        "[files]\nwrite = ['out/']\n",
        &[("src/index.sk8", BIG_WRITE), ("out/.keep", "")],
    );
    let output = Command::new("sh")
        .args([
            "-c",
            "trap '' XFSZ; ulimit -f 1; exec \"$0\" src/index.sk8",
            env!("CARGO_BIN_EXE_skate-run"),
        ])
        .current_dir(dir.path())
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "create: failed, leaving nothing\nappend: failed, leaving part of it\n"
    );
}

const TEMPORARY: &str = "import @skate.io [File, print];

// Makes a temporary folder with a folder and a file in it, and says
// where it is.
export constant main = (): void => {
    constant folder = File.createTemporaryFolder('scratch') ?? panic('made');
    File.createFolder(`{folder}/inner`) ?? panic('made');
    File.write(`{folder}/inner/work.txt`, bytes('working'), 'create') ?? panic('written');
    print(folder);
};
";

/// A script's temporary folder is removed, with what's in it, when the
/// script is done; the folder it was made in stays, and is otherwise
/// as it was.
// describes: "@skate.io.sk8"
#[test]
fn a_scripts_temporary_folder_is_removed_when_it_ends() {
    let dir = project(
        "[files]\nwrite = ['scratch/']\n",
        &[("src/index.sk8", TEMPORARY), ("scratch/kept.txt", "kept")],
    );
    let output = run(dir.path(), &["src/index.sk8"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let made = stdout(&output);
    let made = made.trim_end();
    assert!(made.starts_with("scratch/skate-"), "{made}");
    assert_eq!(made.len(), "scratch/skate-".len() + 16, "{made}");
    assert!(!dir.path().join(made).exists());
    let left: Vec<String> = std::fs::read_dir(dir.path().join("scratch"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["kept.txt"]);
}
