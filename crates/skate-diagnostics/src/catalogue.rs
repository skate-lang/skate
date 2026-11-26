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

include!(concat!(env!("OUT_DIR"), "/catalogue.rs"));

/// The Markdown explanation of `code`, if it's documented.
pub fn explain(code: &str) -> Option<&'static str> {
    CATALOGUE
        .binary_search_by(|(name, _)| (*name).cmp(code))
        .ok()
        .map(|index| CATALOGUE[index].1)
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
