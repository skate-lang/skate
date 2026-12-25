//! Runs the `skate-check` binary on the shared corpus and on temporary
//! files.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn locate_corpus(part: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus")
        .join(part)
}

fn check(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .args(args)
        .env_remove("CI")
        .env("NO_COLOR", "1")
        .output()
        .unwrap()
}

fn read_stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn valid_corpus_passes() {
    let output = check(&[locate_corpus("ok").as_os_str()]);
    assert!(output.status.success(), "{}", read_stderr(&output));
    assert!(read_stderr(&output).contains("no problems found"));
}

#[test]
fn quiet_prints_nothing_on_success() {
    let output = check(&["--quiet".as_ref(), locate_corpus("ok").as_os_str()]);
    assert!(output.status.success());
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
}

#[test]
fn an_error_says_where_to_read_more() {
    let file = locate_corpus("err/missing_semicolon.sk8");
    let text = read_stderr(&check(&[file.as_os_str()]));
    assert!(
        text.contains("For more detail on why, run `skate explain E0101`."),
        "{text}"
    );
}

#[test]
fn a_clean_file_has_nothing_to_read_more_about() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("clean.sk8");
    std::fs::write(&file, "constant x = 1;\n").unwrap();
    let output = check(&[file.as_os_str()]);
    assert!(
        !read_stderr(&output).contains("skate explain"),
        "{}",
        read_stderr(&output)
    );
}

#[test]
fn errors_fail_with_diagnostics() {
    let file = locate_corpus("err/missing_semicolon.sk8");
    let output = check(&[file.as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    let text = read_stderr(&output);
    assert!(text.contains("error[E0101]: missing `;`"), "{text}");
    assert!(text.contains("checked 1 file: 3 errors"), "{text}");
}

#[test]
fn quiet_failure_prints_only_diagnostics() {
    let file = locate_corpus("err/missing_semicolon.sk8");
    let output = check(&["-q".as_ref(), file.as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    let text = read_stderr(&output);
    assert!(text.contains("error[E0101]"));
    assert!(!text.contains("checked"), "no summary with --quiet: {text}");
}

#[test]
fn every_broken_corpus_file_has_errors() {
    for entry in std::fs::read_dir(locate_corpus("err")).unwrap() {
        let path = entry.unwrap().path();
        let output = check(&["-q".as_ref(), path.as_os_str()]);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{} should fail",
            path.display()
        );
    }
}

#[test]
fn json_output_is_one_document() {
    let file = locate_corpus("err/missing_semicolon.sk8");
    let output = check(&["--format=json".as_ref(), file.as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["schemaVersion"], 1);
    let first = &json["diagnostics"][0];
    assert_eq!(first["code"], "E0101");
    assert_eq!(first["help"][0]["applicability"], "mechanical");
    assert!(output.stderr.is_empty(), "JSON mode keeps stderr clean");
}

#[test]
fn json_output_on_success_is_an_empty_list() {
    let output = check(&["--format=json".as_ref(), locate_corpus("ok").as_os_str()]);
    assert!(output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["diagnostics"].as_array().unwrap().len(), 0);
}

#[test]
fn directories_are_searched_for_sk8_files_only() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src/lib")).unwrap();
    std::fs::create_dir_all(dir.path().join(".hidden")).unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), "constant a = 1;\n").unwrap();
    std::fs::write(dir.path().join("src/lib/bad.sk8"), "constant b = \n").unwrap();
    std::fs::write(dir.path().join("src/notes.txt"), "constant = ;").unwrap();
    std::fs::write(dir.path().join(".hidden/skip.sk8"), "constant = ;").unwrap();
    let output = check(&[dir.path().as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    let text = read_stderr(&output);
    assert!(text.contains("checked 2 files: 1 error"), "{text}");
    assert!(text.contains("bad.sk8"), "{text}");
}

#[test]
fn missing_path_is_reported() {
    let output = check(&["does/not/exist".as_ref()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(read_stderr(&output).contains("couldn't read does/not/exist"));
}

#[test]
fn projects_get_names_checked() {
    // The semantic corpus is for validation: its cases aren't written to
    // be lint-clean.
    let output = check(&[
        "--no-lint".as_ref(),
        locate_corpus("semantic/ok/app").as_os_str(),
    ]);
    assert!(output.status.success(), "{}", read_stderr(&output));
    let text = read_stderr(&output);
    assert!(
        text.contains("checked 3 files: no problems found"),
        "{text}"
    );
    assert!(!text.contains("syntax only"), "{text}");
}

/// A project the checker reports an error in fails, naming it, and one
/// with only a notice passes. Which codes each project in the semantic
/// corpus reports is `skate-semantics`'s `err_projects_report_their_mistakes`,
/// against the codes its `skate.toml` declares; this is the command's
/// part, its exit code.
#[test]
fn a_project_with_errors_fails_and_one_with_a_notice_passes() {
    let output = check(&[
        "-q".as_ref(),
        locate_corpus("semantic/err/cycles").as_os_str(),
    ]);
    assert_eq!(output.status.code(), Some(1), "{}", read_stderr(&output));
    assert!(
        read_stderr(&output).contains("error[E0209]"),
        "{}",
        read_stderr(&output)
    );

    let output = check(&[locate_corpus("semantic/err/unreachable").as_os_str()]);
    assert_eq!(output.status.code(), Some(0), "{}", read_stderr(&output));
    assert!(
        read_stderr(&output).contains("checked 2 files: 1 notice"),
        "{}",
        read_stderr(&output)
    );
}

#[test]
fn a_single_file_in_a_project_is_checked_with_its_project() {
    let file = locate_corpus("semantic/err/unknown_names/src/index.sk8");
    let output = check(&[file.as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    let text = read_stderr(&output);
    assert!(text.contains("unknown name `undeclared`"), "{text}");
    assert!(text.contains("checked 1 file"), "{text}");
}

#[test]
fn files_outside_projects_get_a_syntax_check() {
    let output = check(&[locate_corpus("ok").as_os_str()]);
    assert!(read_stderr(&output).contains("syntax only"));
}

/// `--emit` moved to `skate build`, which names functions by file and
/// name as this did; the old flag says where it went.
#[test]
fn emit_points_to_build() {
    let project = locate_corpus("semantic/ok/loops");
    let output = check(&["--emit".as_ref(), "ir".as_ref(), project.as_os_str()]);
    assert!(!output.status.success());
    assert_eq!(
        read_stderr(&output),
        "error: `--emit` has moved to `skate build`, which writes it to a file: run `skate build --emit intermediate` (add `-o -` to print it)\n"
    );
}

/// A `.sk8r` is checked as `skate serve` would check it before running
/// it, and the summary says what it is. One that isn't a program, or is
/// in a form this Skate can't read, fails with why.
#[test]
fn a_compiled_file_is_checked_as_serve_would() {
    let dir = tempfile::tempdir().unwrap();
    let project =
        skate_semantics::Project::from_config(&locate_corpus("semantic/ok/app").join("skate.toml"))
            .unwrap();
    let mut bytes = skate_program::bundle(&project)
        .unwrap()
        .0
        .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
        .unwrap();
    let file = dir.path().join("app.sk8r");
    std::fs::write(&file, &bytes).unwrap();
    let output = check(&[file.as_os_str()]);
    assert!(output.status.success(), "{}", read_stderr(&output));
    assert_eq!(
        read_stderr(&output),
        format!(
            "{}: built by Skate {}, serves `app`, 2 files, 15 functions: no problems found\n",
            file.display(),
            env!("CARGO_PKG_VERSION"),
        )
    );
    // The report, then the settings it carries, word for word, on
    // standard output.
    let shown = String::from_utf8(output.stdout).unwrap();
    let settings =
        std::fs::read_to_string(locate_corpus("semantic/ok/app").join("skate.toml")).unwrap();
    assert!(
        shown.ends_with(&format!(
            "\nThe `skate.toml` built into app.sk8r, which it runs under:\n\n{settings}"
        )),
        "{shown}"
    );

    bytes[4] ^= 0xff;
    std::fs::write(&file, &bytes).unwrap();
    let output = check(&[file.as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        read_stderr(&output).contains(&format!(
            "this was built by another build of Skate {}, in a form that this one ({}) can't read; run `skate build` again with this one",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_VERSION")
        )),
        "{}",
        read_stderr(&output)
    );
    std::fs::write(&file, b"<html>").unwrap();
    let output = check(&[file.as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        read_stderr(&output).contains("this isn't a built Skate program"),
        "{}",
        read_stderr(&output)
    );
}

/// `skate check app.sk8r` reads a file as `skate serve` does: as much as
/// its header records (`[project] buildSize`), so a program built larger
/// than the 256 MB default is checked, while a header that understates
/// what the file unpacks to is refused as damaged. The padding is a
/// single embedded file of zeros, a byte past the default once built.
// describes: "tools/check#built", "tools/skate-toml/project#buildSize"
#[test]
fn a_compiled_file_is_read_as_far_as_its_header_records() {
    let dir = tempfile::tempdir().unwrap();
    let project =
        skate_semantics::Project::from_config(&locate_corpus("semantic/ok/app").join("skate.toml"))
            .unwrap();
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
    let bytes = bundle.to_bytes(512 << 20).unwrap();
    let file = dir.path().join("app.sk8r");
    std::fs::write(&file, &bytes).unwrap();

    let output = check(&[file.as_os_str()]);
    assert!(output.status.success(), "{}", read_stderr(&output));
    assert!(
        read_stderr(&output).contains(": no problems found"),
        "{}",
        read_stderr(&output)
    );

    // The same file with its header claiming 1 MB: the header is
    // `SK8R`, the format (8 bytes), the version's length (2) and the
    // version, then the recorded size (8, little-endian).
    let version = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
    let at = 14 + version;
    let mut lying = bytes.clone();
    lying[at..at + 8].copy_from_slice(&(1u64 << 20).to_le_bytes());
    let file = dir.path().join("lying.sk8r");
    std::fs::write(&file, &lying).unwrap();
    let output = check(&[file.as_os_str()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        read_stderr(&output).contains("(it unpacks to more than the 1MB its header records)"),
        "{}",
        read_stderr(&output)
    );
}

/// `--build-size` is gone: `skate check` reads a `.sk8r` as far as its
/// header records, so there's nothing to raise.
#[test]
fn check_has_no_build_size_flag() {
    let output = check(&["--build-size".as_ref(), "1GB".as_ref(), "app.sk8r".as_ref()]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        read_stderr(&output).contains("--build-size"),
        "{}",
        read_stderr(&output)
    );
}

/// With `--format json`, a `.sk8r` gets the same document as any run,
/// its diagnostics empty and a `program` object beside them saying what
/// the file is; one that can't be read still gets a document, with no
/// `program`, and fails.
#[test]
fn a_compiled_file_is_described_as_json() {
    let dir = tempfile::tempdir().unwrap();
    let project =
        skate_semantics::Project::from_config(&locate_corpus("semantic/ok/app").join("skate.toml"))
            .unwrap();
    let file = dir.path().join("app.sk8r");
    std::fs::write(
        &file,
        skate_program::bundle(&project)
            .unwrap()
            .0
            .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
            .unwrap(),
    )
    .unwrap();
    let json = std::ffi::OsStr::new("--format=json");
    let output = check(&[file.as_os_str(), json]);
    assert!(output.status.success(), "{}", read_stderr(&output));
    let document: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(document["schemaVersion"], 1);
    assert_eq!(document["diagnostics"], serde_json::json!([]));
    assert_eq!(document["program"]["file"], file.display().to_string());
    assert_eq!(
        document["program"]["summary"],
        format!(
            "built by Skate {}, serves `app`, 2 files, 15 functions",
            env!("CARGO_PKG_VERSION")
        )
    );
    assert_eq!(
        document["program"]["skateToml"],
        std::fs::read_to_string(locate_corpus("semantic/ok/app").join("skate.toml")).unwrap()
    );
    assert_eq!(
        read_stderr(&output),
        "",
        "JSON goes to standard output only"
    );

    std::fs::write(&file, b"<html>").unwrap();
    let output = check(&[file.as_os_str(), json]);
    assert_eq!(output.status.code(), Some(1));
    let document: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(document["diagnostics"], serde_json::json!([]));
    assert!(document.get("program").is_none(), "{document}");
}

/// What a built program may do, from the `skate.toml` built into it: the
/// files every profile may open, where it may connect, and each profile
/// with what it adds, the default first. Both forms, written out by
/// hand; development's scratch folder is development's alone, so it's
/// in that profile's lines and not in the shared list.
#[test]
fn a_compiled_file_reports_what_it_may_open_and_reach() {
    let dir = write_project(
        "[files]\nread = ['templates/']\nwrite = ['guestbook.sqlite']\n\n[network]\ndestinations = ['https://api.stripe.com']\n\n[profiles.production.daemon]\npidFile = '/run/guestbook/guestbook.pid'\nlogFile = 'guestbook.log'\nrotateLog = '6h'\nkeepLogs = 28\n\n[profiles.development.files]\nwrite = ['scratch/']\n\n[profiles.development.network]\ndestinations = ['http://localhost:4010']\n\n[profiles.development.websockets]\nmaximum = 50\nping = '10s'\n",
        "import @skate.http [Application, Request, Response];\n\nexport constant app = Application.create(onRequest = respond, context = {});\n\nconstant respond = (request: Request, response: Response, context: {}): Response =>\n    response.setText('hi');\n",
    );
    let built = Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", read_stderr(&built));
    let project = skate_semantics::Project::from_config(&dir.path().join("skate.toml")).unwrap();
    let file = dir.path().join("app.sk8r");
    std::fs::write(
        &file,
        skate_program::bundle(&project)
            .unwrap()
            .0
            .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
            .unwrap(),
    )
    .unwrap();

    let output = check(&[file.as_os_str()]);
    assert!(output.status.success(), "{}", read_stderr(&output));
    let text = String::from_utf8(output.stdout).unwrap();
    let report = text.split("\nThe `skate.toml`").next().unwrap();
    assert_eq!(
        report,
        format!(
            "
Built by       Skate {version}. It runs on any Skate {minor}.
Runs           src/index.sk8, serving its `app`
Source         src/index.sk8

Files          read    templates/
               write   guestbook.sqlite
               Relative paths start at the working directory.
Connects to    https://api.stripe.com
Runs programs  none: it has no `[commands] run`

Packages       none
Embedded       nothing

Profiles       production (the default)
                 listens on          127.0.0.1:8080
                 working directory   the folder holding app.sk8r
                 limits              30s, 128MB memory, 256MB shared, 8MB body
                 websockets          up to 1024, 64KB a message, 16KB state, 256KB buffer, ping after 30s
                 pid file            /run/guestbook/guestbook.pid
                 log file (-d)       guestbook.log
                 log rotation        every 6h (UTC), keeping 28
                 log                 info and up
               development
                 listens on          127.0.0.1:8080
                 working directory   the folder holding app.sk8r
                 limits              30s, 128MB memory, 256MB shared, 8MB body
                 websockets          up to 50, 64KB a message, 16KB state, 256KB buffer, ping after 10s
                 log                 debug and up, every request
                 also writes         scratch/
                 also connects to    http://localhost:4010
",
            version = env!("CARGO_PKG_VERSION"),
            minor = skate_config::read_current_minor()
        )
    );

    let output = check(&[file.as_os_str(), "--format=json".as_ref()]);
    let document: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let program = &document["program"];
    assert_eq!(
        program["files"],
        serde_json::json!({ "read": ["templates/"], "write": ["guestbook.sqlite"] })
    );
    assert_eq!(
        program["destinations"],
        serde_json::json!(["https://api.stripe.com"])
    );
    assert_eq!(program["runs"]["servesApp"], true);
    assert_eq!(program["profiles"][0]["name"], "production");
    assert_eq!(program["profiles"][0]["default"], true);
    assert_eq!(
        program["profiles"][1]["files"]["write"],
        serde_json::json!(["guestbook.sqlite", "scratch/"])
    );
    assert_eq!(
        program["profiles"][0]["pidFile"],
        "/run/guestbook/guestbook.pid"
    );
    assert_eq!(program["profiles"][0]["logFile"], "guestbook.log");
    assert_eq!(program["profiles"][0]["rotateLog"], "6h");
    assert_eq!(program["profiles"][0]["keepLogs"], 28);
    assert_eq!(program["profiles"][1]["rotateLog"], serde_json::Value::Null);
    assert_eq!(program["profiles"][1]["pidFile"], serde_json::Value::Null);
    assert_eq!(program["profiles"][1]["timeLimit"], "30s");
    assert_eq!(program["profiles"][1]["sharedLimit"], "256MB");
    assert_eq!(
        program["profiles"][1]["websockets"],
        serde_json::json!({ "maximum": 50, "message": "64KB", "state": "16KB", "buffer": "256KB", "ping": "10s" })
    );
    assert_eq!(program["profiles"][0]["websockets"]["maximum"], 1024);
}

/// The files an `embedFiles` pattern matched are listed file by file
/// among a built program's embedded files, by path, from the program
/// alone: the folder is gone when it's checked. Hashes from
/// `shasum -a 256`.
#[test]
fn a_compiled_file_lists_the_files_a_pattern_embedded() {
    let dir = write_project(
        "",
        "import @skate.embed [embedFiles];\n\nconstant pages = embedFiles('pages/**/*.txt');\n\nexport constant main = (): integer => pages.length;\n",
    );
    std::fs::create_dir_all(dir.path().join("pages/a")).unwrap();
    std::fs::write(dir.path().join("pages/b.txt"), "bb\n").unwrap();
    std::fs::write(dir.path().join("pages/a/one.txt"), "1\n").unwrap();
    let project = skate_semantics::Project::from_config(&dir.path().join("skate.toml")).unwrap();
    let file = dir.path().join("app.sk8r");
    std::fs::write(
        &file,
        skate_program::bundle(&project)
            .unwrap()
            .0
            .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
            .unwrap(),
    )
    .unwrap();
    std::fs::remove_dir_all(dir.path().join("pages")).unwrap();

    let output = check(&[file.as_os_str()]);
    assert!(output.status.success(), "{}", read_stderr(&output));
    let text = String::from_utf8(output.stdout).unwrap();
    let embedded: Vec<&str> = text
        .lines()
        .skip_while(|line| !line.starts_with("Embedded"))
        .take_while(|line| !line.is_empty())
        .collect();
    assert_eq!(
        embedded,
        [
            "Embedded       pages/a/one.txt   2 bytes   sha256 4355a46b19d348dc…",
            "               pages/b.txt   3 bytes   sha256 a81c31ac62620b92…",
        ],
        "{text}"
    );
}

/// The documentation site, `docs/skate.toml`, builds into one `.sk8r`
/// that `skate check` passes: it serves `app`, opens no file, since
/// every version's pages are embedded, and embeds only the version
/// folders (each released one's Skate grammar among them), its
/// stylesheet and Prism, and the live Skate grammar from
/// `editors/prism`, never `docs/books/`. Its own tests are
/// `skate-test`'s `the_docs_site_passes`.
#[test]
fn the_docs_site_builds_and_checks() {
    let config = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/skate.toml");
    let project = skate_semantics::Project::from_config(&config).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("docs.sk8r");
    std::fs::write(
        &file,
        skate_program::bundle(&project)
            .unwrap()
            .0
            .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
            .unwrap(),
    )
    .unwrap();

    let output = check(&[file.as_os_str()]);
    assert!(output.status.success(), "{}", read_stderr(&output));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains("Runs           site/index.sk8, serving its `app`"),
        "{text}"
    );
    assert!(text.contains("Files          read    nothing"), "{text}");
    let embedded: Vec<&str> = text
        .lines()
        .skip_while(|line| !line.starts_with("Embedded"))
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_whitespace().rev().nth(4))
        .collect();
    for path in [
        "0.3/contents.toml",
        "0.3/index.md",
        "0.3/std/http/status.md",
        "site/site.css",
        "site/prism.js",
        // 0.3's grammar, frozen in its folder.
        "0.3/prism-skate.js",
        // The live grammar, by its path in `editors/prism`, the
        // package's folder.
        "prism-skate.js",
    ] {
        assert!(embedded.contains(&path), "{path} isn't embedded:\n{text}");
    }
    // A version's folder is named `<major>.<minor>`.
    let folders = |path: &&str| {
        let (folder, _) = path.split_once('/').unwrap_or_default();
        *path == "prism-skate.js" || folder == "site" || folder.contains('.')
    };
    assert!(embedded.iter().all(folders), "{embedded:?}");
}

/// `skate check` checks every file in the project, imported or not, so
/// a type error in a file nothing imports is reported while editing;
/// the same project still builds, and the `.sk8r` lists only the files
/// the entrypoint reaches (`skate-build`'s
/// `only_the_files_the_entrypoint_reaches_are_built` runs the build).
#[test]
fn a_file_nothing_imports_is_checked_but_not_built() {
    let dir = write_project(
        "",
        "import @skate.http [Application];\nimport lib.used [greeting];\n\nexport constant app = Application.create(\n    context = {},\n    onRequest = (request, response, context) => response.setText(greeting),\n);\n",
    );
    std::fs::create_dir(dir.path().join("src/lib")).unwrap();
    std::fs::write(
        dir.path().join("src/lib/used.sk8"),
        "export constant greeting = 'hello';\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("src/unused.sk8"),
        "export constant count: integer = 'three';\n",
    )
    .unwrap();
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    assert_eq!(output.status.code(), Some(1), "{}", read_stderr(&output));
    let text = read_stderr(&output);
    assert!(text.contains("error[E0304]"), "{text}");
    assert!(text.contains("src/unused.sk8:1:"), "{text}");

    let project = skate_semantics::Project::from_config(&dir.path().join("skate.toml")).unwrap();
    let file = dir.path().join("app.sk8r");
    std::fs::write(
        &file,
        skate_program::bundle(&project)
            .unwrap()
            .0
            .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
            .unwrap(),
    )
    .unwrap();
    let output = check(&[file.as_os_str()]);
    assert!(output.status.success(), "{}", read_stderr(&output));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains("\nSource         src/index.sk8\n               src/lib/used.sk8\n\n"),
        "{text}"
    );
    let output = check(&[file.as_os_str(), "--format=json".as_ref()]);
    let document: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        document["program"]["sources"],
        serde_json::json!(["src/index.sk8", "src/lib/used.sk8"])
    );
}

/// `skate check` reads `[scripts]` against the code: a script whose file
/// isn't there (E0737) or exports no `main` (E0738). A `.sk8r` built
/// from the fixed project lists its script with the line that runs it.
#[test]
fn declared_scripts_are_checked_and_listed() {
    let dir = write_project(
        "[scripts.prune]\nentrypoint = 'src/scripts/prune.sk8'\n\n[scripts.tidy]\nentrypoint = 'scripts/tidy.sk8'\n",
        "import @skate.http [Application];\n\nexport constant app = Application.create(\n    context = {},\n    onRequest = (request, response, context) => response.setText('hi'),\n);\n",
    );
    std::fs::create_dir(dir.path().join("src/scripts")).unwrap();
    std::fs::write(
        dir.path().join("src/scripts/prune.sk8"),
        "/// Prunes.\nexport constant main = (before: string, batch: integer = 500): void => {\n    return;\n};\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("src/scripts/tidy.sk8"),
        "export constant tidy = 1;\n",
    )
    .unwrap();
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("error[E0737]: point `[scripts.prune] entrypoint` at the script's file: there's no `src/src/scripts/prune.sk8`"),
        "{text}"
    );
    assert!(
        text.contains(
            "error[E0738]: export a `main` from src/scripts/tidy.sk8 for `skate run tidy` to call"
        ),
        "{text}"
    );

    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n[scripts.prune]\nentrypoint = 'scripts/prune.sk8'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    assert!(output.status.success(), "{}", read_stderr(&output));
    let project = skate_semantics::Project::from_config(&dir.path().join("skate.toml")).unwrap();
    let file = dir.path().join("app.sk8r");
    std::fs::write(
        &file,
        skate_program::bundle(&project)
            .unwrap()
            .0
            .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
            .unwrap(),
    )
    .unwrap();
    let output = check(&[file.as_os_str()]);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains("\nScripts        prune, src/scripts/prune.sk8: skate run app.sk8r prune <before> [--batch <integer>]\n"),
        "{text}"
    );
}

/// A file only scripts reach may not, at its top level, reach a
/// function needing a grant (E0783): every command that loads the
/// project computes it with the program's grants, while a script's own
/// apply only from `main` on. The same call inside `main` is accepted,
/// and so is the same top level in a file the program imports too.
// describes: "tools/permissions#scripts"
#[test]
fn a_scripts_top_level_needs_no_grant() {
    let dir = write_project(
        "[commands]\nrun = ['ls']\n\n\
         [scripts.tool]\nentrypoint = 'tool.sk8'\n\n[scripts.tool.files]\nread = ['data/']\n\n\
         [scripts.lister]\nentrypoint = 'lister.sk8'\n\n[scripts.lister.files]\nread = ['data/']\n\n\
         [scripts.shared]\nentrypoint = 'shared.sk8'\n\n[scripts.shared.files]\nread = ['data/']\n",
        "import @skate.http [Application];\nimport listing [ls];\n\nexport constant app = Application.create(\n    context = {},\n    onRequest = (request, response, context) => response.setText('hi'),\n);\n",
    );
    let write =
        |name: &str, text: &str| std::fs::write(dir.path().join("src").join(name), text).unwrap();
    // Called at the top level of a file only `tool` reaches.
    write(
        "tool.sk8",
        "import @skate.command [Command];\n\nconstant ls = Command.configure('ls', directory = 'data') ?? panic('ls');\n\nexport constant main = (): Result<void, Error> => {\n    try ls.run([]);\n};\n",
    );
    // Through the project's own function.
    write(
        "lister.sk8",
        "import @skate.command [Command];\n\nconstant openLister = (): Command => Command.configure('ls', directory = 'data') ?? panic('ls');\n\nconstant ls = openLister();\n\nexport constant main = (): Result<void, Error> => {\n    try ls.run([]);\n};\n",
    );
    // The same top level, in a file the program imports as well.
    write(
        "listing.sk8",
        "import @skate.command [Command];\n\nexport constant ls = Command.configure('ls', directory = 'data') ?? panic('ls');\n",
    );
    write(
        "shared.sk8",
        "import listing [ls];\n\nexport constant main = (): Result<void, Error> => {\n    try ls.run([]);\n};\n",
    );
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("error[E0783]: compute `ls` inside `main`, where the `tool` script's permissions apply: at the top level it calls `Command.configure`"),
        "{text}"
    );
    assert!(
        text.contains("help: move the declaration into `main`'s body, `constant ls = Command.configure('ls', directory = 'data') ?? panic('ls');`, and pass `ls` to anything else that uses it"),
        "{text}"
    );
    assert!(
        text.contains("error[E0783]: compute `ls` inside `main`, where the `lister` script's permissions apply: at the top level it calls `Command.configure`"),
        "{text}"
    );
    assert!(
        text.contains("calls `openLister` → `Command.configure` as the project loads"),
        "{text}"
    );
    assert!(
        text.contains(
            "The permissions in `[scripts.tool]` apply only once `main` starts, under `skate run tool`"
        ),
        "{text}"
    );
    // Two refusals: none for `listing.sk8`, which the program imports.
    assert_eq!(text.matches("error[E0783]").count(), 2, "{text}");
    assert!(!text.contains("listing.sk8"), "{text}");

    // The nearest accepted form: the same calls inside `main`.
    write(
        "tool.sk8",
        "import @skate.command [Command];\n\nexport constant main = (): Result<void, Error> => {\n    constant ls = Command.configure('ls', directory = 'data') ?? panic('ls');\n    try ls.run([]);\n};\n",
    );
    write(
        "lister.sk8",
        "import @skate.command [Command];\n\nconstant openLister = (): Command => Command.configure('ls', directory = 'data') ?? panic('ls');\n\nexport constant main = (): Result<void, Error> => {\n    try openLister().run([]);\n};\n",
    );
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    assert!(output.status.success(), "{}", read_stderr(&output));

    // `listing.sk8` was left alone because the program imports it: once
    // it doesn't, only `shared` does, and its top level is refused.
    write(
        "index.sk8",
        "import @skate.http [Application];\n\nexport constant app = Application.create(\n    context = {},\n    onRequest = (request, response, context) => response.setText('hi'),\n);\n",
    );
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert_eq!(text.matches("error[E0783]").count(), 1, "{text}");
    assert!(
        text.contains(
            "error[E0783]: compute `ls` inside `main`, where the `shared` script's permissions apply"
        ),
        "{text}"
    );
    assert!(text.contains("src/listing.sk8:3:17"), "{text}");
}

/// With no path, `skate check` checks the project it's run in, as
/// `skate test` and `skate serve` do.
#[test]
fn no_path_checks_the_current_project() {
    let output = Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .arg("--no-lint")
        .current_dir(locate_corpus("semantic/ok/app"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", read_stderr(&output));
    assert!(
        read_stderr(&output).contains("checked 3 files: no problems found"),
        "{}",
        read_stderr(&output)
    );
}

/// Every Skate app under `bench/` checks clean, so a change to the
/// language or the standard library that breaks one fails here and not
/// on the next benchmark run. (The examples are run by `skate test`, in
/// `skate-test`'s `the_examples_pass`; the bench apps have no tests to
/// run, so they're checked.) `bench/.work/` holds the runner's copies,
/// and is left out.
#[test]
fn the_bench_apps_check() {
    let bench = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench");
    let projects = list_bench_projects(&bench);
    assert!(
        projects.len() >= 3,
        "the bench apps should be found: {projects:?}"
    );
    for project in projects {
        let output = check(&[project.as_os_str()]);
        let report = read_stderr(&output);
        assert!(
            output.status.success() && report.contains("no problems found"),
            "{}:\n{report}",
            project.display()
        );
    }
}

/// The folders under `path` that hold a `skate.toml`, except the
/// runner's working copies in `.work/`.
fn list_bench_projects(path: &Path) -> Vec<PathBuf> {
    let mut projects = Vec::new();
    if path.join("skate.toml").exists() {
        projects.push(path.to_path_buf());
    }
    let mut folders: Vec<PathBuf> = std::fs::read_dir(path)
        .expect("a folder under bench/")
        .map(|entry| entry.expect("an entry").path())
        .filter(|entry| entry.is_dir() && entry.file_name().is_some_and(|name| name != ".work"))
        .collect();
    folders.sort();
    for folder in folders {
        projects.extend(list_bench_projects(&folder));
    }
    projects
}

/// `-h` is `--help`: the whole help, not a summary of it.
#[test]
fn short_help_is_the_whole_help() {
    let help = |flag: &str| {
        Command::new(env!("CARGO_BIN_EXE_skate-check"))
            .arg(flag)
            .output()
            .unwrap()
            .stdout
    };
    assert_eq!(help("-h"), help("--help"));
    assert!(
        String::from_utf8(help("-h"))
            .unwrap()
            .contains("--no-format")
    );
}

/// A project in a temporary directory: `skate.toml` and `src/index.sk8`.
/// `config` is the file after the `[project] skate` line every project
/// has, which is added when it doesn't name a version itself.
fn write_project(config: &str, index: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let config = if config.contains("skate = ") {
        config.to_string()
    } else {
        match config.find("[project]\n") {
            Some(at) => {
                let after = at + "[project]\n".len();
                format!(
                    "{}skate = '{}'\n{}",
                    &config[..after],
                    skate_config::read_current_minor(),
                    &config[after..]
                )
            }
            None => format!(
                "[project]\nskate = '{}'\n\n{config}",
                skate_config::read_current_minor()
            ),
        }
    };
    std::fs::write(dir.path().join("skate.toml"), config).unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), index).unwrap();
    dir
}

const PARAMETERS: &str = "import @skate.process [ProfileParameters];

type Parameters = {
    payments: 'sandbox' | 'live',
    page_size: integer,
    banner: string | null = null,
};

export constant parameters = try ProfileParameters.decode(Parameters, ProfileParameters.read());
";

/// Every profile's parameters are read against the type, the built-in
/// ones and a declared one alike. Each profile here has exactly one
/// mistake, so each code must come from its own profile.
#[test]
fn every_profiles_parameters_are_checked_against_the_type() {
    let runtime = "[profiles.qa.server]\naddress = '127.0.0.1:8080'\nworkers = 2\nqueue = { capacity = 256, wait = '10s' }\nconnections = { maximum = 64, stall = '30s' }\nshutdownTimeout = '30s'\n[profiles.qa.limits]\ntime = '30s'\nmemory = '128MB'\nshared = '256MB'\nbody = '8MB'\nbodies = '256MB'\nminimumUploadPerSecond = '8KB'\n[profiles.qa.websockets]\nmaximum = 64\nmessage = '16KB'\nstate = '4KB'\nbuffer = '64KB'\nping = '30s'\n[profiles.qa.eventStreams]\nmaximum = 64\nbuffer = '64KB'\nping = '30s'\n\n[profiles.qa.log]\nminimumLevel = 'info'\nrequests = false\n[profiles.qa.timers]\nmaximum = 100000\n[profiles.qa.subscriptions]\nmaximum = 10000\nmessage = '64KB'\nbuffer = '1MB'\n";
    let config = format!(
        "[profiles.development.parameters]\npayments = 'sandbox'\npage_size = '20'\n\n[profiles.production.parameters]\npayments = 'live'\n\n[profiles.qa.parameters]\npayments = 'sandbox'\npage_size = 5\nbaner = 'QA'\n\n{runtime}"
    );
    let dir = write_project(&config, PARAMETERS);
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("error[E0709]: `profiles.development.parameters.page_size` should be `integer`, but it's the string '20'"),
        "{text}"
    );
    assert!(text.contains("write it without quotes: `20`"), "{text}");
    assert!(
        text.contains("error[E0708]: profile `production` doesn't set `page_size`"),
        "{text}"
    );
    assert!(
        text.contains("error[E0711]: `[profiles.qa.parameters]` sets `baner`, which nothing reads"),
        "{text}"
    );
    assert!(text.contains("did you mean `banner`?"), "{text}");
    assert!(text.contains("3 errors"), "{text}");
}

/// A client's literal destination is read against every profile's
/// `[network] destinations`: one listed for all of them passes, one only
/// development lists names the profile that doesn't, and one nothing
/// lists is refused under any. A destination worked out at run time
/// isn't the checker's to read.
#[test]
fn a_clients_destination_is_checked_against_every_profiles_list() {
    let config = "[network]\ndestinations = ['https://api.stripe.com']\n\n[profiles.development.network]\ndestinations = ['https://sandbox.example.com']\n";
    let source = "import @skate.http [HttpClient];

export constant stripe = HttpClient.configure('https://api.stripe.com') ?? panic('stripe');
export constant sandbox = HttpClient.configure('https://sandbox.example.com') ?? panic('sandbox');
export constant other = HttpClient.configure('https://other.example.com:8443') ?? panic('other');
export constant chosen = (hook: string): HttpClient => HttpClient.configure(hook) ?? panic('chosen');
";
    let dir = write_project(config, source);
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("error[E0716]: `https://sandbox.example.com` isn't in `skate.toml`'s `[network] destinations` for the `production` profile"),
        "{text}"
    );
    assert!(
        text.contains("error[E0716]: `https://other.example.com:8443` isn't in `skate.toml`'s `[network] destinations` for any profile"),
        "{text}"
    );
    assert!(
        text.contains("add `'https://other.example.com:8443'` to `[network] destinations`"),
        "{text}"
    );
    assert!(!text.contains("api.stripe.com`"), "{text}");
    assert!(text.contains("2 errors"), "{text}");
}

/// A Redis server's literal URL is read against every profile's
/// `[network] destinations` by its scheme, host and port: the user,
/// password and database in it don't matter, a `rediss://` entry doesn't
/// allow `redis://` to the same host, and a socket is a file, not a
/// destination. The fix, applied to `skate.toml`, leaves nothing to
/// report.
#[test]
fn a_redis_servers_destination_is_checked_against_every_profiles_list() {
    let config =
        "[network]\ndestinations = ['redis://cache.internal', 'rediss://secure.example.com']\n";
    let source = "import @skate.redis [Redis];

export constant cache = Redis.configure('redis://app:hunter2@cache.internal/2') ?? panic('cache');
export constant secure = Redis.configure('rediss://secure.example.com') ?? panic('secure');
export constant plain = Redis.configure('redis://secure.example.com') ?? panic('plain');
export constant socket = Redis.configure('unix:///run/redis/redis.sock') ?? panic('socket');
";
    let dir = write_project(config, source);
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("error[E0716]: `redis://secure.example.com` isn't in `skate.toml`'s `[network] destinations` for any profile"),
        "{text}"
    );
    assert!(!text.contains("hunter2"), "{text}");
    assert!(text.contains("1 error"), "{text}");
    // The fix, as `--format=json` gives it, applied by hand: `--write`
    // leaves a new grant to a person.
    let output = check(&[
        "--no-lint".as_ref(),
        "--format=json".as_ref(),
        dir.path().as_os_str(),
    ]);
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let edit = &json["diagnostics"][0]["help"][0]["edits"][0];
    assert_eq!(edit["span"]["file"], "skate.toml");
    let (start, end) = (
        edit["span"]["start"].as_u64().unwrap() as usize,
        edit["span"]["end"].as_u64().unwrap() as usize,
    );
    let mut fixed = std::fs::read_to_string(dir.path().join("skate.toml")).unwrap();
    fixed.replace_range(start..end, edit["replacement"].as_str().unwrap());
    assert!(
        fixed.ends_with("[network]\ndestinations = ['redis://cache.internal', 'rediss://secure.example.com', 'redis://secure.example.com']\n"),
        "{fixed}"
    );
    std::fs::write(dir.path().join("skate.toml"), &fixed).unwrap();
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    assert_eq!(output.status.code(), Some(0), "{}", read_stderr(&output));
}

/// A `Command`'s literal program is read against every profile's
/// `[commands] run`, exactly: one every profile lists passes, one only
/// development lists names the profile that doesn't, one a declared
/// script lists passes, `/usr/bin/git` isn't `git`, and one nothing
/// lists is refused under any profile, saying that a program is outside
/// Skate's checks. The fix adds the line to `[commands] run`, and the
/// fixed file has nothing left to report. A shell in the list warns.
#[test]
fn a_commands_program_is_checked_against_every_profiles_list() {
    let config = "[commands]\nrun = ['git']\n\n[profiles.development.commands]\nrun = ['tidy']\n\n[scripts.archiver]\nentrypoint = 'archiver.sk8'\n[scripts.archiver.commands]\nrun = ['pg_dump']\n";
    let source = "import @skate.command [Command];

export constant git = Command.configure('git') ?? panic('git');
export constant tidy = Command.configure('tidy') ?? panic('tidy');
export constant dump = Command.configure('pg_dump') ?? panic('pg_dump');
export constant full = Command.configure('/usr/bin/git') ?? panic('full');
";
    let dir = write_project(config, source);
    std::fs::write(
        dir.path().join("src/archiver.sk8"),
        "import @skate.io [print];\n\nexport constant main = (): void => print('archived');\n",
    )
    .unwrap();
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("error[E0769]: `tidy` isn't in `skate.toml`'s `[commands] run` for the `production` profile"),
        "{text}"
    );
    assert!(
        text.contains(
            "error[E0769]: `/usr/bin/git` isn't in `skate.toml`'s `[commands] run` for any profile"
        ),
        "{text}"
    );
    assert!(
        text.contains("Skate's checks don't cover a program once it's started"),
        "{text}"
    );
    assert!(!text.contains("`git` isn't"), "{text}");
    assert!(!text.contains("`pg_dump` isn't"), "{text}");
    assert!(text.contains("2 errors"), "{text}");
    let output = check(&[
        "--no-lint".as_ref(),
        "--format=json".as_ref(),
        dir.path().as_os_str(),
    ]);
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut fixed = std::fs::read_to_string(dir.path().join("skate.toml")).unwrap();
    // Applied from the end, so the first edit's offsets still hold.
    let mut edits: Vec<(usize, usize, String)> = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let edit = &d["help"][0]["edits"][0];
            assert_eq!(edit["span"]["file"], "skate.toml");
            (
                edit["span"]["start"].as_u64().unwrap() as usize,
                edit["span"]["end"].as_u64().unwrap() as usize,
                edit["replacement"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    edits.sort();
    assert_eq!(edits.len(), 2);
    // Both add to the one list, at its end: one edit, then the other.
    let (start, end, _) = edits[0].clone();
    let joined: String = edits
        .iter()
        .map(|(_, _, r)| r.as_str())
        .collect::<Vec<_>>()
        .join("");
    fixed.replace_range(start..end, &joined);
    assert!(
        fixed.contains("[commands]\nrun = ['git', 'tidy', '/usr/bin/git']\n")
            || fixed.contains("[commands]\nrun = ['git', '/usr/bin/git', 'tidy']\n"),
        "{fixed}"
    );
    std::fs::write(dir.path().join("skate.toml"), &fixed).unwrap();
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    assert_eq!(output.status.code(), Some(0), "{}", read_stderr(&output));
}

/// A database's literal file is read against every profile's `[files]`:
/// one listed for all of them passes, one inside a listed folder
/// passes, a near miss of that folder (`uploads2/`) doesn't, one only
/// development lists names the profile that doesn't, and one nothing
/// lists is refused under any, with a fix that adds it but isn't applied
/// by `--write`. In memory needs no entry, and a file worked out at run
/// time isn't the checker's to read.
#[test]
fn a_databases_file_is_checked_against_every_profiles_list() {
    let config = format!(
        "[project]\nskate = '{}'\nsource = 'src'\n\n[files]\nwrite = ['guestbook.sqlite', 'uploads/']\nread = ['reports.sqlite']\n\n[profiles.development.files]\nwrite = ['scratch.sqlite']\n",
        skate_config::read_current_minor()
    );
    let source = "import @skate.sql [Database];

export constant guestbook = Database.configure('sqlite:guestbook.sqlite') ?? panic('guestbook');
export constant upload = Database.configure('sqlite:./uploads/a/cache.sqlite') ?? panic('upload');
export constant reports = Database.configure('sqlite:reports.sqlite') ?? panic('reports');
export constant memory = Database.configure('sqlite::memory:') ?? panic('memory');
export constant scratch = Database.configure('sqlite:scratch.sqlite') ?? panic('scratch');
export constant near = Database.configure('sqlite:uploads2/cache.sqlite') ?? panic('near');
export constant chosen = (url: string): Database => Database.configure(url) ?? panic('chosen');
";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("skate.toml"), &config).unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), source).unwrap();
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("error[E0719]: `scratch.sqlite` isn't in `skate.toml`'s `[files] write` for the `production` profile"),
        "{text}"
    );
    assert!(
        text.contains("error[E0719]: `uploads2/cache.sqlite` isn't in `skate.toml`'s `[files] write` for any profile"),
        "{text}"
    );
    assert!(
        text.contains("add `'uploads2/cache.sqlite'` to `[files] write`"),
        "{text}"
    );
    assert!(text.contains("2 errors"), "{text}");
    // `--write` leaves the grant to a person.
    let written = check(&["--write".as_ref(), dir.path().as_os_str()]);
    assert_eq!(written.status.code(), Some(1), "{}", read_stderr(&written));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("skate.toml")).unwrap(),
        config
    );
}

/// A literal path given to `FileReader.open`, `FileWriter.open` or
/// `File.remove` is read against every profile's `[files]` as a
/// database's is: reading needs `read` or `write`, writing and removing
/// need `write`, so a file under `read` only is refused for writing,
/// naming the list it's missing from. One every profile allows passes,
/// one only development allows names production, and a path worked
/// out at run time isn't the checker's to read.
#[test]
fn a_files_literal_path_is_checked_against_every_profiles_list() {
    let config = format!(
        "[project]\nskate = '{}'\nsource = 'src'\n\n[files]\nread = ['notes.txt']\nwrite = ['uploads/']\n\n[profiles.development.files]\nwrite = ['scratch.txt']\n",
        skate_config::read_current_minor()
    );
    let source = "import @skate.io [File, FileError, FileReader, FileWriter];

export constant fine = (): Result<void, FileError> => {
    try FileReader.open('notes.txt');
    try FileReader.open('uploads/a.png');
    try FileWriter.open('uploads/a.png', 'append');
    try File.remove('uploads/a.png');
};

export constant wrong = (): Result<void, FileError> => {
    try FileWriter.open('notes.txt', 'replace');
    try File.remove('notes.txt');
    try FileReader.open('secret.txt');
    try FileWriter.open('scratch.txt', 'append');
};

export constant chosen = (path: string): Result<FileReader, FileError> => FileReader.open(path);
";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("skate.toml"), &config).unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), source).unwrap();
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert_eq!(
        text.matches(
            "error[E0719]: `notes.txt` isn't in `skate.toml`'s `[files] write` for any profile"
        )
        .count(),
        2,
        "{text}"
    );
    assert!(
        text.contains(
            "error[E0719]: `secret.txt` isn't in `skate.toml`'s `[files] read` for any profile"
        ),
        "{text}"
    );
    assert!(
        text.contains("add `'secret.txt'` to `[files] read`"),
        "{text}"
    );
    assert!(
        text.contains("error[E0719]: `scratch.txt` isn't in `skate.toml`'s `[files] write` for the `production` profile"),
        "{text}"
    );
    assert!(text.contains("4 errors"), "{text}");
}

/// A folder entry doesn't reach a name in it starting with `.`, for
/// reading, writing, inspecting or listing; an entry naming it does.
/// The witnesses are `public/.env` refused beside `public/a.env`, and
/// `public/.well-known/x` allowed by its own entry.
#[test]
fn a_folder_entry_doesnt_reach_a_name_starting_with_a_dot() {
    let config = format!(
        "[project]\nskate = '{}'\nsource = 'src'\n\n[files]\nread = ['public/', 'public/.well-known/']\nwrite = ['uploads/']\n",
        skate_config::read_current_minor()
    );
    let source = "import @skate.io [File, FileError, ReadError, WriteError];

export constant fine = (): Result<void, FileError | ReadError | WriteError> => {
    try File.read('public/a.env');
    try File.read('public/.well-known/x');
    try File.list('public/.well-known/');
    try File.write('uploads/a.png', bytes('x'), 'create');
};

export constant wrong = (): Result<void, FileError | ReadError | WriteError> => {
    try File.read('public/.env');
    try File.inspect('public/.git/config');
    try File.list('public/.git');
    try File.write('uploads/.htaccess', bytes('x'), 'create');
};
";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("skate.toml"), &config).unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), source).unwrap();
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    for refused in [
        "error[E0719]: `public/.env` isn't in `skate.toml`'s `[files] read` for any profile",
        "error[E0719]: `public/.git/config` isn't in `skate.toml`'s `[files] read` for any profile",
        "error[E0719]: `public/.git/` isn't a folder in `skate.toml`'s `[files] read` for any profile",
        "error[E0719]: `uploads/.htaccess` isn't in `skate.toml`'s `[files] write` for any profile",
        "`'public/'` doesn't reach `.env`. A folder in `[files]` leaves out every name in it that starts with `.`",
        "`'public/'` doesn't reach `.git`",
        "`'uploads/'` doesn't reach `.htaccess`",
        "add `'public/.env'` to `[files] read`",
        "add `'public/.git/'` to `[files] read`",
    ] {
        assert!(text.contains(refused), "{refused}\n{text}");
    }
    assert!(text.contains("4 errors"), "{text}");
}

/// `File.read` needs what `FileReader.open` needs, and `File.list` a
/// folder entry that is the folder or holds it, under `read` or
/// `write`: a file's entry never lets its folder be listed, and the fix
/// adds the folder with its `/`. The witnesses are a granted file read
/// and its folder refused for listing, and a folder under `write`
/// listed, inside and as itself.
#[test]
fn reading_a_file_and_listing_a_folder_are_checked_against_files() {
    let config = format!(
        "[project]\nskate = '{}'\nsource = 'src'\n\n[files]\nread = ['notes/today.txt', 'docs/']\nwrite = ['uploads/']\n",
        skate_config::read_current_minor()
    );
    let source = "import @skate.io [File, FileError, ReadError];

export constant fine = (): Result<void, FileError | ReadError> => {
    try File.read('notes/today.txt');
    try File.read('uploads/a.png');
    try File.list('docs');
    try File.list('docs/std/');
    try File.list('uploads/');
};

export constant wrong = (): Result<void, FileError | ReadError> => {
    try File.read('secret.txt');
    try File.list('notes');
};
";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("skate.toml"), &config).unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), source).unwrap();
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains(
            "error[E0719]: `secret.txt` isn't in `skate.toml`'s `[files] read` for any profile"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "error[E0719]: `notes/` isn't a folder in `skate.toml`'s `[files] read` for any profile"
        ),
        "{text}"
    );
    assert!(
        text.contains("the program may not list this folder"),
        "{text}"
    );
    assert!(text.contains("add `'notes/'` to `[files] read`"), "{text}");
    assert!(text.contains("2 errors"), "{text}");
}

/// `File.inspect` needs a file entry, or a folder entry that is the
/// folder or holds it, under `read` or `write`, and `File.write` what
/// `FileWriter.open` needs. The witnesses are a granted file inspected
/// and its folder refused, a folder entry inspected as itself and
/// inside, and a file under `read` refused for writing.
#[test]
fn inspecting_and_writing_a_file_are_checked_against_files() {
    let config = format!(
        "[project]\nskate = '{}'\nsource = 'src'\n\n[files]\nread = ['notes/today.txt', 'docs/']\nwrite = ['uploads/']\n",
        skate_config::read_current_minor()
    );
    let source = "import @skate.io [File, FileError, WriteError];

export constant fine = (): Result<void, FileError | WriteError> => {
    try File.inspect('notes/today.txt');
    try File.inspect('docs');
    try File.inspect('docs/std/a.md');
    try File.inspect('uploads/');
    try File.write('uploads/a.png', bytes('x'), 'create');
};

export constant wrong = (): Result<void, FileError | WriteError> => {
    try File.inspect('notes');
    try File.inspect('secret.txt');
    try File.write('notes/today.txt', bytes('x'), 'replace');
};
";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("skate.toml"), &config).unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), source).unwrap();
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    for refused in [
        "error[E0719]: `notes` isn't in `skate.toml`'s `[files] read` for any profile",
        "error[E0719]: `secret.txt` isn't in `skate.toml`'s `[files] read` for any profile",
        "error[E0719]: `notes/today.txt` isn't in `skate.toml`'s `[files] write` for any profile",
    ] {
        assert!(text.contains(refused), "{refused}\n{text}");
    }
    assert!(
        text.contains("the program may not inspect this path"),
        "{text}"
    );
    assert!(
        text.contains("add `'secret.txt'` to `[files] read`"),
        "{text}"
    );
    assert!(text.contains("3 errors"), "{text}");
}

/// `File.createFolder` needs a folder entry under `write` that is the
/// folder or holds it, and the fix adds the folder with its `/`; a
/// file's entry, or a folder under `read`, never lets one be made. A
/// `File.remove` of the folder an entry names has no line to add, so
/// its help says how to empty the folder instead.
#[test]
fn creating_a_folder_and_removing_a_listed_one_are_checked_against_files() {
    let config = format!(
        "[project]\nskate = '{}'\nsource = 'src'\n\n[files]\nread = ['docs/']\nwrite = ['uploads/', 'notes.txt']\n",
        skate_config::read_current_minor()
    );
    let source = "import @skate.io [File, FileError];

export constant fine = (): Result<void, FileError> => {
    try File.createFolder('uploads');
    try File.createFolder('uploads/2026/11/');
    try File.remove('uploads/2026', recursive = true);
    try File.createTemporaryFolder('uploads/');
};

export constant wrong = (): Result<void, FileError> => {
    try File.createFolder('docs/new');
    try File.createFolder('notes.txt');
    try File.remove('uploads/', recursive = true);
    try File.createTemporaryFolder('docs');
};
";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("skate.toml"), &config).unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), source).unwrap();
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    for refused in [
        "error[E0719]: `docs/new/` isn't a folder in `skate.toml`'s `[files] write` for any profile",
        "error[E0719]: `notes.txt/` isn't a folder in `skate.toml`'s `[files] write` for any profile",
        "error[E0719]: `docs/` isn't a folder in `skate.toml`'s `[files] write` for any profile",
        "error[E0719]: the program may never remove `uploads`, a folder that `skate.toml`'s `[files]` lists",
        "the program may not create this folder",
        "add `'docs/new/'` to `[files] write`",
        "help: to empty it, remove what's in it: `for (constant name in try File.list('uploads')) { try File.remove(`uploads/{name}`, recursive = true); }`",
    ] {
        assert!(text.contains(refused), "{refused}\n{text}");
    }
    assert!(text.contains("4 errors"), "{text}");
}

/// `File.move` and `File.copy` take two paths, and both literals are
/// read: a move needs `write` on both, a copy `read` on `from` and
/// `write` on `to`. The witnesses are a copy from a file under `read`
/// passing where a move from it is refused, and each end refused alone.
#[test]
fn both_paths_of_a_move_or_a_copy_are_checked_against_files() {
    let config = format!(
        "[project]\nskate = '{}'\nsource = 'src'\n\n[files]\nread = ['docs/']\nwrite = ['uploads/']\n",
        skate_config::read_current_minor()
    );
    let source = "import @skate.io [File, FileError];

export constant fine = (): Result<void, FileError> => {
    try File.move('uploads/a.png', 'uploads/b.png');
    try File.copy('docs/a.md', 'uploads/a.md', replace = true);
};

export constant wrong = (): Result<void, FileError> => {
    try File.move('docs/a.md', 'uploads/a.md');
    try File.move('uploads/a.png', 'elsewhere/a.png');
    try File.copy('secret.txt', 'uploads/secret.txt');
    try File.copy('docs/a.md', 'docs/b.md');
};
";
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("skate.toml"), &config).unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), source).unwrap();
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    for refused in [
        "error[E0719]: `docs/a.md` isn't in `skate.toml`'s `[files] write` for any profile",
        "error[E0719]: `elsewhere/a.png` isn't in `skate.toml`'s `[files] write` for any profile",
        "error[E0719]: `secret.txt` isn't in `skate.toml`'s `[files] read` for any profile",
        "error[E0719]: `docs/b.md` isn't in `skate.toml`'s `[files] write` for any profile",
    ] {
        assert!(text.contains(refused), "{refused}\n{text}");
    }
    assert!(text.contains("4 errors"), "{text}");
}

/// With no `[files]` at all, the fix adds the section.
#[test]
fn a_databases_file_with_no_files_section_is_refused_with_the_section_to_add() {
    let dir = write_project(
        "",
        "import @skate.sql [Database];\n\nexport constant db = Database.configure('sqlite:guestbook.sqlite') ?? panic('db');\n",
    );
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert!(
        text.contains("error[E0719]: `guestbook.sqlite` isn't in `skate.toml`'s `[files] write` for any profile"),
        "{text}"
    );
    assert!(text.contains("+ [files]"), "{text}");
    assert!(text.contains("+ write = ['guestbook.sqlite']"), "{text}");
}

/// A `Duration` parameter is read by the same two forms as
/// `Duration.parse`: `14d` and ISO 8601's `P14D` fit, and `1.5h` (a
/// fraction) is refused when the program is checked. The witness is
/// that only the one profile with `1.5h` is reported.
#[test]
fn a_duration_parameter_is_read_in_the_two_forms() {
    let source = "import @skate.process [ProfileParameters];
import @skate.timestamp [Duration];

type Settings = { lifetime: Duration };

export constant settings = try ProfileParameters.decode(Settings, ProfileParameters.read());
";
    let config = "[profiles.development.parameters]\nlifetime = '1.5h'\n\n[profiles.production.parameters]\nlifetime = 'P14D'\n";
    let dir = write_project(config, source);
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("error[E0709]: `profiles.development.parameters.lifetime` should be `Duration`, but it's the string '1.5h'"),
        "{text}"
    );
    assert!(text.contains("1 error"), "{text}");
    // And the short form passes as the ISO one did.
    let fixed = config.replace("'1.5h'", "'14d'");
    let dir = write_project(&fixed, source);
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    assert!(output.status.success(), "{}", read_stderr(&output));
}

/// A key a profile may leave out has a default in the type: `| null`
/// alone says only that the value may be `null`, so a profile leaving
/// out a nullable field with no default is told, as the decoder would
/// refuse it.
#[test]
fn a_nullable_parameter_without_a_default_is_required() {
    let config = "[profiles.development.parameters]\npayments = 'sandbox'\npage_size = 20\n\n[profiles.production.parameters]\npayments = 'live'\npage_size = 50\nbanner = 'Live'\n";
    let strict = PARAMETERS.replace("banner: string | null = null", "banner: string | null");
    let dir = write_project(config, &strict);
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("error[E0708]: profile `development` doesn't set `banner`"),
        "{text}"
    );
    assert!(
        text.contains(
            "give the field a default if a profile may leave it out: `banner: string | null = null`"
        ),
        "{text}"
    );
    assert!(text.contains("1 error"), "{text}");
    // With the default, development's table passes as it is.
    let dir = write_project(config, PARAMETERS);
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    assert!(output.status.success(), "{}", read_stderr(&output));
}

/// The same project with every profile right passes, and a profile with
/// no table at all is told once, with a table to paste.
#[test]
fn a_profile_with_no_parameters_is_told_once() {
    let fixed = "[profiles.development.parameters]\npayments = 'sandbox'\npage_size = 20\n\n[profiles.production.parameters]\npayments = 'live'\npage_size = 50\n";
    let dir = write_project(fixed, PARAMETERS);
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    assert!(output.status.success(), "{}", read_stderr(&output));

    let dir = write_project(
        "[profiles.development.parameters]\npayments = 'sandbox'\npage_size = 20\n",
        PARAMETERS,
    );
    let output = check(&["--no-lint".as_ref(), dir.path().as_os_str()]);
    let text = read_stderr(&output);
    assert!(
        text.contains("error[E0708]: profile `production` doesn't set 2 parameters"),
        "{text}"
    );
    let pasted: Vec<&str> = text
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[profiles.production.parameters]")
        .take(3)
        .collect();
    assert_eq!(
        pasted,
        [
            "[profiles.production.parameters]",
            "payments = 'sandbox'",
            "page_size = 0"
        ],
        "{text}"
    );
    assert!(text.contains("1 error"), "{text}");
}

/// A type passed through the program's own generic function can't be seen
/// at the call, so nothing is checked: the decoder refuses at load.
#[test]
fn a_type_behind_a_generic_function_isnt_checked() {
    let index = "import @skate.process [ProfileParameters];
import @skate.errors [DecodeError];

type Parameters = { payments: 'sandbox' | 'live' };

constant read = ($Read: type extends Data): Result<$Read, DecodeError> => ProfileParameters.decode(
    $Read,
    ProfileParameters.read(),
);

export constant parameters = try read(Parameters);
";
    let dir = write_project("", index);
    let output = check(&[
        "--no-lint".as_ref(),
        "--no-format".as_ref(),
        dir.path().as_os_str(),
    ]);
    assert!(output.status.success(), "{}", read_stderr(&output));
}

/// `skate check skate.toml` from the project's own directory: the file's
/// parent is the empty path there, which once failed to read as
/// "couldn't read : No such file or directory".
#[test]
fn the_settings_file_named_alone_checks_its_project() {
    let dir = write_project("", "export constant main = (): integer => 1;\n");
    let output = Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .args(["--no-lint", "skate.toml"])
        .current_dir(dir.path())
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    let text = read_stderr(&output);
    assert!(output.status.success(), "{text}");
    assert_eq!(text, "checked 1 file: no problems found\n");
}

/// `skate check path/to/skate.toml` checks that project, names and all,
/// though its `source` doesn't hold the file: it once checked the
/// project's files for syntax alone, as if no project claimed them, so
/// an unknown name passed.
#[test]
fn the_settings_file_named_by_its_path_checks_its_project() {
    let dir = write_project("", "export constant main = (): integer => missing;\n");
    let output = check(&[
        "--no-lint".as_ref(),
        dir.path().join("skate.toml").as_os_str(),
    ]);
    let text = read_stderr(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("`missing`"), "{text}");
    assert!(!text.contains("syntax only"), "{text}");
}

/// A project naming a later Skate stops `skate check` before any code is
/// read: the settings' error is shown in place, and the code isn't
/// checked, so its mistake (an unknown name) isn't reported either.
#[test]
fn a_project_for_a_later_skate_is_refused_before_its_code() {
    let (later, running) = (read_later_skate(), skate_config::read_current_minor());
    let dir = write_project(
        &format!("[project]\nskate = '{later}'\n"),
        "export constant main = (): integer => missing;\n",
    );
    let output = check(&[dir.path().as_os_str()]);
    let shown = read_stderr(&output);
    assert!(!output.status.success());
    assert!(
        shown.contains(&format!(
            "error[E0717]: this project needs Skate {later} or later, and this is Skate {running}"
        )),
        "{shown}"
    );
    assert!(shown.contains("skate.toml:2:9"), "{shown}");
    assert!(!shown.contains("missing"), "{shown}");
    assert!(
        shown.contains("1 error (code not checked: this Skate can't run the project)"),
        "{shown}"
    );
    // `--write` doesn't lower it: that would claim what isn't so.
    let mut args = vec![dir.path().as_os_str()];
    args.push(std::ffi::OsStr::new("--write"));
    check(&args);
    let config = std::fs::read_to_string(dir.path().join("skate.toml")).unwrap();
    assert_eq!(config, format!("[project]\nskate = '{later}'\n"));
}

/// Before 1.0 a project written for another minor is refused too, and
/// `--write` moves it to this Skate, after which its code is checked.
#[test]
fn write_moves_a_project_from_an_older_minor_and_checks_its_code() {
    let running = skate_config::read_current_minor();
    let dir = write_project(
        "[project]\nskate = '0.1'\nsource = 'src'\n",
        "export constant main = (): integer => 1;\n",
    );
    let output = check(&[dir.path().as_os_str()]);
    let shown = read_stderr(&output);
    assert!(!output.status.success());
    assert!(
        shown.contains(&format!(
            "error[E0717]: this project is written for Skate 0.1, and this is Skate {running}"
        )),
        "{shown}"
    );
    // What 0.2 changed, and the hand-made part of the move.
    assert!(
        shown.contains("note: Skate 0.2 lets a program open only the files `skate.toml` lists under `[files]`, and none when it has no `[files]` section."),
        "{shown}"
    );
    assert!(
        shown.contains("help: after moving it, list each file the program opens under `[files]`, such as `write = ['guestbook.sqlite']`"),
        "{shown}"
    );
    let output = check(&[dir.path().as_os_str(), std::ffi::OsStr::new("--write")]);
    let shown = read_stderr(&output);
    assert!(output.status.success(), "{shown}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("skate.toml")).unwrap(),
        format!("[project]\nskate = '{running}'\nsource = 'src'\n")
    );
    assert!(
        shown.contains("checked 1 file: no problems found"),
        "{shown}"
    );
    // Said by name, not only counted among the fixes.
    assert!(
        shown.contains(&format!("moved the project from Skate 0.1 to Skate {running} in skate.toml. Before you run it, read Skate {running}'s entry in CHANGELOG.md")),
        "{shown}"
    );
    // The refusal is fixed and not shown again, so the line under it
    // carries what the move still needs by hand.
    assert!(
        shown.lines().any(|line| line
            == "Skate 0.2 lets a program open only the files `skate.toml` lists under `[files]`, and none when it has no `[files]` section. Now list each file the program opens under `[files]`, such as `write = ['guestbook.sqlite']`: `skate check` names each database file written in the code (E0719), and a path the program builds while it runs is refused when it's opened."),
        "{shown}"
    );
}

/// The same `--write` renames the settings that have new names.
#[test]
fn write_renames_the_settings_of_a_project_from_an_older_minor() {
    let running = skate_config::read_current_minor();
    let dir = write_project(
        "[project]\nskate = '0.4'\nsource = 'src'\n\n[profiles.production.server]\nshutdown_timeout = '5s'\n\n[profiles.production.log]\nminimum_level = 'error'\n",
        "export constant main = (): integer => 1;\n",
    );
    let output = check(&[dir.path().as_os_str(), std::ffi::OsStr::new("--write")]);
    let shown = read_stderr(&output);
    assert!(output.status.success(), "{shown}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("skate.toml")).unwrap(),
        format!(
            "[project]\nskate = '{running}'\nsource = 'src'\n\n[profiles.production.server]\nshutdownTimeout = '5s'\n\n[profiles.production.log]\nminimumLevel = 'error'\n"
        )
    );
}

/// A file naming no Skate is refused, and `--write` adds this one's.
#[test]
fn write_names_this_skate_in_a_file_without_one() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("skate.toml"), "[project]\nsource = 'src'\n").unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("src/index.sk8"),
        "export constant main = (): integer => 1;\n",
    )
    .unwrap();
    let output = check(&[dir.path().as_os_str()]);
    let shown = read_stderr(&output);
    assert!(!output.status.success());
    assert!(
        shown.contains(
            "error[E0718]: skate.toml doesn't say which Skate the project is written for"
        ),
        "{shown}"
    );
    let output = check(&[dir.path().as_os_str(), std::ffi::OsStr::new("--write")]);
    let shown = read_stderr(&output);
    assert!(output.status.success(), "{shown}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("skate.toml")).unwrap(),
        format!(
            "[project]\nskate = '{}'\nsource = 'src'\n",
            skate_config::read_current_minor()
        )
    );
    // Naming a version for the first time moves the project nowhere.
    assert!(!shown.contains("moved the project"), "{shown}");
}

/// A Skate later than this one: a project naming it is refused.
fn read_later_skate() -> skate_config::SkateVersion {
    let running = skate_config::read_current_minor();
    skate_config::SkateVersion {
        minor: running.minor + 1,
        ..running
    }
}
