//! The standard-library pages `skate doc` writes are current: for every
//! file with a `//!` comment, `docs/<minor>/std/<file>.md` is exactly
//! what `skate doc` writes from it now, as a file's layout is checked
//! against what the formatter writes. Nothing writes the pages behind
//! the author's back: a page that differs fails, naming the file, and
//! `make docs` writes them again.
//!
//! The pre-commit hook runs this file's tests when a file under
//! `packages/skate/` is staged. A file with no `//!` keeps its
//! hand-written page, which `contents.rs` checks.

use skate_conformance::{GeneratedPage, list_generated_pages, read_docs_version, root};

#[test]
fn every_generated_page_is_current() {
    for generated in list_generated_pages() {
        let source = std::fs::read_to_string(root().join(&generated.source))
            .unwrap_or_else(|error| panic!("{}: {error}", generated.source));
        let committed = std::fs::read_to_string(root().join(page_path(&generated))).ok();
        if let Err(message) = compare_page(&generated, &source, committed.as_deref()) {
            panic!("{message}");
        }
    }
}

/// `docs/0.3/std/toml.md`, from the repository root.
fn page_path(generated: &GeneratedPage) -> String {
    format!("docs/{}/{}.md", read_docs_version(), generated.page)
}

/// Whether `committed`, the page as it is (`None` when there's none), is
/// what `skate doc` writes from `source`; what to do when it isn't.
fn compare_page(
    generated: &GeneratedPage,
    source: &str,
    committed: Option<&str>,
) -> Result<(), String> {
    let page = page_path(generated);
    let written = skate_doc::render_page(generated.module, &generated.source, source, 1).map_err(
        |refusal| {
            let problems = match refusal {
                skate_doc::Refusal::UnknownName(message) => message,
                skate_doc::Refusal::Problems { files, diagnostics } => {
                    skate_diagnostics::render_human(&diagnostics, &files, false)
                }
            };
            format!(
                "`skate doc` can't write {page} from {}:\n\n{problems}Fix them, then run \
                 `make docs`.",
                generated.source
            )
        },
    )?;
    match committed {
        Some(committed) if committed == written => Ok(()),
        Some(committed) => {
            let line = committed
                .lines()
                .zip(written.lines())
                .position(|(committed, written)| committed != written)
                .unwrap_or_else(|| committed.lines().count().min(written.lines().count()))
                + 1;
            Err(format!(
                "{page} isn't what `skate doc` writes from {}: it differs from line {line}. \
                 Run `make docs` to write it again, and commit the page with the file. (A \
                 change made to the page by hand belongs in the file's doc comments.)",
                generated.source
            ))
        }
        None => Err(format!(
            "{} has a `//!` comment, so its page is {page}, which isn't there: run `make \
             docs` to write it, and add `\"{}\"` to docs/{}/contents.toml if it isn't listed.",
            generated.source,
            generated.page,
            read_docs_version(),
        )),
    }
}

/// The check's three answers, for a file standing in for `@skate.qr`:
/// a current page, one that differs, and none.
#[test]
fn a_stale_or_missing_page_says_to_run_make_docs() {
    let generated = GeneratedPage {
        module: "@skate.qr",
        page: "std/qr".to_string(),
        source: "packages/skate/qr.sk8".to_string(),
    };
    let source = std::fs::read_to_string(root().join("crates/skate-doc/tests/fixtures/badges.sk8"))
        .expect("the fixture");
    let page = skate_doc::render_page("@skate.qr", "packages/skate/qr.sk8", &source, 1)
        .expect("the fixture's page");
    assert_eq!(compare_page(&generated, &source, Some(&page)), Ok(()));

    let edited = page.replacen("The badge as text", "The badge, as text", 1);
    assert_eq!(
        compare_page(&generated, &source, Some(&edited)),
        Err(format!(
            "docs/{0}/std/qr.md isn't what `skate doc` writes from packages/skate/qr.sk8: it \
             differs from line 71. Run `make docs` to write it again, and commit the page with \
             the file. (A change made to the page by hand belongs in the file's doc comments.)",
            read_docs_version()
        ))
    );
    assert_eq!(page.lines().nth(70), Some("The badge as text, `[new]`."));

    assert_eq!(
        compare_page(&generated, &source, None),
        Err(format!(
            "packages/skate/qr.sk8 has a `//!` comment, so its page is docs/{0}/std/qr.md, which \
             isn't there: run `make docs` to write it, and add `\"std/qr\"` to \
             docs/{0}/contents.toml if it isn't listed.",
            read_docs_version()
        ))
    );

    let broken = source.replacen("see [Badge.draw]", "see [Badge.drew]", 1);
    let refused = compare_page(&generated, &broken, Some(&page)).unwrap_err();
    let expected = format!(
        "`skate doc` can't write docs/{}/std/qr.md from packages/skate/qr.sk8:\n\n\
         error[L0012]: this doc comment links to `Badge.drew`",
        read_docs_version()
    );
    assert!(refused.starts_with(&expected), "{refused}");
    assert!(
        refused.ends_with("Fix them, then run `make docs`."),
        "{refused}"
    );
}
