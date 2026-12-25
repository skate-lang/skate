//! A path dependency is a library read in place from a folder beside
//! the project, never through the package cache: every `skate check` of
//! its dependent reads its code as it stands, and compares what that
//! code needs with the dependency's grant. The `skate package` side
//! (`add --path`, the lock) is tested in `skate-package`'s `cli.rs`,
//! the built program in `skate-run`'s and `skate-build`'s tests.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use skate_lock::{Lock, LockedPath};

/// An app at `<dir>/app` depending on the library `@local.shared` at
/// `<dir>/shared`, which exports `index.sk8` holding `shared`, and a lock
/// recording it.
struct Repository {
    dir: tempfile::TempDir,
}

impl Repository {
    fn new(shared: &str, app: &str) -> Repository {
        let repository = Repository {
            dir: tempfile::tempdir().unwrap(),
        };
        let skate = skate_config::read_current_minor();
        repository.write(
            "shared/skate.toml",
            &format!(
                "[project]\nskate = '{skate}'\nsource = '.'\n\n[package]\nname = '@local.shared'\nversion = '0.0.0'\nexports = ['index']\n"
            ),
        );
        repository.write("shared/index.sk8", shared);
        repository.write(
            "app/skate.toml",
            &format!(
                "[project]\nskate = '{skate}'\n\n[network]\ndestinations = ['https://api.example.com']\n\n[dependencies]\n'@local.shared' = {{ path = '../shared' }}\n"
            ),
        );
        repository.write("app/src/index.sk8", app);
        Lock {
            packages: vec![],
            paths: vec![LockedPath {
                name: "@local.shared".into(),
                path: "../shared".into(),
            }],
        }
        .write(&repository.app())
        .unwrap();
        repository
    }

    fn app(&self) -> PathBuf {
        self.dir.path().join("app")
    }

    fn write(&self, path: &str, text: &str) {
        let at = self.dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(path)).unwrap()
    }

    fn check(&self, args: &[&str]) -> Output {
        // An empty cache: a path dependency never goes through it.
        let home = self.dir.path().join("home");
        Command::new(env!("CARGO_BIN_EXE_skate-check"))
            .args(args)
            .arg(self.app())
            .env("SKATE_HOME", home)
            .env("NO_COLOR", "1")
            .env_remove("CI")
            .output()
            .unwrap()
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const DOUBLE: &str = "export constant double = (n: integer): integer => n * 2;\n";
const USES_DOUBLE: &str =
    "import @local.shared [double];\nexport constant main = (): integer => double(21);\n";
/// Makes its own HTTP client: `network`.
const CONNECTS: &str = "import @skate.http [HttpClient];\nexport constant double = (n: integer): integer => {\n    HttpClient.configure('https://api.example.com') ?? return 0;\n    return n * 2;\n};\n";

/// The library is read from its folder, as it stands: an edit there is
/// what the app's next check sees, with nothing fetched. The witness is
/// a change to the library's signature that breaks the app's call.
// describes: "tools/packages#path-dependencies"
#[test]
fn a_path_dependency_is_read_in_place() {
    let repository = Repository::new(DOUBLE, USES_DOUBLE);
    let output = repository.check(&[]);
    assert!(output.status.success(), "{}", stderr(&output));

    repository.write(
        "shared/index.sk8",
        "export constant double = (n: integer): string => `{n * 2}`;\n",
    );
    let output = repository.check(&[]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("src/index.sk8"),
        "{}",
        stderr(&output)
    );
}

/// The library's own errors stop the app, so they're reported by the
/// app's check too, named by where the file is so it can be opened.
#[test]
fn a_library_s_errors_are_reported_by_its_dependent() {
    let repository = Repository::new(
        "export constant double = (n: integer): integer => n * true;\n",
        USES_DOUBLE,
    );
    let output = repository.check(&[]);
    assert!(!output.status.success());
    let shown = stderr(&output);
    assert!(shown.contains("../shared/index.sk8:1:"), "{shown}");
}

/// Shared code that starts making its own HTTP client fails the app's
/// check, naming the library's line and the app's line to change, until
/// the app grants `network`. `--write` never grants it.
// describes: "guides/share-code-between-apps#when-shared-code-needs-network"
#[test]
fn a_new_capability_fails_the_dependent_s_check() {
    let repository = Repository::new(DOUBLE, USES_DOUBLE);
    assert!(repository.check(&[]).status.success());

    repository.write("shared/index.sk8", CONNECTS);
    let output = repository.check(&[]);
    assert!(!output.status.success());
    let shown = stderr(&output);
    assert!(
        shown.contains(
            "error[E0776]: `@local.shared` needs network, which this project doesn't allow it"
        ),
        "{shown}"
    );
    assert!(shown.contains("skate.toml:8:"), "{shown}");
    assert!(
        shown.contains("@local.shared: network through `HttpClient.configure`"),
        "{shown}"
    );
    assert!(shown.contains("../shared/index.sk8"), "{shown}");
    assert!(
        shown.contains(
            "allow it here: `'@local.shared' = { path = '../shared', allow = ['network'] }`"
        ),
        "{shown}"
    );

    let before = repository.read("app/skate.toml");
    let output = repository.check(&["--write"]);
    assert!(!output.status.success(), "{}", stderr(&output));
    assert_eq!(repository.read("app/skate.toml"), before);

    // The help's line, as written, is what passes.
    repository.write(
        "app/skate.toml",
        &before.replace(
            "'@local.shared' = { path = '../shared' }",
            "'@local.shared' = { path = '../shared', allow = ['network'] }",
        ),
    );
    let output = repository.check(&[]);
    assert!(output.status.success(), "{}", stderr(&output));
}

/// The dependency's key has to be the library's own name, and the
/// error shows both, with the line to copy.
#[test]
fn a_name_that_isn_t_the_library_s_is_refused() {
    let repository = Repository::new(DOUBLE, USES_DOUBLE);
    let toml = repository.read("app/skate.toml");
    repository.write(
        "app/skate.toml",
        &toml.replace("'@local.shared' =", "'@local.common' ="),
    );
    let output = repository.check(&[]);
    assert!(!output.status.success());
    let shown = stderr(&output);
    insta::assert_snapshot!(shown);
    assert!(shown.contains("error[E0773]"), "{shown}");
    assert!(
        shown.contains("copy the library's name: `'@local.shared' = { path = '../shared' }`"),
        "{shown}"
    );
    assert!(shown.contains("../shared/skate.toml:6:8"), "{shown}");
}

/// The library is compiled with the app, so both name the same Skate;
/// the error shows both lines. The nearest wrong answer is a library
/// that names none.
#[test]
fn a_library_for_another_skate_is_refused() {
    let repository = Repository::new(DOUBLE, USES_DOUBLE);
    let skate = skate_config::read_current_minor();
    let library = repository.read("shared/skate.toml");
    let other = format!("{}.{}", skate.major, skate.minor + 1);
    repository.write(
        "shared/skate.toml",
        &library.replace(&format!("skate = '{skate}'"), &format!("skate = '{other}'")),
    );
    let output = repository.check(&[]);
    assert!(!output.status.success());
    let shown = stderr(&output);
    assert!(
        shown.contains(&format!(
            "error[E0774]: `@local.shared` is written for Skate {other}, and this project for Skate {skate}"
        )),
        "{shown}"
    );
    assert!(shown.contains("skate.toml:2:"), "{shown}");
    assert!(shown.contains("../shared/skate.toml:2:"), "{shown}");
    assert!(shown.contains("a path dependency can't be read"), "{shown}");

    repository.write(
        "shared/skate.toml",
        &library.replace(&format!("skate = '{skate}'\n"), ""),
    );
    let shown = stderr(&repository.check(&[]));
    assert!(
        shown.contains(&format!(
            "error[E0774]: `@local.shared` is written for no Skate version, and this project for Skate {skate}"
        )),
        "{shown}"
    );
}

/// The folder has to hold a library: not be missing, not lack a
/// `skate.toml`, and not be an app.
#[test]
fn a_folder_that_isn_t_a_library_is_refused() {
    let repository = Repository::new(DOUBLE, USES_DOUBLE);
    let library = repository.read("shared/skate.toml");
    repository.write(
        "shared/skate.toml",
        &library[..library.find("[package]").unwrap()],
    );
    let shown = stderr(&repository.check(&[]));
    assert!(
        shown.contains(
            "error[E0775]: `../shared` is an app, not a library: its skate.toml has no `[package]`"
        ),
        "{shown}"
    );

    std::fs::remove_file(repository.dir.path().join("shared/skate.toml")).unwrap();
    let shown = stderr(&repository.check(&[]));
    assert!(
        shown.contains("error[E0775]: `../shared` holds no skate.toml"),
        "{shown}"
    );

    std::fs::remove_dir_all(repository.dir.path().join("shared")).unwrap();
    let shown = stderr(&repository.check(&[]));
    assert!(
        shown.contains("error[E0775]: there's no folder `../shared` for `@local.shared`"),
        "{shown}"
    );
}

/// The lock records the library by its folder: no lock, or one naming
/// another folder, is refused with the command that writes it.
#[test]
fn the_lock_records_the_library_s_folder() {
    let repository = Repository::new(DOUBLE, USES_DOUBLE);
    std::fs::remove_file(repository.app().join("skate.lock")).unwrap();
    let shown = stderr(&repository.check(&[]));
    assert!(
        shown.contains("skate.lock is missing: run `skate package fetch`"),
        "{shown}"
    );
    Lock {
        packages: vec![],
        paths: vec![LockedPath {
            name: "@local.shared".into(),
            path: "../elsewhere".into(),
        }],
    }
    .write(&repository.app())
    .unwrap();
    let shown = stderr(&repository.check(&[]));
    assert!(
        shown.contains(
            "skate.toml and skate.lock disagree about `@local.shared`: run `skate package fetch`"
        ),
        "{shown}"
    );
}

/// A library may sit inside its dependent's source folder, as the docs
/// tools' link library does: its files are its own project's, which
/// claims what's under its `source`, so the dependent's check doesn't
/// read them as its own (where the error here would be reported).
// describes: "tools/skate-toml#which-project"
#[test]
fn a_project_inside_another_is_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let skate = skate_config::read_current_minor();
    let write = |path: &str, text: &str| {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    };
    write(
        "tool/skate.toml",
        &format!("[project]\nskate = '{skate}'\nsource = '.'\n"),
    );
    write(
        "tool/index.sk8",
        "export constant main = (): integer => 0;\n",
    );
    write(
        "tool/inner/skate.toml",
        &format!("[project]\nskate = '{skate}'\nsource = '.'\n"),
    );
    write(
        "tool/inner/index.sk8",
        "export constant main = (): integer => true;\n",
    );
    let check = |path: &Path| {
        Command::new(env!("CARGO_BIN_EXE_skate-check"))
            .arg(path)
            .env("NO_COLOR", "1")
            .env_remove("CI")
            .output()
            .unwrap()
    };
    let output = check(&dir.path().join("tool/index.sk8"));
    assert!(output.status.success(), "{}", stderr(&output));
    // The inner project's own check does read it.
    let output = check(&dir.path().join("tool/inner"));
    assert!(!output.status.success());
}

/// Writes each `(path, text)` under `dir`.
fn write_all(dir: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
}

/// `skate check` with `args`, from `cwd`.
fn check_in(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .args(args)
        .current_dir(cwd)
        .env("NO_COLOR", "1")
        .env_remove("CI")
        .output()
        .unwrap()
}

/// A folder holding a `skate.toml` is another project, so the outer
/// project's check, of its folder, neither checks the inner one's files
/// nor, with `--write`, formats them; the inner project's own check
/// covers them. The witness is a file in each that isn't formatted.
// describes: "tools/skate-toml#which-project"
#[test]
fn a_nested_project_is_left_out_of_the_outer_check() {
    let dir = tempfile::tempdir().unwrap();
    let skate = skate_config::read_current_minor();
    let unformatted = "export constant main = (): integer =>    0;\n";
    write_all(
        dir.path(),
        &[
            (
                "tool/skate.toml",
                &format!("[project]\nskate = '{skate}'\nsource = '.'\n"),
            ),
            ("tool/index.sk8", unformatted),
            (
                "tool/links/skate.toml",
                &format!("[project]\nskate = '{skate}'\nsource = '.'\n"),
            ),
            ("tool/links/index.sk8", unformatted),
        ],
    );
    let output = check_in(&dir.path().join("tool"), &[]);
    let shown = stderr(&output);
    assert!(shown.contains("checked 1 file"), "{shown}");
    assert!(shown.contains("index.sk8"), "{shown}");
    assert!(!shown.contains("links"), "{shown}");
    let output = check_in(&dir.path().join("tool"), &["--write"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let read = |path: &str| std::fs::read_to_string(dir.path().join(path)).unwrap();
    assert_eq!(
        read("tool/index.sk8"),
        "export constant main = (): integer => 0;\n"
    );
    assert_eq!(read("tool/links/index.sk8"), unformatted);
    // The library's own check does cover it.
    let output = check_in(&dir.path().join("tool/links"), &[]);
    let shown = stderr(&output);
    assert!(shown.contains("checked 1 file"), "{shown}");
    assert!(shown.contains("F0001"), "{shown}");
}

/// A project claims only the files under its `source` folder: a
/// repository's root project of tools checks `tools/` alone, and a
/// folder beside it is checked as no project's, its files' syntax only.
/// The witness is a file outside `tools/` with a name error, which a
/// project would report and a syntax-only check can't.
// describes: "tools/skate-toml#which-project"
#[test]
fn a_root_project_checks_only_its_source_folder() {
    let dir = tempfile::tempdir().unwrap();
    let skate = skate_config::read_current_minor();
    write_all(
        dir.path(),
        &[
            (
                "skate.toml",
                &format!("[project]\nskate = '{skate}'\nsource = 'tools'\n"),
            ),
            (
                "tools/index.sk8",
                "export constant main = (): integer => 0;\n",
            ),
            (
                "corpus/case.sk8",
                "export constant main = (): integer => missing;\n",
            ),
        ],
    );
    let output = check_in(dir.path(), &[]);
    let shown = stderr(&output);
    assert!(output.status.success(), "{shown}");
    assert!(shown.contains("checked 1 file"), "{shown}");
    for path in ["corpus", "corpus/case.sk8"] {
        let output = check_in(dir.path(), &[path]);
        let shown = stderr(&output);
        assert!(output.status.success(), "{shown}");
        assert!(shown.contains("checked 1 file"), "{shown}");
        assert!(!shown.contains("missing"), "{shown}");
    }
    // Under `tools/`, the same file's name error is found.
    std::fs::rename(
        dir.path().join("corpus/case.sk8"),
        dir.path().join("tools/case.sk8"),
    )
    .unwrap();
    let output = check_in(dir.path(), &[]);
    let shown = stderr(&output);
    assert!(!output.status.success(), "{shown}");
    assert!(shown.contains("missing"), "{shown}");
}

/// A `skate.toml` at another project's source folder itself would leave
/// the outer project listing files the inner one claims, so the outer
/// project's check refuses it (E0777), pointing at its `source`, while
/// the inner project still checks. A `skate.toml` a folder further in
/// is fine, and a project whose `source` is its own folder (`'.'`) is
/// no other project's. (`skate init` refuses to write one there: its
/// tests are in `skate-init`.)
// describes: "tools/skate-toml#which-project"
#[test]
fn a_project_at_a_source_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let skate = skate_config::read_current_minor();
    let manifest = |source: &str| format!("[project]\nskate = '{skate}'\nsource = '{source}'\n");
    write_all(
        dir.path(),
        &[
            ("skate.toml", &manifest("tools")),
            ("tools/skate.toml", &manifest(".")),
            (
                "tools/index.sk8",
                "export constant main = (): integer => 0;\n",
            ),
        ],
    );
    let output = check_in(dir.path(), &[]);
    assert!(!output.status.success());
    assert_eq!(
        stderr(&output),
        "error[E0777]: the source folder `tools` holds a `skate.toml` of its own
  ╭▸ skate.toml:3:10
  │
3 │ source = 'tools'
  │          ━━━━━━━ `tools/skate.toml` makes it another project
  │
  ├ note: A project's source folder holds that project's `.sk8` files, so it can't be another project's folder too: both would claim every file in it.
  ╰ help: move `tools/skate.toml` and its project's files into a folder of their own inside `tools`, such as `tools/app/`, or set `source` to a folder that doesn't hold a `skate.toml`

For more detail on why, run `skate explain E0777`.
checked 1 file: 1 error
"
    );
    let output = check_in(&dir.path().join("tools"), &[]);
    assert!(output.status.success(), "{}", stderr(&output));
    // Moved a folder further in, as the help says, it's a project of
    // its own that the outer one leaves out.
    std::fs::create_dir(dir.path().join("tools/app")).unwrap();
    for file in ["skate.toml", "index.sk8"] {
        std::fs::rename(
            dir.path().join("tools").join(file),
            dir.path().join("tools/app").join(file),
        )
        .unwrap();
    }
    std::fs::write(
        dir.path().join("tools/outer.sk8"),
        "export constant main = (): integer => 0;\n",
    )
    .unwrap();
    let output = check_in(dir.path(), &[]);
    let shown = stderr(&output);
    assert!(output.status.success(), "{shown}");
    assert!(shown.contains("checked 1 file"), "{shown}");
}

/// The development server watches what a build holds: the library's
/// files it reaches too, since they're edited beside the app, and not a
/// library file nothing imports. (The watcher itself is
/// `skate-serve`'s `watch.rs`; this is the list it's given.)
// describes: "tools/serve"
#[test]
fn a_library_read_in_place_is_watched() {
    let repository = Repository::new(DOUBLE, USES_DOUBLE);
    repository.write("shared/unused.sk8", "export constant one = 1;\n");
    let project =
        skate_semantics::Project::from_config(&repository.app().join("skate.toml")).unwrap();
    let watched: Vec<String> = project
        .reachable_files()
        .unwrap()
        .iter()
        .map(|path| {
            path.strip_prefix(repository.app())
                .unwrap()
                .display()
                .to_string()
        })
        .collect();
    assert_eq!(watched, ["../shared/index.sk8", "src/index.sk8"]);
}

/// A program built from an app with a path dependency holds the
/// library's code, so `skate check app.sk8r` passes with nothing beside
/// it; it records the library with no hash, and what its code needs.
#[test]
fn a_built_program_with_a_path_dependency_checks() {
    let repository = Repository::new(CONNECTS, USES_DOUBLE);
    let toml = repository.read("app/skate.toml");
    repository.write(
        "app/skate.toml",
        &toml.replace(
            "{ path = '../shared' }",
            "{ path = '../shared', allow = ['network'] }",
        ),
    );
    let project =
        skate_semantics::Project::from_config(&repository.app().join("skate.toml")).unwrap();
    let (bundle, compiled) = skate_program::bundle(&project).unwrap();
    assert_eq!(
        compiled.packages,
        [skate_program::CompiledPackage {
            name: "@local.shared".into(),
            version: "0.0.0".into(),
            hash: String::new(),
            capabilities: vec!["network".into()],
        }]
    );
    let elsewhere = tempfile::tempdir().unwrap();
    let file = elsewhere.path().join("app.sk8r");
    std::fs::write(
        &file,
        bundle.to_bytes(skate_config::DEFAULT_BUILD_SIZE).unwrap(),
    )
    .unwrap();
    std::fs::remove_dir_all(repository.dir.path().join("shared")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .arg(&file)
        .env("NO_COLOR", "1")
        .env_remove("CI")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stderr(&output).contains("1 package"), "{}", stderr(&output));
}
