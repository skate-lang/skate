//! The server serves the entrypoint's exported `app`, and refuses the
//! `main` taking a request that it used to call (E0725). Every example,
//! corpus case, starter, doc and Rust-embedded program was moved to
//! `app` by hand, with nothing mechanical to keep them there: a sample
//! copied from an old file would bring the old entry back, and a doc
//! showing it would teach what the server refuses.
//!
//! So every text file in the repository is searched for a web `main`:
//! a `main` declared with a request as its first parameter, or called
//! with one. A file that shows one on purpose (E0725's own cases, its
//! error index page, the changelog saying what changed) is listed below
//! with how many it holds and why, so a stale entry fails as a new one
//! does.

use std::collections::BTreeMap;
use std::path::Path;

/// The files that show a web `main` on purpose, with how many each
/// holds. A page of the current version's docs is under `docs/<minor>/`.
const ON_PURPOSE: &[(&str, usize, &str)] = &[
    ("CHANGELOG.md", 1, "the release note says what is refused"),
    (
        "corpus/features/application/rejects/old_main/src/index.sk8",
        2,
        "E0725's feature case",
    ),
    (
        "corpus/features/application/rejects/old_main/diagnostics.snap",
        2,
        "E0725's feature case",
    ),
    (
        "corpus/features/application/rejects/old_main/tree.snap",
        2,
        "E0725's feature case",
    ),
    (
        "crates/skate-conformance/tests/snapshots/features__the_corpus_lists_its_features.snap",
        1,
        "E0725's feature case, as listed",
    ),
    (
        "corpus/semantic/err/main_returns_result/src/index.sk8",
        1,
        "E0725 for a `main` that gives up",
    ),
    (
        "crates/skate-semantics/tests/snapshots/semantic__err_projects_report_their_mistakes@main_returns_result__src__index.sk8.snap",
        1,
        "E0725 for a `main` that gives up",
    ),
    (
        "crates/skate-diagnostics/codes/E0725.md",
        2,
        "E0725's error index page",
    ),
    (
        "crates/skate-semantics/src/entrypoint.rs",
        4,
        "E0725's tests, and a `main` beside an `app`",
    ),
    (
        "crates/skate-serve/tests/cli.rs",
        1,
        "the server refusing an old `main`",
    ),
    (
        "docs/<minor>/tools/check.md",
        1,
        "names what `skate check` refuses",
    ),
    (
        "crates/skate-conformance/tests/web_main.rs",
        5,
        "the search's own witnesses, below",
    ),
];

/// Folders never searched: build output, installed packages, git's own
/// and the private planning notes, which aren't part of the repository,
/// and a released version's docs, kept as they were released (checked
/// at that version's tag) while the current version's are searched.
fn skipped(path: &Path, root: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let released_docs = path.parent() == Some(&root.join("docs"))
        && name != skate_conformance::read_docs_version()
        && name.split_once('.').is_some_and(|(major, minor)| {
            [major, minor]
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        });
    name.starts_with('.')
        || name == "target"
        || name == "node_modules"
        || path == root.join("docs/planning")
        // What `make fuzz` learns and finds, ignored by git: mutated
        // copies of the corpus, which say anything.
        || path == root.join("fuzz/corpus")
        || path == root.join("fuzz/artifacts")
        || released_docs
}

fn search(folder: &Path, root: &Path, found: &mut BTreeMap<String, usize>) {
    for entry in std::fs::read_dir(folder).expect("a folder") {
        let path = entry.expect("an entry").path();
        if skipped(&path, root) {
            continue;
        }
        if path.is_dir() {
            search(&path, root, found);
            continue;
        }
        // Not text (an image, a database): nothing to read.
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let count = web_mains(&text);
        if count > 0 {
            let relative = path.strip_prefix(root).expect("under the root");
            let relative = relative.to_string_lossy().replace('\\', "/");
            // The current version's docs are listed as `docs/<minor>/`,
            // so a release doesn't move the list.
            let current = format!("docs/{}/", skate_conformance::read_docs_version());
            let relative = match relative.strip_prefix(&current) {
                Some(rest) => format!("docs/<minor>/{rest}"),
                None => relative,
            };
            found.insert(relative, count);
        }
    }
}

/// How many times `text` declares a `main` whose first parameter is a
/// request (`request`, or any name typed `Request`), or calls `main`
/// with `request` or a mock. A `\n` escape counts as a line break, so a
/// program in a Rust string is read as it would be written.
fn web_mains(text: &str) -> usize {
    let text = text.replace("\\n", "\n");
    let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut count = 0;
    for (at, _) in text.match_indices("main") {
        if text[..at].chars().next_back().is_some_and(is_name) {
            continue;
        }
        let rest = text[at + "main".len()..].trim_start();
        let (declared, rest) = match rest.strip_prefix('=') {
            Some(value) if !value.starts_with(['=', '>']) => (true, value.trim_start()),
            _ => (false, rest),
        };
        let Some(parameters) = rest.strip_prefix('(') else {
            continue;
        };
        let parameters = parameters.trim_start();
        let first: String = parameters.chars().take_while(|&c| is_name(c)).collect();
        let typed = parameters[first.len()..].trim_start();
        let web = if declared {
            first == "request"
                || (!first.is_empty()
                    && typed
                        .strip_prefix(':')
                        .is_some_and(|ty| ty.trim_start().starts_with("Request")))
        } else {
            first == "request" || first.starts_with("createMock")
        };
        if web {
            count += 1;
        }
    }
    count
}

#[test]
fn nothing_serves_a_web_main() {
    let root = skate_conformance::root();
    let mut found = BTreeMap::new();
    search(&root, &root, &mut found);
    let mut wrong = Vec::new();
    for (path, &count) in &found {
        match ON_PURPOSE.iter().find(|&&(listed, ..)| listed == path) {
            None => wrong.push(format!("{path}: {count}, and it isn't listed")),
            Some(&(_, listed, _)) if listed != count => {
                wrong.push(format!("{path}: {count}, where `ON_PURPOSE` says {listed}"))
            }
            Some(_) => {}
        }
    }
    for &(path, listed, _) in ON_PURPOSE {
        if !found.contains_key(path) {
            wrong.push(format!("{path}: none, where `ON_PURPOSE` says {listed}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "a `main` taking a request, which the server no longer calls:\n  {}\n\
         Serve an `app` instead (`export constant app = Application.create(onRequest = \
         respond, context = …);`), or, for a file that shows one on purpose, give its \
         count and why in `ON_PURPOSE`.",
        wrong.join("\n  ")
    );
}

/// Each spelling the search is for is found, and the nearest ones it
/// isn't (a script's `main`, a function that merely takes a request,
/// a comparison) are not.
#[test]
fn the_search_tells_a_web_main_from_its_neighbours() {
    for web in [
        "export constant main = (request: Request, response: Response): Response => response;",
        "export constant main = (\n    incoming: Request,\n    response: Response,\n): Response => response;",
        "\"export constant main = (\\n    request: Request,\\n\"",
        "constant main = (req: Request, output: Output): void => {};",
        "main(request, response)",
        "main(createMockRequest(), createMockOutput())",
    ] {
        assert_eq!(web_mains(web), 1, "{web}");
    }
    for other in [
        "export constant main = (): integer => 1;",
        "export constant main = (user: User): string => user.name;",
        "constant respond = (request: Request, response: Response): Response => response;",
        "constant domain = (request: Request): string => request.url.host;",
        "if (main == (request)) {}",
        "main()",
        "a `main` taking a request",
    ] {
        assert_eq!(web_mains(other), 0, "{other}");
    }
}
