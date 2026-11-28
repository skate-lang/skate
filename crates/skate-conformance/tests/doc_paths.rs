//! No file outside `docs/` names a version's docs folder by its number
//! (`docs/` followed by `MAJOR.MINOR`), apart from those listed in
//! `doc-paths-allowed.txt` with a reason. A comment names a page by its
//! id, as `// describes:` does (`tools/lock-file#tree-hash`), and code
//! that reads the folder finds it with `skate_conformance::find_docs()`:
//! a path names one version's copy, so every release had to move it,
//! and a sed doing that once left lines naming two versions.

use std::collections::BTreeMap;
use std::process::Command;

/// Where the allowed files are listed, from the repository root.
const ALLOWED: &str = "crates/skate-conformance/tests/doc-paths-allowed.txt";

/// The numbers of the lines of `text` that name a versioned docs folder:
/// `docs/` then digits, a dot and digits.
fn find_versioned_paths(text: &str) -> Vec<usize> {
    let names_one = |line: &str| {
        line.match_indices("docs/").any(|(at, _)| {
            let rest = &line[at + "docs/".len()..];
            let major = rest.bytes().take_while(u8::is_ascii_digit).count();
            let rest = &rest[major..];
            major > 0
                && rest
                    .strip_prefix('.')
                    .is_some_and(|minor| minor.starts_with(|c: char| c.is_ascii_digit()))
        })
    };
    text.lines()
        .enumerate()
        .filter(|(_, line)| names_one(line))
        .map(|(index, _)| index + 1)
        .collect()
}

/// The failure for these `path:line`s: what's wrong and how to write
/// each reference instead.
fn describe_versioned_paths(found: &[String]) -> String {
    format!(
        "These name a version's docs folder by its number, which every release has to move:\n  \
         {}\n\
         Name the page by its id, as `// describes:` does: `tools/lock-file`, \
         `tools/lock-file#tree-hash` for a section, `@skate.channel.sk8` for a standard-library \
         file's page, with a word saying what it is (\"the lock file page, `tools/lock-file`\"). \
         Code that reads the folder finds it with `skate_conformance::find_docs()` \
         (`docs/<minor>/` in a comment about it). A file that must name the folder, such as a \
         Markdown link, goes in {ALLOWED} with the reason.",
        found.join("\n  ")
    )
}

/// The allowed files, by path, with their reasons.
fn read_allowed() -> BTreeMap<String, String> {
    let text = std::fs::read_to_string(skate_conformance::root().join(ALLOWED))
        .unwrap_or_else(|error| panic!("{ALLOWED}: {error}"));
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (path, reason) = line
                .split_once(" -- ")
                .unwrap_or_else(|| panic!("{ALLOWED}: `{line}` isn't `<path> -- <reason>`"));
            (path.trim().to_string(), reason.trim().to_string())
        })
        .collect()
}

/// Every file git tracks, from the repository root.
fn list_tracked_files() -> Vec<String> {
    let output = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(skate_conformance::root())
        // A hook, or a tool run from one, may have pointed git elsewhere.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .expect("git runs");
    assert!(output.status.success(), "git ls-files failed");
    String::from_utf8(output.stdout)
        .expect("UTF-8 paths")
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect()
}

#[test]
fn no_file_outside_docs_names_a_versioned_docs_folder() {
    let root = skate_conformance::root();
    let allowed = read_allowed();
    let mut found = Vec::new();
    let mut unused: Vec<&String> = allowed.keys().collect();
    for path in list_tracked_files() {
        if path.starts_with("docs/") {
            continue;
        }
        // Not text (an image, a font): nothing to read.
        let Ok(text) = std::fs::read_to_string(root.join(&path)) else {
            continue;
        };
        let lines = find_versioned_paths(&text);
        if lines.is_empty() {
            continue;
        }
        if allowed.contains_key(&path) {
            unused.retain(|listed| **listed != path);
        } else {
            found.extend(lines.iter().map(|line| format!("{path}:{line}")));
        }
    }
    assert!(found.is_empty(), "{}", describe_versioned_paths(&found));
    assert!(
        unused.is_empty(),
        "{ALLOWED} allows {unused:?}, which name no versioned docs folder now: take them out."
    );
}

/// The check finds a folder named by its number, and not the nearest
/// spellings that name none: a page id, the folder named in words, a
/// version that isn't after `docs/`.
#[test]
fn a_versioned_docs_folder_is_found_and_refused() {
    // Built in pieces, so this file doesn't name one itself.
    let named = concat!("see `docs/0", ".4/tools/lock-file.md`");
    let text = format!(
        "// the lock file page, `tools/lock-file`\n{named}\n\
         // `docs/<minor>/` and `docs/X.Y/`\n// Skate 0.4, docs/site/\n[link](../../{})\n",
        concat!("docs/1", "2.30/index.md")
    );
    assert_eq!(find_versioned_paths(&text), [2, 5]);
    assert_eq!(
        describe_versioned_paths(&["crates/skate-lock/src/lib.rs:3".to_string()]),
        "These name a version's docs folder by its number, which every release has to move:\n  \
         crates/skate-lock/src/lib.rs:3\n\
         Name the page by its id, as `// describes:` does: `tools/lock-file`, \
         `tools/lock-file#tree-hash` for a section, `@skate.channel.sk8` for a standard-library \
         file's page, with a word saying what it is (\"the lock file page, `tools/lock-file`\"). \
         Code that reads the folder finds it with `skate_conformance::find_docs()` \
         (`docs/<minor>/` in a comment about it). A file that must name the folder, such as a \
         Markdown link, goes in crates/skate-conformance/tests/doc-paths-allowed.txt with the \
         reason."
    );
}
