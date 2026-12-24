//! The explanations behind diagnostic codes, shown by `skate explain`.
//!
//! Each code has a Markdown file in `codes/` (embedded at build time): a
//! title line `# CODE: title`, what it means, why the rule exists, a
//! wrong and a right example, and how to fix it.
//!
//! A code is never given twice. One that's no longer given loses its
//! page and goes in `codes/retired.toml`, with the date and why; a new
//! code takes the next number in its series that neither a page nor that
//! list holds, and `skate-explain`'s error index tests refuse a retired
//! code given again, naming the next free one.
//!
//! A page's example `skate.toml` shows only the tables that matter to
//! its code, leaving out the `[project]` table with `skate = '…'` that
//! every real one has, so the pages don't change with each release (the
//! error index's tests supply that table to an example without one). The
//! pages about the version itself ([`VERSION_PAGES`]) write
//! [`CURRENT_MINOR`], `{{current-minor}}`, where the running version
//! goes, and [`explain`] fills it in: every reader of a page (`skate
//! explain`, and the book through it) reads it from there, never from
//! [`ERROR_INDEX`] directly.

use std::borrow::Cow;

include!(concat!(env!("OUT_DIR"), "/error_index.rs"));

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
    ERROR_INDEX
        .binary_search_by(|(name, _)| (*name).cmp(code))
        .ok()
        .map(|index| fill_current_minor(ERROR_INDEX[index].1))
}

/// Who wrote a library's code, and the name its author gave it:
/// `@acme.table/duplicateRoute` is the package `@acme.table`'s
/// `duplicateRoute`, `app/unknownRole` the app's own `unknownRole`.
/// A check written in Skate refuses with one (`refuse` in
/// `@skate.diagnostics`), and the runtime puts who refused in front of
/// the name. `None` for Skate's own codes, which the error index explains,
/// and for anything that isn't a code.
pub fn split_library_code(code: &str) -> Option<(&str, &str)> {
    let (owner, name) = code.split_once('/')?;
    let package = owner
        .strip_prefix('@')
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(namespace, package)| !namespace.is_empty() && !package.is_empty());
    ((owner == "app" || package) && is_library_name(name)).then_some((owner, name))
}

/// Whether `name` can be the part of a library's code its author
/// writes: a letter, then letters, digits, `-` and `_`, at most 64 of
/// them. That keeps it one word to type after `skate explain` and
/// keeps it from carrying a `/` that would make it pass for another
/// package's. Its casing is the author's: lowerCamelCase
/// (`duplicateRoute`) is the convention, as for names in Skate code,
/// and `duplicate_route` is as good a code.
pub fn is_library_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && name.len() <= 64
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

    /// A code's name is one word in the author's own casing: what the
    /// prefix and `skate explain` need, and no more.
    #[test]
    fn a_library_name_is_one_word_in_any_casing() {
        for name in [
            "duplicateRoute",
            "duplicate_route",
            "duplicate-route",
            "DuplicateRoute",
            "E0304",
            "route2",
        ] {
            assert!(is_library_name(name), "{name}");
        }
        for name in [
            "",
            "2fast",
            "_route",
            "@acme.table/duplicateRoute",
            "two words",
            "dup.route",
            "naïve",
            &"a".repeat(65),
        ] {
            assert!(!is_library_name(name), "{name}");
        }
        assert_eq!(
            split_library_code("app/duplicate_route"),
            Some(("app", "duplicate_route"))
        );
        assert_eq!(split_library_code("app/two words"), None);
    }

    /// The placeholder is written only on the pages about the version,
    /// each of them writes it, and what `explain` gives has the running
    /// version in its place, never the placeholder.
    #[test]
    fn only_the_version_pages_name_the_current_minor() {
        let writing: Vec<&str> = ERROR_INDEX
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
