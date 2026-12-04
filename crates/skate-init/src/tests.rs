use super::*;

/// A new, empty directory to run in, and what was asked of it.
fn plan_in(cwd: &Path, directory: &str, kind: &Kind) -> Result<Plan, Box<Diagnostic>> {
    plan(Request {
        directory: Path::new(directory),
        kind,
        cwd,
    })
}

fn refusal(cwd: &Path, directory: &str, kind: &Kind) -> Box<Diagnostic> {
    plan_in(cwd, directory, kind).expect_err("refused")
}

fn library(name: &str) -> Kind {
    Kind::Library(name.to_string())
}

/// The code, the message, the notes and the help, as one block of text,
/// to compare with what a reader is shown.
fn said(diagnostic: &Diagnostic) -> String {
    let mut text = format!("{}: {}", diagnostic.code, diagnostic.message);
    for note in &diagnostic.notes {
        text.push_str(&format!("\nnote: {note}"));
    }
    for help in &diagnostic.help {
        text.push_str(&format!("\nhelp: {}", help.message));
    }
    text
}

fn paths(plan: &Plan) -> Vec<&str> {
    plan.files.iter().map(|file| file.path).collect()
}

const WEB_FILES: [&str; 6] = [
    "skate.toml",
    "README.md",
    ".gitignore",
    "src/index.sk8",
    "src/index.test.sk8",
    "assets/site.css",
];

const LIBRARY_FILES: [&str; 5] = [
    "skate.toml",
    "README.md",
    ".gitignore",
    "src/index.sk8",
    "src/index.test.sk8",
];

/// Each starter's `skate.toml` is a valid file naming the running Skate,
/// so a release that missed one fails here, in its own test run, rather
/// than shipping an `init` whose projects E0717 refuses.
#[test]
fn each_starter_names_the_running_skate() {
    for kind in [Kind::Web, library("@acme.billing")] {
        let toml = files(&kind, "app")
            .into_iter()
            .find(|file| file.path == "skate.toml")
            .unwrap();
        let read = skate_config::read_text(&toml.text);
        assert!(read.diagnostics.is_empty(), "{:?}", read.diagnostics);
        assert_eq!(
            read.config.project.skate,
            skate_config::read_current_minor()
        );
        assert!(
            toml.text.contains(&format!(
                "\nskate = '{}'\n",
                skate_config::read_current_minor()
            )),
            "{}",
            toml.text
        );
    }
}

/// The web starter's README gives the settings production needs: its
/// TOML, added to the starter's `skate.toml`, is read without a word,
/// lists the host names the bare starter is refused for (E0779), and
/// trusts a proxy with the scheme its clients reach it by.
#[test]
fn the_web_readme_gives_what_production_needs() {
    let written = files(&Kind::Web, "app");
    let text = |path: &str| {
        written
            .iter()
            .find(|file| file.path == path)
            .unwrap()
            .text
            .clone()
    };
    let production = |toml: &str| {
        let read = skate_config::read_text(toml);
        assert!(read.diagnostics.is_empty(), "{:?}", read.diagnostics);
        read.config.profile("production").unwrap().clone()
    };
    let bare = production(&text("skate.toml"));
    assert_eq!(
        bare.check_serving()
            .iter()
            .map(|refusal| refusal.code.as_str())
            .collect::<Vec<_>>(),
        ["E0779"]
    );
    let readme = text("README.md");
    let blocks: Vec<&str> = readme
        .split("```toml\n")
        .skip(1)
        .map(|block| block.split("```").next().unwrap())
        .collect();
    assert_eq!(blocks.len(), 2, "{readme}");
    let served = production(&format!("{}\n{}", text("skate.toml"), blocks.join("\n")));
    assert!(served.check_serving().is_empty());
    assert_eq!(served.hosts, ["example.com", "www.example.com"]);
    assert_eq!(served.proxies.trusted.len(), 1);
    assert!(served.proxies.header.is_some());
    assert!(served.proxies.scheme.is_some());
}

/// The library's name is filled in everywhere the starter spells
/// `@scope.name`, and the README's title is the directory's name.
#[test]
fn names_are_filled_in() {
    let written = files(&library("@acme.billing"), "billing");
    let text = |path: &str| {
        written
            .iter()
            .find(|file| file.path == path)
            .unwrap()
            .text
            .clone()
    };
    assert!(text("skate.toml").contains("\nname = '@acme.billing'\n"));
    assert!(text("skate.toml").contains("`import @acme.billing [greet];`"));
    assert_eq!(
        text("src/index.sk8").lines().next(),
        Some("//! What `import @acme.billing [greet];` reaches.")
    );
    assert!(
        text("README.md").starts_with("# billing\n\nA library written in Skate, `@acme.billing`,")
    );
    for file in &written {
        assert!(!file.text.contains(NAME_PLACEHOLDER), "{}", file.path);
        assert!(!file.text.contains(DIRECTORY_PLACEHOLDER), "{}", file.path);
    }
    let web = files(&Kind::Web, "guestbook");
    assert!(
        web[1]
            .text
            .starts_with("# guestbook\n\nA web app written in Skate.\n")
    );
}

/// The web starter's stylesheet, as decided: classless, a column, light
/// and dark.
#[test]
fn the_stylesheet_is_the_one_decided() {
    let css = files(&Kind::Web, "app")
        .into_iter()
        .find(|file| file.path == "assets/site.css")
        .unwrap();
    assert_eq!(
        css.text,
        r#"/* A starting point: plain elements, no classes. Replace it freely. */
:root {
  color-scheme: light dark;
  --text: #1d2125;
  --muted: #5c6670;
  --accent: #2160c4;
  --surface: #f5f6f8;
}
@media (prefers-color-scheme: dark) {
  :root { --text: #e6e8eb; --muted: #9aa4ae; --accent: #7aa7ff; --surface: #1c1f23; }
}
body {
  margin: 0;
  font: 1rem/1.6 system-ui, -apple-system, "Segoe UI", sans-serif;
  color: var(--text);
}
main { max-width: 42rem; margin: 3rem auto; padding: 0 1.25rem; }
h1, h2, h3 { line-height: 1.25; }
a { color: var(--accent); }
code, pre { font-family: ui-monospace, Menlo, Consolas, monospace; font-size: 0.9em; }
code { background: var(--surface); padding: 0.1em 0.3em; border-radius: 4px; }
pre { background: var(--surface); padding: 1rem; overflow-x: auto; border-radius: 6px; }
pre code { padding: 0; background: none; }
"#
    );
}

#[test]
fn a_new_directory_gets_every_file() {
    let cwd = tempfile::tempdir().unwrap();
    let web = plan_in(cwd.path(), "guestbook", &Kind::Web).unwrap();
    assert_eq!(paths(&web), WEB_FILES);
    assert!(web.left.is_empty());
    assert!(web.directory.ends_with("guestbook"));
    let nested = plan_in(cwd.path(), "work/billing", &library("@acme.billing")).unwrap();
    assert_eq!(paths(&nested), LIBRARY_FILES);
    assert!(nested.directory.ends_with("work/billing"));
    // Nothing is written by planning.
    assert_eq!(std::fs::read_dir(cwd.path()).unwrap().count(), 0);
}

#[test]
fn the_current_directory_is_named_with_a_dot() {
    let cwd = tempfile::tempdir().unwrap();
    let here = cwd.path().join("site");
    std::fs::create_dir(&here).unwrap();
    let plan = plan_in(&here, ".", &Kind::Web).unwrap();
    assert_eq!(paths(&plan), WEB_FILES);
    // The README's title is the directory's own name, not `.`.
    assert!(plan.files[1].text.starts_with("# site\n"));
}

/// A cloned repository's README and `.gitignore` are left as they are,
/// and the `.gitignore` lines it lacks are listed; other files in the
/// directory don't matter.
#[test]
fn a_readme_and_a_gitignore_are_left_as_they_are() {
    let cwd = tempfile::tempdir().unwrap();
    let dir = cwd.path().join("guestbook");
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join("README.md"), "# Mine\n").unwrap();
    std::fs::write(dir.join(".gitignore"), "target/\n*.sk8r\n").unwrap();
    std::fs::write(dir.join("LICENSE"), "MIT\n").unwrap();
    let plan = plan_in(cwd.path(), "guestbook", &Kind::Web).unwrap();
    assert_eq!(
        paths(&plan),
        [
            "skate.toml",
            "src/index.sk8",
            "src/index.test.sk8",
            "assets/site.css"
        ]
    );
    assert_eq!(
        plan.left,
        [
            Left {
                path: "README.md",
                missing: vec![],
            },
            Left {
                path: ".gitignore",
                missing: vec!["*.sk8listing".to_string(), "*.sk8intermediate".to_string()],
            },
        ]
    );
}

#[test]
fn already_a_project() {
    let cwd = tempfile::tempdir().unwrap();
    std::fs::create_dir(cwd.path().join("guestbook")).unwrap();
    std::fs::write(cwd.path().join("guestbook/skate.toml"), "").unwrap();
    assert_eq!(
        said(&refusal(cwd.path(), "guestbook", &Kind::Web)),
        "E0730: `guestbook` is already a Skate project\n\
         note: `guestbook/skate.toml` exists, and `skate init` never changes a file that's there.\n\
         help: check the project that's there with `skate check guestbook`, or start the new one in a directory of its own: `skate init guestbook-2`"
    );
    // Here, with the flags it was given: the suggestion is a command
    // that would work as it stands.
    let here = cwd.path().join("guestbook");
    assert_eq!(
        said(&refusal(&here, ".", &library("@acme.billing"))),
        "E0730: This directory is already a Skate project\n\
         note: `skate.toml` exists, and `skate init` never changes a file that's there.\n\
         help: check the project that's there with `skate check`, or start the new one in a directory of its own: `skate init ../guestbook-2 --kind library --name @acme.billing`"
    );
}

#[test]
fn a_file_it_would_write_exists() {
    let cwd = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(cwd.path().join("guestbook/src")).unwrap();
    std::fs::write(cwd.path().join("guestbook/src/index.sk8"), "").unwrap();
    assert_eq!(
        said(&refusal(cwd.path(), "guestbook", &Kind::Web)),
        "E0731: `guestbook/src/index.sk8` already exists\n\
         note: `skate init` would write `skate.toml`, `README.md`, `.gitignore`, `src/index.sk8`, `src/index.test.sk8` and `assets/site.css` there, and never replaces a file.\n\
         help: move or rename `guestbook/src/index.sk8`, then run `skate init guestbook` again"
    );
    // Every file in the way, at once; a file where a folder goes counts.
    std::fs::write(cwd.path().join("guestbook/assets"), "").unwrap();
    assert_eq!(
        said(&refusal(cwd.path(), "guestbook", &Kind::Web)),
        "E0731: `guestbook/src/index.sk8` and `guestbook/assets` already exist\n\
         note: `skate init` would write `skate.toml`, `README.md`, `.gitignore`, `src/index.sk8`, `src/index.test.sk8` and `assets/site.css` there, and never replaces a file.\n\
         help: move or rename them, then run `skate init guestbook` again"
    );
    // A library writes no stylesheet, so `assets` isn't in its way.
    assert_eq!(
        refusal(cwd.path(), "guestbook", &library("@acme.guestbook")).message,
        "`guestbook/src/index.sk8` already exists"
    );
}

/// A project started inside another's source folder is allowed, since
/// a folder holding a `skate.toml` is left out of the project above it,
/// and the note says so, naming that project from where it's run.
// describes: "tools/init"
#[test]
fn inside_a_project_is_another_project() {
    let cwd = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(cwd.path().join("shop/src")).unwrap();
    std::fs::write(cwd.path().join("shop/skate.toml"), "").unwrap();
    let plan = plan_in(cwd.path(), "shop/src/admin", &Kind::Web).unwrap();
    assert_eq!(paths(&plan), WEB_FILES);
    assert_eq!(
        plan.separate.as_deref(),
        Some(
            "shop/src/admin is a project of its own, apart from the project in shop, whose files leave it out"
        )
    );
    // From inside the project, it's this directory's; a library is used
    // there by its folder, relative to that project's `skate.toml`.
    let shop = cwd.path().join("shop");
    let plan = plan_in(&shop, "src/admin", &library("@acme.admin")).unwrap();
    assert_eq!(
        plan.separate.as_deref(),
        Some(
            "src/admin is a project of its own, apart from the project in this directory, whose files leave it out\n  \
             to use the library there, add it under `[dependencies]` in skate.toml, read from its folder as a path dependency:\n    \
             '@acme.admin' = { path = 'src/admin' }"
        )
    );
    // From below it, the way up.
    std::fs::create_dir_all(cwd.path().join("shop/src/lib")).unwrap();
    let plan = plan_in(
        &cwd.path().join("shop/src/lib"),
        "links",
        &library("@acme.links"),
    )
    .unwrap();
    assert_eq!(
        plan.separate.as_deref(),
        Some(
            "links is a project of its own, apart from the project in ../.., whose files leave it out\n  \
             to use the library there, add it under `[dependencies]` in ../../skate.toml, read from its folder as a path dependency:\n    \
             '@acme.links' = { path = 'src/lib/links' }"
        )
    );
}

/// The note is for a project inside another's source folder only: one
/// beside it, as in a repository whose root `skate.toml` claims only
/// `tools/`, was never that project's (the source folder itself is
/// refused, below). The witnesses are a folder just outside `source`
/// beside one just inside it, and a folder beside an app's `src/`
/// beside one in it.
// describes: "tools/init"
#[test]
fn only_a_source_folder_gets_the_note() {
    let cwd = tempfile::tempdir().unwrap();
    let manifest = |source: &str| {
        format!(
            "[project]\nskate = '{}'\nsource = '{source}'\n",
            skate_config::read_current_minor()
        )
    };
    std::fs::create_dir_all(cwd.path().join("tools")).unwrap();
    std::fs::write(cwd.path().join("skate.toml"), manifest("tools")).unwrap();
    let separate =
        |cwd: &Path, directory: &str| plan_in(cwd, directory, &Kind::Web).unwrap().separate;
    assert_eq!(separate(cwd.path(), "examples/blog"), None);
    assert_eq!(
        separate(cwd.path(), "tools/blog").as_deref(),
        Some(
            "tools/blog is a project of its own, apart from the project in this directory, whose files leave it out"
        )
    );
    std::fs::create_dir_all(cwd.path().join("examples/shop/src")).unwrap();
    std::fs::write(cwd.path().join("examples/shop/skate.toml"), manifest("src")).unwrap();
    assert_eq!(separate(cwd.path(), "examples/shop/tools/seed"), None);
    assert_eq!(
        separate(cwd.path(), "examples/shop/src/admin").as_deref(),
        Some(
            "examples/shop/src/admin is a project of its own, apart from the project in examples/shop, whose files leave it out"
        )
    );
}

/// Another project's source folder itself can't be a project: the two
/// would both claim its files. The help names a folder inside it, after
/// a library's name, and one beside it, with the flags this run was
/// given. The witnesses beside it are the folder just inside the source
/// folder, which is allowed, and a project whose `source` is its own
/// folder, which is E0730's.
// describes: "tools/init"
#[test]
fn a_source_folder_is_refused() {
    let cwd = tempfile::tempdir().unwrap();
    let manifest = |source: &str| {
        format!(
            "[project]\nskate = '{}'\nsource = '{source}'\n",
            skate_config::read_current_minor()
        )
    };
    std::fs::write(cwd.path().join("skate.toml"), manifest("tools")).unwrap();
    // Refused before the folder is there, as `skate init` would make it.
    assert_eq!(
        said(&refusal(cwd.path(), "tools", &Kind::Web)),
        "E0777: `tools` is the source folder of the project in this directory\n\
         note: A project's source folder holds that project's `.sk8` files, so it can't be another project's folder too: both would claim every file in it.\n\
         help: start the new project in a folder inside it, `skate init tools/app`, or beside it, `skate init tools-2`"
    );
    std::fs::create_dir(cwd.path().join("tools")).unwrap();
    let tools = cwd.path().join("tools");
    assert_eq!(
        said(&refusal(&tools, ".", &library("@acme.links"))),
        "E0777: This directory is the source folder of the project in `..`\n\
         note: A project's source folder holds that project's `.sk8` files, so it can't be another project's folder too: both would claim every file in it.\n\
         help: start the new project in a folder inside it, `skate init links --kind library --name @acme.links`, or beside it, `skate init ../tools-2 --kind library --name @acme.links`"
    );
    // Written `tools/`, or through `..`, it's the same folder.
    assert_eq!(refusal(cwd.path(), "tools/", &Kind::Web).code, "E0777");
    assert_eq!(refusal(&tools, "../tools", &Kind::Web).code, "E0777");
    assert!(plan_in(cwd.path(), "tools/app", &Kind::Web).is_ok());
    // A source folder further up than the nearest `skate.toml` counts
    // too: the outer project would still list it.
    std::fs::create_dir_all(cwd.path().join("shop/src")).unwrap();
    std::fs::write(cwd.path().join("shop/skate.toml"), manifest("src")).unwrap();
    std::fs::write(cwd.path().join("skate.toml"), manifest("shop/src/admin")).unwrap();
    assert_eq!(
        refusal(cwd.path(), "shop/src/admin", &Kind::Web).message,
        "`shop/src/admin` is the source folder of the project in this directory"
    );
    // `source = '.'`: the project's own folder, which E0730 refuses.
    std::fs::write(cwd.path().join("skate.toml"), manifest(".")).unwrap();
    assert_eq!(refusal(cwd.path(), ".", &Kind::Web).code, "E0730");
}

#[test]
fn the_path_is_a_file() {
    let cwd = tempfile::tempdir().unwrap();
    std::fs::write(cwd.path().join("notes.txt"), "").unwrap();
    assert_eq!(
        said(&refusal(cwd.path(), "notes.txt", &Kind::Web)),
        "E0733: `notes.txt` is a file, not a directory\n\
         note: `skate init` starts a project in a directory, and creates the directory when it isn't there.\n\
         help: name a directory instead, such as one that isn't there yet: `skate init notes`"
    );
    assert_eq!(
        said(&refusal(cwd.path(), "notes.txt/app", &Kind::Web)),
        "E0733: `notes.txt` is a file, so `notes.txt/app` can't be a directory\n\
         note: `skate init` creates the directories on the way to the project's, and never replaces a file.\n\
         help: name a path that doesn't go through `notes.txt`, such as `skate init notes/app`"
    );
    // With no extension to drop, the suggestion adds to the name.
    std::fs::write(cwd.path().join("guestbook"), "").unwrap();
    assert_eq!(
        refusal(cwd.path(), "guestbook", &Kind::Web).help[0].message,
        "name a directory instead, such as one that isn't there yet: `skate init guestbook-project`"
    );
}

/// The name is checked before the disk, and the suggestion is made from
/// what was typed: an exact fix when the typing says enough, `acme` as
/// a stand-in for a scope it doesn't.
#[test]
fn not_a_package_name() {
    let cwd = tempfile::tempdir().unwrap();
    let rule = "note: A library is named `@scope.name`: the scope says whose it is (yours or your organisation's), and both parts are lowercase letters, digits and dashes, a letter first.";
    assert_eq!(
        said(&refusal(cwd.path(), "billing", &library("Billing"))),
        format!(
            "E0734: `Billing` isn't a package name\n{rule}\n\
             help: with your own scope in place of `acme`: `skate init billing --kind library --name @acme.billing`"
        )
    );
    assert_eq!(
        said(&refusal(cwd.path(), "billing", &library("@Acme.Billing"))),
        format!(
            "E0734: `@Acme.Billing` isn't a package name\n{rule}\n\
             help: name it `@acme.billing`: `skate init billing --kind library --name @acme.billing`"
        )
    );
    // A scope alone takes the directory's name as the library's.
    assert_eq!(
        refusal(cwd.path(), "work/ledger", &library("@acme")).help[0].message,
        "name it `@acme.ledger`: `skate init work/ledger --kind library --name @acme.ledger`"
    );
    assert_eq!(
        said(&refusal(cwd.path(), "billing", &library("@skate.billing"))),
        "E0734: `@skate.billing` is in the standard library's scope\n\
         note: `@skate` is the standard library's: a library is named `@scope.name` under a scope of its own, yours or your organisation's.\n\
         help: with your own scope in place of `acme`: `skate init billing --kind library --name @acme.billing`"
    );
    // Checked first: a bad name in a directory that is also a file is
    // about the name.
    std::fs::write(cwd.path().join("notes.txt"), "").unwrap();
    assert_eq!(
        refusal(cwd.path(), "notes.txt", &library("billing")).code,
        "E0734"
    );
}

#[test]
fn suggested_names_keep_what_was_typed() {
    let cases = [
        ("billing", "x", ("@acme.billing", true)),
        ("Billing", "x", ("@acme.billing", true)),
        ("acme.billing", "x", ("@acme.billing", false)),
        ("@acme", "ledger", ("@acme.ledger", false)),
        ("@Acme.My_Lib", "x", ("@acme.my-lib", false)),
        ("@acme.3d-shapes", "x", ("@acme.d-shapes", false)),
        ("@skate.json", "x", ("@acme.json", true)),
        ("@acme.", "My Lib", ("@acme.my-lib", false)),
        ("", "", ("@acme.library", true)),
    ];
    for (typed, directory, (name, stand_in)) in cases {
        assert_eq!(
            suggested_name(typed, directory),
            (name.to_string(), stand_in),
            "{typed:?} in {directory:?}"
        );
        assert!(skate_config::is_package_name(name), "{name}");
    }
}

#[test]
fn shell_words_are_quoted_when_the_shell_would_split_them() {
    assert_eq!(shell_word("guestbook"), "guestbook");
    assert_eq!(shell_word("../work/app-2"), "../work/app-2");
    assert_eq!(shell_word("@acme.billing"), "@acme.billing");
    assert_eq!(shell_word("My App"), "'My App'");
    assert_eq!(shell_word("it's"), r"'it'\''s'");
    assert_eq!(shell_word(""), "''");
}

/// Writing creates the directory and its missing parents, and every
/// file, with the text planned.
#[test]
fn writes_what_was_planned() {
    let cwd = tempfile::tempdir().unwrap();
    let plan = plan_in(cwd.path(), "work/guestbook", &Kind::Web).unwrap();
    write(&plan).unwrap();
    for file in &plan.files {
        let written = std::fs::read_to_string(plan.directory.join(file.path)).unwrap();
        assert_eq!(written, file.text, "{}", file.path);
    }
}

/// The refusals as a reader sees them.
#[test]
fn rendered_refusals() {
    let cwd = tempfile::tempdir().unwrap();
    let at = |path: &str| cwd.path().join(path);
    std::fs::create_dir_all(at("guestbook/src")).unwrap();
    std::fs::write(at("guestbook/skate.toml"), "").unwrap();
    std::fs::create_dir_all(at("blog/src")).unwrap();
    std::fs::write(at("blog/src/index.sk8"), "").unwrap();
    std::fs::write(at("notes.txt"), "").unwrap();
    let refusals = [
        refusal(cwd.path(), "guestbook", &Kind::Web),
        refusal(cwd.path(), "blog", &Kind::Web),
        refusal(cwd.path(), "notes.txt", &Kind::Web),
        refusal(cwd.path(), "billing", &library("Billing")),
    ];
    let files = skate_diagnostics::Files::new();
    let text: Vec<String> = refusals
        .iter()
        .map(|refusal| {
            skate_diagnostics::render_human(std::slice::from_ref(&**refusal), &files, false)
        })
        .collect();
    insta::assert_snapshot!(text.join("\n"));
}
