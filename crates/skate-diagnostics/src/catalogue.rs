//! The explanations behind diagnostic codes, shown by `skate explain`.
//!
//! Each code has a Markdown file in `codes/` (embedded at build time): a
//! title line `# CODE: title`, what it means, why the rule exists, a
//! wrong and a right example, and how to fix it.
//!
//! A code is never given twice. One that's no longer given loses its
//! page and goes in `codes/retired.toml`, with the date and why; a new
//! code takes the next number in its series that neither a page nor that
//! list holds, and `skate-explain`'s catalogue tests refuse a retired
//! code given again, naming the next free one.
//!
//! A page's example `skate.toml` shows only the tables that matter to
//! its code, leaving out the `[project]` table with `skate = '…'` that
//! every real one has, so the pages don't change with each release (the
//! catalogue's tests supply that table to an example without one). The
//! pages about the version itself ([`VERSION_PAGES`]) write
//! [`CURRENT_MINOR`], `{{current-minor}}`, where the running version
//! goes, and [`explain`] fills it in: every reader of a page (`skate
//! explain`, and the book through it) reads it from there, never from
//! [`CATALOGUE`] directly.

use std::borrow::Cow;

include!(concat!(env!("OUT_DIR"), "/catalogue.rs"));

/// The placeholder a page about the version writes for the running
/// Skate's, as a project names it (`0.4`). It's the only one: no other
/// part of a page changes with the release.
pub const CURRENT_MINOR: &str = "{{current-minor}}";

/// The pages whose subject is the version a project names, the only ones
/// that may write [`CURRENT_MINOR`]: one naming a version this Skate
/// doesn't run, one naming none, and a path dependency naming another.
pub const VERSION_PAGES: [&str; 3] = ["E0717", "E0718", "E0774"];

/// The Markdown explanation of `code`, if it's documented, with the
/// running version filled in for [`CURRENT_MINOR`].
pub fn explain(code: &str) -> Option<Cow<'static, str>> {
    CATALOGUE
        .binary_search_by(|(name, _)| (*name).cmp(code))
        .ok()
        .map(|index| fill_current_minor(CATALOGUE[index].1))
}

/// Who wrote a library's code, and the name its author gave it:
/// `@acme.table/duplicateRoute` is the package `@acme.table`'s
/// `duplicateRoute`, `app/unknownRole` the app's own `unknownRole`.
/// A check written in Skate refuses with one (`refuse` in
/// `@skate.diagnostics`), and the runtime puts who refused in front of
/// the name. `None` for Skate's own codes, which the catalogue explains,
/// and for anything that isn't a code.
pub fn split_library_code(code: &str) -> Option<(&str, &str)> {
    let (owner, name) = code.split_once('/')?;
    let package = owner
        .strip_prefix('@')
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(namespace, package)| !namespace.is_empty() && !package.is_empty());
    let mut chars = name.chars();
    let named = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_alphanumeric());
    ((owner == "app" || package) && named).then_some((owner, name))
}

/// `page` with the running Skate's `MAJOR.MINOR` in place of each
/// [`CURRENT_MINOR`], from this crate's version, which is the
/// workspace's.
pub fn fill_current_minor(page: &'static str) -> Cow<'static, str> {
    if !page.contains(CURRENT_MINOR) {
        return Cow::Borrowed(page);
    }
    let version = env!("CARGO_PKG_VERSION");
    let minor = version.rsplit_once('.').map_or(version, |(minor, _)| minor);
    Cow::Owned(page.replace(CURRENT_MINOR, minor))
}

/// The one-line title of an explanation (its first heading, without the
/// code).
pub fn title(explanation: &str) -> &str {
    let first = explanation.lines().next().unwrap_or("");
    let heading = first.trim_start_matches('#').trim();
    heading.split_once(": ").map_or(heading, |(_, title)| title)
}

/// The code examples in an explanation's `## Wrong` and `## Right`
/// sections: Skate, or for `skate.toml`'s codes, TOML.
pub fn examples(explanation: &str) -> (Option<&str>, Option<&str>) {
    let section = |name: &str| {
        let heading = format!("## {name}\n");
        let start = explanation.find(&heading)? + heading.len();
        let rest = &explanation[start..];
        let fence = rest.find("```")?;
        let open = fence + rest[fence..].find('\n')? + 1;
        let close = rest[open..].find("\n```")?;
        Some(&rest[open..open + close])
    };
    (section("Wrong"), section("Right"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The placeholder is written only on the pages about the version,
    /// each of them writes it, and what `explain` gives has the running
    /// version in its place, never the placeholder.
    #[test]
    fn only_the_version_pages_name_the_current_minor() {
        let writing: Vec<&str> = CATALOGUE
            .iter()
            .filter(|(_, page)| page.contains(CURRENT_MINOR))
            .map(|(code, _)| *code)
            .collect();
        assert_eq!(
            writing, VERSION_PAGES,
            "only the pages about the version a project names write `{CURRENT_MINOR}`; \
             another page's example leaves the `[project]` table out instead"
        );
        let version = env!("CARGO_PKG_VERSION");
        let minor = &version[..version.rfind('.').unwrap()];
        let page = explain("E0717").unwrap();
        assert!(!page.contains("{{"), "{page}");
        assert!(page.contains(&format!("skate = '{minor}'")), "{page}");
        // A page without it is the text as written.
        assert!(matches!(explain("E0704").unwrap(), Cow::Borrowed(_)));
    }
}
