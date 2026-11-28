//! The `skate.toml` reference is current: each page the schema writes,
//! `docs/<minor>/tools/skate-toml/<table>.md`, is exactly what
//! `skate_config::reference` writes from `crates/skate-config/src/schema.rs`
//! now, as the standard library's pages are checked against `skate doc`
//! (`std_pages.rs`). A page that differs fails, naming the file, and
//! `make docs` writes them again, by running this test with
//! `UPDATE_GENERATED=1`.
//!
//! The tables the schema doesn't describe have pages written by hand,
//! and each of those gives every key the parser accepts a heading of its
//! own. The pre-commit hook runs this file's tests when a file of
//! `crates/skate-config/src/` is staged.

use std::path::PathBuf;

use skate_config::reference::{list_hand_written_tables, write_reference_pages};
use skate_conformance::{Page, read_docs_version, read_pages, root};

/// The reference's folder, from the repository root.
fn folder() -> String {
    format!("docs/{}/tools/skate-toml", read_docs_version())
}

fn path(name: &str) -> PathBuf {
    root().join(format!("{}/{name}.md", folder()))
}

#[test]
fn every_generated_page_is_current() {
    let update = std::env::var_os("UPDATE_GENERATED").is_some();
    let mut stale = Vec::new();
    for page in write_reference_pages() {
        let file = format!("{}/{}.md", folder(), page.name);
        let committed = std::fs::read_to_string(path(&page.name)).ok();
        if committed.as_deref() == Some(page.text.as_str()) {
            continue;
        }
        if update {
            std::fs::write(path(&page.name), &page.text).unwrap_or_else(|e| panic!("{file}: {e}"));
            println!("wrote {file}");
            continue;
        }
        stale.push(match committed {
            Some(committed) => {
                let line = committed
                    .lines()
                    .zip(page.text.lines())
                    .position(|(committed, written)| committed != written)
                    .unwrap_or_else(|| committed.lines().count().min(page.text.lines().count()))
                    + 1;
                format!(
                    "{file} isn't what crates/skate-config/src/schema.rs describes: it differs \
                     from line {line}. Run `make docs` to write it again, and commit the page \
                     with the schema. (A change made to the page by hand belongs in the \
                     schema's `doc` or `details`.)"
                )
            }
            None => format!(
                "{file} isn't there: run `make docs` to write it, and add \
                 `\"tools/skate-toml/{}\"` to docs/{}/contents.toml.",
                page.name,
                read_docs_version()
            ),
        });
    }
    assert!(stale.is_empty(), "{}", stale.join("\n\n"));
}

/// Every page in the folder is one the schema writes or one of the
/// hand-written tables', so a table the schema drops doesn't leave its
/// page behind, out of date.
#[test]
fn every_page_in_the_folder_is_a_table() {
    let generated: Vec<String> = write_reference_pages()
        .into_iter()
        .map(|p| p.name)
        .collect();
    let written: Vec<&str> = list_hand_written_tables()
        .iter()
        .map(|(name, _)| *name)
        .collect();
    let prefix = "tools/skate-toml/";
    let pages = read_pages();
    for page in pages.iter().filter(|page| page.id.starts_with(prefix)) {
        let name = &page.id[prefix.len()..];
        assert!(
            generated.iter().any(|g| g == name) || written.contains(&name),
            "docs/{}/{}.md is neither a page the schema writes nor a hand-written table's: \
             remove it, or list its table in `skate_config::reference::list_hand_written_tables`.",
            read_docs_version(),
            page.id
        );
    }
}

/// A hand-written table's page gives each key the parser accepts its own
/// heading, whose id is the key, so a key added to the parser needs a
/// line on its page.
#[test]
fn every_hand_written_page_has_every_key() {
    let pages = read_pages();
    for (table, keys) in list_hand_written_tables() {
        let id = format!("tools/skate-toml/{table}");
        let page: &Page = pages.iter().find(|page| page.id == id).unwrap_or_else(|| {
            panic!(
                "`[{table}]` has no page: write docs/{}/{id}.md, a heading for each of its keys, \
                 and list it in contents.toml.",
                read_docs_version()
            )
        });
        let ids: Vec<String> = page
            .list_headings()
            .into_iter()
            .filter_map(|h| h.id)
            .collect();
        for key in keys {
            assert!(
                ids.iter().any(|id| id == key),
                "docs/{}/{id}.md has no heading for `{key}`, a key `[{table}]` accepts: add \
                 `## {key} {{#{key}}}` with what it does.",
                read_docs_version()
            );
        }
    }
}
