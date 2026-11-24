//! The pages of `docs/<minor>/` are the public description of the
//! language, and their examples are part of the description. Nothing
//! checked them: the harness read the one file there was only for its
//! headings, which is how `Id<User>` came to sit in *Errors* and `Logger`
//! in the web runtime's section — neither type exists anywhere.
//!
//! The diagnostic catalogue is the precedent. Every code's **Wrong**
//! example is run and must report that code, every **Right** example must
//! report nothing, and the catalogue has never drifted as a result.
//!
//! Two checks here, because a block can promise two different things:
//!
//! - **Every block parses.** A block with a syntax error is wrong however
//!   it is meant to be read.
//! - **Every type a block names exists**: declared in that block, built
//!   in, or exported by a standard-library file. This is the one that
//!   catches an invented type, and it works on every block.
//!
//! Most blocks are deliberately collages of illustrative lines — a
//! statement with no enclosing function, a name the prose declares
//! elsewhere — so they can't be checked as whole files. Those carry
//! `<!-- fragment: reason -->` in the document; everything else is
//! checked as a file, with standard-library imports supplied below. A
//! marker that isn't needed is itself a failure, as a stale coverage
//! waiver is.
//!
//! A block that shows a whole file of the repository carries `<!--
//! example: path -->` instead, and must be that file exactly: the file is
//! checked and tested where it lives, as the project it belongs to, and
//! this keeps what the document shows from drifting away from it.

use std::collections::HashSet;

use skate_diagnostics::Level;
use skate_semantics::{BUILTIN_TYPES, Program, STD_FILES};
use skate_syntax::SyntaxKind::*;
use skate_syntax::SyntaxNode;

/// The imports a block would open with if it were a file of its own. The
/// document leaves them out, since every example would start the same way.
const PREAMBLE: &str = "\
import @skate.sql [sql, Sql, Database, DatabaseError];
import @skate.html [html, Html];
import @skate.http [Request, Response, HttpError];
import @skate.http.status [Status];
import @skate.errors [DecodeError];
";

/// The document's own vocabulary: types the prose introduces as examples
/// and reuses across sections. A block that uses one without declaring it
/// is a collage, and carries a `fragment` marker; this list is what keeps
/// the type check from mistaking the vocabulary for an invented type.
const EXAMPLE_TYPES: &[&str] = &[
    "User",
    "Admin",
    "Role",
    "Post",
    "Order",
    "Context",
    "NotFound",
    "InvalidId",
    "CreateUserError",
];

/// Types the document names that **do not exist** yet. Each name here is
/// a promise the code doesn't keep, so the list must empty as they are
/// built — `no_pending_type_has_been_built` fails if one of them exists
/// and the entry stays. (`Logger` was the last: logging became the plain
/// `log` function of `@skate.log`, and the document stopped naming it.)
const PENDING_TYPES: &[&str] = &[];

struct Block {
    /// The page it's on, from the repository root, for a failure to name.
    page: String,
    /// 1-based, within the page.
    number: usize,
    line: usize,
    text: String,
    /// The reason it can't be a file, from its `<!-- fragment: … -->`.
    fragment: Option<String>,
    /// The file it shows, from its `<!-- example: … -->`.
    example: Option<String>,
}

fn blocks() -> Vec<Block> {
    // A page `skate doc` writes is checked where its words come from:
    // `skate doc` refuses a file whose doc comments' examples don't
    // check, with the file's exports in scope as `skate check` has them,
    // and its signature blocks are the file's declarations without their
    // bodies. `std_pages.rs` checks that each is what `skate doc` writes.
    let generated: Vec<String> = skate_conformance::list_generated_pages()
        .into_iter()
        .map(|generated| generated.page)
        .collect();
    let mut found = Vec::new();
    for page in skate_conformance::read_pages() {
        if !generated.contains(&page.id) {
            found.extend(page_blocks(&page));
        }
    }
    assert!(found.len() > 5, "the documentation should have examples");
    found
}

/// The ` ```sk8 ` blocks of one page.
fn page_blocks(page: &skate_conformance::Page) -> Vec<Block> {
    fenced_blocks(page, |language| language == "sk8")
}

/// The blocks of every page, in any language, marked as showing a file
/// of the repository: a catalog (` ```text `) is shown exactly as a
/// Skate file is.
fn shown_blocks() -> Vec<Block> {
    skate_conformance::read_pages()
        .iter()
        .flat_map(|page| fenced_blocks(page, |_| true))
        .filter(|block| block.example.is_some())
        .collect()
}

/// The fenced blocks of one page whose language `wanted` takes.
fn fenced_blocks(page: &skate_conformance::Page, wanted: impl Fn(&str) -> bool) -> Vec<Block> {
    let name = format!(
        "docs/{}/{}.md",
        skate_conformance::read_docs_version(),
        page.id
    );
    let lines: Vec<&str> = page.text.lines().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let fence = lines[i].trim_end();
        if !(fence.starts_with("```") && fence.len() > 3 && wanted(&fence[3..])) {
            i += 1;
            continue;
        }
        let marker = |name: &str| {
            lines[..i]
                .iter()
                .rev()
                .find(|l| !l.trim().is_empty())
                .and_then(|l| {
                    l.trim()
                        .strip_prefix(&format!("<!-- {name}:"))
                        .and_then(|rest| rest.strip_suffix("-->"))
                        .map(|said| said.trim().to_string())
                })
        };
        let (fragment, example) = (marker("fragment"), marker("example"));
        let start = i + 1;
        let end = (start..lines.len())
            .find(|&j| lines[j].trim_end() == "```")
            .expect("every fenced block is closed");
        found.push(Block {
            page: name.clone(),
            number: found.len() + 1,
            line: start + 1,
            text: lines[start..end].join("\n") + "\n",
            fragment,
            example,
        });
        i = end + 1;
    }
    found
}

/// The type names a tree uses, and the ones it declares.
fn type_names(root: &SyntaxNode) -> (Vec<String>, HashSet<String>) {
    let name_of = |node: &SyntaxNode| {
        node.children()
            .find(|c| matches!(c.kind(), NAME | NAME_REF))
            .map(|n| n.text().to_string().trim().to_string())
    };
    let used = root
        .descendants()
        .filter(|n| n.kind() == PATH_TYPE)
        .filter_map(|n| name_of(&n))
        .collect();
    let declared = root
        .descendants()
        .filter(|n| n.kind() == TYPE_DECL)
        .filter_map(|n| name_of(&n))
        .collect();
    (used, declared)
}

/// Every type name the standard library declares.
fn std_types() -> HashSet<String> {
    let mut names = HashSet::new();
    for (_, text) in STD_FILES {
        let parse = skate_syntax::parse(text);
        let (_, declared) = type_names(&parse.syntax_node());
        names.extend(declared);
    }
    names
}

#[test]
fn every_example_parses() {
    for block in blocks() {
        let parse = skate_syntax::parse(&block.text);
        assert!(
            parse.errors().is_empty(),
            "{}:{} (example {}) doesn't parse:\n{}\n{:?}",
            block.page,
            block.line,
            block.number,
            block.text,
            parse.errors(),
        );
    }
}

#[test]
fn every_type_an_example_names_exists() {
    let known = std_types();
    for block in blocks() {
        let parse = skate_syntax::parse(&block.text);
        let (used, declared) = type_names(&parse.syntax_node());
        for name in used {
            let exists = declared.contains(&name)
                || known.contains(&name)
                || BUILTIN_TYPES.contains(&name.as_str())
                || EXAMPLE_TYPES.contains(&name.as_str())
                || PENDING_TYPES.contains(&name.as_str())
                // `Self` stands for the type being declared.
                || name == "Self";
            assert!(
                exists,
                "{}:{} (example {}) names the type `{name}`, \
                 which is not declared in the example, built in, or in the \
                 standard library. Either it should exist, or the example \
                 should declare it.",
                block.page, block.line, block.number,
            );
        }
    }
}

#[test]
fn every_whole_file_example_checks() {
    // A file of the repository's own is checked where it lives.
    for block in blocks().into_iter().filter(|b| b.example.is_none()) {
        let mut program = Program::new();
        let source = format!("{PREAMBLE}\n{}", block.text);
        let file = program.add_file("index", "the example", source);
        program.entrypoint = Some(file);
        let analysis = skate_semantics::analyze(&program);
        let problems: Vec<String> = analysis
            .diagnostics
            .iter()
            .filter(|d| d.level == Level::Error)
            .map(|d| format!("{}: {}", d.code, d.message))
            .collect();
        match &block.fragment {
            // A marker that covers nothing is as misleading as a stale
            // coverage waiver: the example is checkable, so check it.
            Some(reason) => assert!(
                !problems.is_empty(),
                "{}:{} (example {}) is marked `<!-- fragment: {reason} -->` \
                 but checks cleanly as a file. Remove the marker.",
                block.page,
                block.line,
                block.number,
            ),
            None => assert!(
                problems.is_empty(),
                "{}:{} (example {}) doesn't check:\n{}\n{}",
                block.page,
                block.line,
                block.number,
                block.text,
                problems.join("\n"),
            ),
        }
    }
}

/// A block marked as showing a file of the repository shows it exactly,
/// so the worked example the document teaches is the one its tests run
/// (`examples/reminders`, in *Timers and shared values*).
#[test]
fn every_file_an_example_shows_is_the_file() {
    let shown = shown_blocks();
    assert!(!shown.is_empty(), "the reminders example is shown");
    for block in shown {
        let path = block.example.as_deref().unwrap_or_default();
        let file =
            std::fs::read_to_string(skate_conformance::root().join(path)).unwrap_or_else(|error| {
                panic!(
                    "{}:{} shows {path}, which can't be read: {error}",
                    block.page, block.line
                )
            });
        assert_eq!(
            block.text, file,
            "{}:{} (example {}) should be {path} as it is",
            block.page, block.line, block.number
        );
    }
}

/// The standard library doesn't have these yet, which is the only reason
/// they're waived. When one is built, its waiver has to go.
#[test]
fn no_pending_type_has_been_built() {
    let known = std_types();
    for name in PENDING_TYPES {
        assert!(
            !known.contains(*name),
            "`{name}` is in the standard library now, so remove it from \
             PENDING_TYPES: the documentation can name it for real.",
        );
    }
}

/// The pages have no section numbers, so `§12` names nothing: a
/// reference to another part of the documentation is a link by page and
/// heading id, which survives a section being added before it.
#[test]
fn no_page_cites_a_section_number() {
    for page in skate_conformance::read_pages() {
        for (number, line) in page.text.lines().enumerate() {
            let cited = line.match_indices('§').any(|(at, sign)| {
                line[at + sign.len()..]
                    .trim_start()
                    .starts_with(|c: char| c.is_ascii_digit())
            });
            assert!(
                !cited,
                "docs/{}/{}.md:{}: `§` and a number names a section, and the pages \
                 aren't numbered. Link to the page and heading instead: \
                 `[*Field defaults*](../language/records.md#field-defaults)`.",
                skate_conformance::read_docs_version(),
                page.id,
                number + 1,
            );
        }
    }
}
