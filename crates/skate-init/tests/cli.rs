//! `skate init` as a program: what it says, what it prints for tools,
//! its exit codes, and that a refusal or a failed write leaves the
//! directory exactly as it was. That what it writes works is
//! `every_starter.rs`; each refusal's wording is the unit tests'.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn init(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_skate-init"))
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Everything under `dir`: each folder (`None`) and each file's bytes.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn walk(root: &Path, dir: &Path, found: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(root).unwrap().to_path_buf();
            if path.is_dir() {
                found.insert(name, None);
                walk(root, &path, found);
            } else {
                found.insert(name, Some(std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(dir, dir, &mut found);
    found
}

#[test]
fn says_what_it_wrote_and_what_to_run_next() {
    let cwd = tempfile::tempdir().unwrap();
    let output = init(cwd.path(), &["guestbook"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output), "");
    assert_eq!(
        stderr(&output),
        format!(
            "created a web app in guestbook, on Skate {}
  skate.toml
  README.md
  .gitignore
  src/index.sk8
  src/index.test.sk8
  assets/site.css

next:
  cd guestbook
  skate serve --profile development    # http://127.0.0.1:8080
  skate test
",
            skate_config::read_current_minor()
        )
    );
}

/// Inside another project's source folder, the note says the new one is
/// separate, naming the project around it as the reader would reach it,
/// from inside it and from outside it.
// describes: "tools/init"
#[test]
fn says_a_project_inside_another_is_separate() {
    let cwd = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(cwd.path().join("site/tools/docs")).unwrap();
    std::fs::write(
        cwd.path().join("site/skate.toml"),
        format!(
            "[project]\nskate = '{}'\nsource = 'tools'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let output = init(
        &cwd.path().join("site/tools/docs"),
        &["links", "--kind", "library", "--name", "@acme.links"],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        format!(
            "created the library @acme.links in links, on Skate {}
  skate.toml
  README.md
  .gitignore
  src/index.sk8
  src/index.test.sk8

note: links is a project of its own, apart from the project in ../.., whose files leave it out
  to use the library there, add it under `[dependencies]` in ../../skate.toml, read from its folder as a path dependency:
    '@acme.links' = {{ path = 'tools/docs/links' }}

next:
  cd links
  skate test
  skate check
",
            skate_config::read_current_minor()
        )
    );
    let output = init(cwd.path(), &["site/tools/blog"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        format!(
            "created a web app in site/tools/blog, on Skate {}
  skate.toml
  README.md
  .gitignore
  src/index.sk8
  src/index.test.sk8
  assets/site.css

note: site/tools/blog is a project of its own, apart from the project in site, whose files leave it out

next:
  cd site/tools/blog
  skate serve --profile development    # http://127.0.0.1:8080
  skate test
",
            skate_config::read_current_minor()
        )
    );
}

/// Another project's source folder itself is refused, as the reader
/// sees it, and nothing is written there.
// describes: "tools/init"
#[test]
fn refuses_another_projects_source_folder() {
    let cwd = tempfile::tempdir().unwrap();
    std::fs::create_dir(cwd.path().join("tools")).unwrap();
    std::fs::write(
        cwd.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\nsource = 'tools'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let output = init(cwd.path(), &["tools"]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        "error[E0777]: `tools` is the source folder of the project in this directory
  │
  ├ note: A project's source folder holds that project's `.sk8` files, so it can't be another project's folder too: both would claim every file in it.
  ╰ help: start the new project in a folder inside it, `skate init tools/app`, or beside it, `skate init tools-2`

For more detail on why, run `skate explain E0777`.
"
    );
    assert_eq!(
        std::fs::read_dir(cwd.path().join("tools")).unwrap().count(),
        0
    );
}

/// In the current directory there's no `cd`, and a README and a
/// `.gitignore` already there are left, the lines the `.gitignore`
/// lacks listed to add.
#[test]
fn says_what_it_left_as_it_was() {
    let cwd = tempfile::tempdir().unwrap();
    std::fs::write(cwd.path().join("README.md"), "# Billing\n").unwrap();
    std::fs::write(cwd.path().join(".gitignore"), "*.sk8r\n").unwrap();
    let output = init(
        cwd.path(),
        &[".", "--kind", "library", "--name", "@acme.billing"],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        format!(
            "created the library @acme.billing in this directory, on Skate {}
  skate.toml
  src/index.sk8
  src/index.test.sk8
left README.md as it is
left .gitignore as it is; add these lines so `skate build`'s output isn't committed:
  *.sk8listing
  *.sk8intermediate

next:
  skate test
  skate check
",
            skate_config::read_current_minor()
        )
    );
    assert_eq!(
        std::fs::read_to_string(cwd.path().join("README.md")).unwrap(),
        "# Billing\n"
    );
    assert_eq!(
        std::fs::read_to_string(cwd.path().join(".gitignore")).unwrap(),
        "*.sk8r\n"
    );
}

#[test]
fn quiet_prints_nothing() {
    let cwd = tempfile::tempdir().unwrap();
    let output = init(cwd.path(), &["--quiet", "guestbook"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stderr(&output), "");
    assert_eq!(stdout(&output), "");
    assert!(cwd.path().join("guestbook/src/index.sk8").is_file());
}

/// A mistake in the command line is plain text and exit 2, as clap's
/// own are, and writes nothing.
#[test]
fn usage_errors_write_nothing() {
    let cases: [(&[&str], &str); 4] = [
        (
            &[],
            "error: `skate init` needs the directory to start the project in
  `skate init .` starts it in this directory; `skate init guestbook` creates `guestbook`.
",
        ),
        (
            &["--kind", "library", "--name", "@acme.billing"],
            "error: `skate init` needs the directory to start the project in
  `skate init . --kind library --name @acme.billing` starts it in this directory; `skate init guestbook --kind library --name @acme.billing` creates `guestbook`.
",
        ),
        (
            &["ledger", "--kind", "library"],
            "error: `--kind library` needs the library's name, as `--name @scope.name`
  Add it, with your own scope in place of `acme`: `skate init ledger --kind library --name @acme.ledger`.
",
        ),
        (
            &["shop", "--name", "@acme.shop"],
            "error: `--name` names a library, and a web app has no name
  Leave it out to start a web app (`skate init shop`), or start a library: `skate init shop --kind library --name @acme.shop`.
",
        ),
    ];
    for (args, said) in cases {
        let cwd = tempfile::tempdir().unwrap();
        let output = init(cwd.path(), args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(stderr(&output), said, "{args:?}");
        assert!(tree(cwd.path()).is_empty(), "{args:?}");
    }
}

/// One directory per refusal, each made before `skate init` runs: the
/// arguments, and the code it's refused with.
fn refusals(cwd: &Path) -> Vec<(Vec<&'static str>, &'static str)> {
    let at = |path: &str| cwd.join(path);
    std::fs::create_dir_all(at("guestbook/src")).unwrap();
    std::fs::write(at("guestbook/skate.toml"), "[project]\nskate = '0.1'\n").unwrap();
    std::fs::write(at("guestbook/src/index.sk8"), "// mine\n").unwrap();
    std::fs::create_dir_all(at("blog/src")).unwrap();
    std::fs::write(at("blog/README.md"), "# Blog\n").unwrap();
    std::fs::write(at("blog/src/index.test.sk8"), "// mine\n").unwrap();
    std::fs::write(at("notes.txt"), "notes\n").unwrap();
    vec![
        (vec!["guestbook"], "E0730"),
        (vec!["blog"], "E0731"),
        (vec!["notes.txt"], "E0733"),
        (vec!["notes.txt/app"], "E0733"),
        (vec!["guestbook/src"], "E0777"),
        (
            vec!["billing", "--kind", "library", "--name", "Billing"],
            "E0734",
        ),
    ]
}

/// Every check is made before the first write, so a refusal leaves
/// every file and folder exactly as it was, and says where to read more.
#[test]
fn a_refusal_changes_nothing() {
    let cwd = tempfile::tempdir().unwrap();
    for (args, code) in refusals(cwd.path()) {
        let before = tree(cwd.path());
        let output = init(cwd.path(), &args);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{args:?}: {}",
            stderr(&output)
        );
        assert_eq!(tree(cwd.path()), before, "{args:?}");
        let said = stderr(&output);
        assert!(said.starts_with(&format!("error[{code}]: ")), "{said}");
        assert!(
            said.ends_with(&format!(
                "For more detail on why, run `skate explain {code}`.\n"
            )),
            "{said}"
        );
        assert_eq!(stdout(&output), "");
    }
}

/// For tools, a refusal is the shared document with the diagnostic and
/// no `project`.
#[test]
fn a_refusal_as_json() {
    let cwd = tempfile::tempdir().unwrap();
    for (mut args, code) in refusals(cwd.path()) {
        args.extend(["--format", "json"]);
        let before = tree(cwd.path());
        let output = init(cwd.path(), &args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert_eq!(tree(cwd.path()), before, "{args:?}");
        assert_eq!(stderr(&output), "", "{args:?}");
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(json["schemaVersion"], 1);
        let diagnostics = json["diagnostics"].as_array().unwrap();
        assert_eq!(diagnostics.len(), 1, "{json}");
        assert_eq!(diagnostics[0]["code"], code);
        assert_eq!(diagnostics[0]["level"], "error");
        assert!(json.get("project").is_none(), "{json}");
    }
}

#[test]
fn a_project_as_json() {
    let cwd = tempfile::tempdir().unwrap();
    let output = init(cwd.path(), &["--format", "json", "work/guestbook"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stderr(&output), "");
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "schemaVersion": 1,
            "diagnostics": [],
            "project": {
                "directory": "work/guestbook",
                "kind": "web",
                "skate": skate_config::read_current_minor().to_string(),
                "files": [
                    "skate.toml",
                    "README.md",
                    ".gitignore",
                    "src/index.sk8",
                    "src/index.test.sk8",
                    "assets/site.css",
                ],
                "left": [],
            },
        })
    );

    let billing = cwd.path().join("billing");
    std::fs::create_dir(&billing).unwrap();
    std::fs::write(billing.join(".gitignore"), "target/\n").unwrap();
    let output = init(
        &billing,
        &[
            ".",
            "--kind",
            "library",
            "--name",
            "@acme.ledger",
            "--format",
            "json",
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        json["project"],
        serde_json::json!({
            "directory": ".",
            "kind": "library",
            "name": "@acme.ledger",
            "skate": skate_config::read_current_minor().to_string(),
            "files": ["skate.toml", "README.md", "src/index.sk8", "src/index.test.sk8"],
            "left": [".gitignore"],
        })
    );
    // The name given is written, not the starter's placeholder.
    let toml = std::fs::read_to_string(billing.join("skate.toml")).unwrap();
    assert!(toml.contains("\nname = '@acme.ledger'\n"), "{toml}");
}

/// A write that fails part of the way removes what this run wrote and
/// the folders it made, so the directory is as it was. Here `assets` is
/// a folder `skate init` can't write in, so `src/` and five files are
/// written before the stylesheet fails.
#[cfg(unix)]
#[test]
fn a_failed_write_leaves_nothing_behind() {
    use std::os::unix::fs::PermissionsExt;
    let cwd = tempfile::tempdir().unwrap();
    let assets = cwd.path().join("guestbook/assets");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::set_permissions(&assets, std::fs::Permissions::from_mode(0o555)).unwrap();
    let before = tree(cwd.path());
    let output = init(cwd.path(), &["guestbook"]);
    std::fs::set_permissions(&assets, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(
        stderr(&output),
        "error: couldn't write guestbook/assets/site.css: Permission denied (os error 13); nothing was left behind\n"
    );
    assert_eq!(tree(cwd.path()), before);
}

/// `skate help init` is the dispatcher asking for this.
#[test]
fn help_names_both_kinds() {
    let cwd = tempfile::tempdir().unwrap();
    let output = init(cwd.path(), &["--help"]);
    assert!(output.status.success());
    let help = stdout(&output);
    assert!(
        help.contains("Start a project: a web app, or a library other projects add"),
        "{help}"
    );
    assert!(help.contains("--kind <KIND>"), "{help}");
    assert!(help.contains("--name <@SCOPE.NAME>"), "{help}");
}
