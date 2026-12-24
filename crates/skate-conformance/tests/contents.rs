//! The current version's documentation holds together: `contents.toml`
//! lists every page once and only pages that exist, every standard-library
//! file has its page, every heading has an id of its own, every link
//! between pages reaches a heading that's there, and where a page names
//! the Skate it describes, it names its own version.
//!
//! The site and the one-file book are built from the manifest and the
//! ids, so a page left out of the manifest is a page nobody can reach,
//! and a link to an id that was renamed is a link to nothing. The
//! examples on the pages are checked by `documentation.rs`.

use std::collections::{BTreeMap, BTreeSet};

use skate_conformance::{Page, list_generated_pages, read_contents, read_docs_version, read_pages};
use skate_semantics::STD_FILES;

/// The standard-library pages written by hand, moved from the old single
/// `language.md`. Each is hand-written until its file has a `//!`
/// comment: then `make docs` writes the page at the same address from
/// the file's doc comments, and it comes off this list. The list has to
/// empty. (That a generated page is current is `std_pages.rs`'s check.)
const NOT_YET_GENERATED: &[&str] = &[];

fn name(page: &str) -> String {
    format!("docs/{}/{page}.md", read_docs_version())
}

#[test]
fn the_manifest_is_this_versions() {
    let contents = read_contents();
    assert_eq!(
        contents.skate,
        read_docs_version(),
        "docs/{0}/contents.toml says `skate = \"{1}\"`, but it's the manifest of {0}'s \
         folder: write `skate = \"{0}\"`.",
        read_docs_version(),
        contents.skate,
    );
}

/// What's wrong with `released`, the `released` line of `version`'s
/// manifest, while the workspace is `current`, if anything. The version
/// `main` carries is never released, so it has no line; every older one
/// was, and so is `current` on a release branch, where
/// `current_released` says a patch of it, `X.Y.Z` with `Z` above 0, is
/// being made, so `make release` wrote its day there as a quoted `YYYY-MM-DD`
/// (`@skate.toml`, which the site and the book read it with, refuses a
/// TOML date); a folder newer than `main`'s is for no version yet.
fn check_released(
    version: &str,
    released: Option<&toml::Value>,
    current: &str,
    current_released: bool,
) -> Result<(), String> {
    let file = format!("docs/{version}/contents.toml");
    let order = |v: &str| -> (u32, u32) {
        let (major, minor) = v.split_once('.').expect("a version is MAJOR.MINOR");
        (major.parse().unwrap(), minor.parse().unwrap())
    };
    if order(version) > order(current) {
        return Err(format!(
            "docs/{version}/ is newer than {current}, the version main carries: a version's \
             folder is made by `make release` as main moves to it. Take it out, or move its \
             pages into docs/{current}/."
        ));
    }
    let Some(released) = released else {
        if version == current && !current_released {
            return Ok(());
        }
        if version == current {
            return Err(format!(
                "{file} has no `released` line, but {version} was released: this is a patch \
                 of it. Add `released = 'YYYY-MM-DD'` below `skate = \"{version}\"`, with the \
                 date of CHANGELOG.md's `## {version}` entry."
            ));
        }
        return Err(format!(
            "{file} has no `released` line, but {version} is older than {current}, the \
             version main carries, so it was released: add `released = 'YYYY-MM-DD'` below \
             `skate = \"{version}\"`, with the date of CHANGELOG.md's `## {version}` entry."
        ));
    };
    if version == current && !current_released {
        let released = match released {
            toml::Value::String(text) => format!("'{text}'"),
            other => other.to_string(),
        };
        return Err(format!(
            "{file} says `released = {released}`, but {current} is the version main carries, \
             which isn't released yet: take the line out. `make release` writes it on the day."
        ));
    }
    let written = match released {
        toml::Value::String(text) => text.as_str(),
        toml::Value::Datetime(date) => {
            return Err(format!(
                "{file} says `released = {date}`, a TOML date, which `@skate.toml` doesn't \
                 read: quote it, `released = '{date}'`."
            ));
        }
        other => {
            return Err(format!(
                "{file} says `released = {other}`: write the day {version} was released, \
                 `released = 'YYYY-MM-DD'`."
            ));
        }
    };
    let parts: Vec<&str> = written.split('-').collect();
    let is_day = matches!(parts.as_slice(), [year, month, day]
        if year.len() == 4 && month.len() == 2 && day.len() == 2
            && parts.iter().all(|part| part.bytes().all(|b| b.is_ascii_digit()))
            && (1..=12).contains(&month.parse::<u32>().unwrap())
            && (1..=31).contains(&day.parse::<u32>().unwrap()));
    if !is_day {
        return Err(format!(
            "{file} says `released = '{written}'`, which isn't a day written YYYY-MM-DD: \
             write it as `released = '2026-11-25'` does, with the date of CHANGELOG.md's \
             `## {version}` entry."
        ));
    }
    Ok(())
}

/// Every version's folder under `docs/`, `X.Y` for `docs/X.Y/`, and the
/// `released` line of its manifest.
fn list_versions() -> Vec<(String, Option<toml::Value>)> {
    let docs = skate_conformance::root().join("docs");
    let mut versions = Vec::new();
    for entry in std::fs::read_dir(&docs).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_version = name.split_once('.').is_some_and(|(major, minor)| {
            [major, minor]
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        });
        if !is_version || !entry.path().is_dir() {
            continue;
        }
        let path = entry.path().join("contents.toml");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let mut table: toml::Table =
            toml::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        versions.push((name, table.remove("released")));
    }
    versions.sort_by(|a, b| a.0.cmp(&b.0));
    versions
}

/// The site and the book tell a released version from the one `main`
/// carries by its manifest's `released` line, never by which folder is
/// newest.
#[test]
fn only_released_versions_say_when() {
    let versions = list_versions();
    assert!(
        versions
            .iter()
            .any(|(version, _)| version == read_docs_version()),
        "there's no docs/{}/, the folder of the version main carries.",
        read_docs_version()
    );
    for (version, released) in &versions {
        // A patch, `X.Y.Z` with `Z` above 0, is made on a release
        // branch, after `X.Y.0`.
        let patch = env!("CARGO_PKG_VERSION").rsplit('.').next() != Some("0");
        if let Err(message) = check_released(version, released.as_ref(), read_docs_version(), patch)
        {
            panic!("{message}");
        }
    }
}

/// The check's cases, each beside the nearest one it must tell apart.
#[test]
fn a_released_line_is_required_refused_or_checked_by_version() {
    // Versions before any main carries again, which `make release`'s move
    // to the next one never rewrites.
    let day = |text: &str| Some(toml::Value::String(text.to_string()));
    // An older version with its day, and main's without one: accepted.
    assert_eq!(
        check_released("0.1", day("2026-11-16").as_ref(), "0.2", false),
        Ok(())
    );
    assert_eq!(check_released("0.2", None, "0.2", false), Ok(()));
    // Main's with one: refused.
    assert_eq!(
        check_released("0.2", day("2026-11-25").as_ref(), "0.2", false),
        Err(
            "docs/0.2/contents.toml says `released = '2026-11-25'`, but 0.2 is the version \
             main carries, which isn't released yet: take the line out. `make release` writes \
             it on the day."
                .to_string()
        )
    );
    // The workspace's own version on a release branch, making a patch
    // of it: its day required, as an older one's.
    assert_eq!(
        check_released("0.2", day("2026-11-25").as_ref(), "0.2", true),
        Ok(())
    );
    assert_eq!(
        check_released("0.2", None, "0.2", true),
        Err(
            "docs/0.2/contents.toml has no `released` line, but 0.2 was released: this is a \
             patch of it. Add `released = 'YYYY-MM-DD'` below `skate = \"0.2\"`, with the date \
             of CHANGELOG.md's `## 0.2` entry."
                .to_string()
        )
    );
    // An older one without: required.
    assert_eq!(
        check_released("0.1", None, "0.2", false),
        Err(
            "docs/0.1/contents.toml has no `released` line, but 0.1 is older than 0.2, the \
             version main carries, so it was released: add `released = 'YYYY-MM-DD'` below \
             `skate = \"0.1\"`, with the date of CHANGELOG.md's `## 0.1` entry."
                .to_string()
        )
    );
    // Ordered as numbers: 0.10 is newer than 0.9, not older.
    assert!(check_released("0.9", None, "0.10", false).is_err());
    assert!(check_released("0.10", None, "0.9", false).is_err());
    // Its form: a quoted day, YYYY-MM-DD.
    for wrong in [
        "2026-11-5",
        "26-11-25",
        "2026-13-01",
        "2026-11-25T00:00",
        "yesterday",
    ] {
        assert!(
            check_released("0.1", day(wrong).as_ref(), "0.2", false)
                .is_err_and(|message| message.contains(&format!("'{wrong}'"))),
            "{wrong}"
        );
    }
    let table: toml::Table = toml::from_str("released = 2026-11-16").unwrap();
    assert_eq!(
        check_released("0.1", table.get("released"), "0.2", false),
        Err(
            "docs/0.1/contents.toml says `released = 2026-11-16`, a TOML date, which \
             `@skate.toml` doesn't read: quote it, `released = '2026-11-16'`."
                .to_string()
        )
    );
}

/// What's wrong with `version`'s folder holding a Prism grammar
/// (`has_grammar`), given whether it's `released`, if anything. A
/// released version's pages load the `prism-skate.js` that `make
/// release` froze into its folder, so how its examples look never
/// changes; the version main carries loads the live one from
/// `editors/prism`, so a copy in its folder would be one nothing loads,
/// and would be frozen as it is at the release.
fn check_grammar(version: &str, released: bool, has_grammar: bool) -> Result<(), String> {
    let file = format!("docs/{version}/prism-skate.js");
    match (released, has_grammar) {
        (true, false) => Err(format!(
            "there's no {file}, but {version} is released, so its pages load the grammar it \
             was released with from there: copy it from the release's tag, `git show \
             v{version}.0:editors/prism/prism-skate.js > {file}`."
        )),
        (false, true) => Err(format!(
            "{file} is a released version's grammar, but {version} isn't released, so its \
             pages load the live one from editors/prism: take the file out. `make release` \
             writes it on the day."
        )),
        _ => Ok(()),
    }
}

/// Every released version's folder holds the grammar its pages load,
/// and the one main carries holds none, as `make release` leaves them.
#[test]
fn released_versions_freeze_their_grammar() {
    let docs = skate_conformance::root().join("docs");
    for (version, released) in list_versions() {
        let has_grammar = docs.join(&version).join("prism-skate.js").is_file();
        if let Err(message) = check_grammar(&version, released.is_some(), has_grammar) {
            panic!("{message}");
        }
    }
}

/// The check's cases: each pairing of released and grammar.
#[test]
fn a_grammar_is_required_or_refused_by_release() {
    assert_eq!(check_grammar("0.1", true, true), Ok(()));
    assert_eq!(check_grammar("0.2", false, false), Ok(()));
    assert_eq!(
        check_grammar("0.1", true, false),
        Err(
            "there's no docs/0.1/prism-skate.js, but 0.1 is released, so its pages load the \
             grammar it was released with from there: copy it from the release's tag, `git \
             show v0.1.0:editors/prism/prism-skate.js > docs/0.1/prism-skate.js`."
                .to_string()
        )
    );
    assert_eq!(
        check_grammar("0.2", false, true),
        Err(
            "docs/0.2/prism-skate.js is a released version's grammar, but 0.2 isn't released, \
             so its pages load the live one from editors/prism: take the file out. `make \
             release` writes it on the day."
                .to_string()
        )
    );
}

/// The homepage's `homepage/release.toml`, read: the release it's
/// pinned to, and `tagged = false` while that release isn't tagged yet.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HomepageRelease {
    version: String,
    tagged: Option<bool>,
}

/// What the homepage's `release.toml` (`release`) pins it to, checked
/// against its two `skate.toml` files' `skate` lines (`projects`, by
/// path), the workspace's version and the minor versions released:
/// the file its grammar must be a copy of. A tagged release's is the
/// grammar frozen into its docs folder; one not tagged yet must be the
/// version main carries, and its grammar is the live one, since its
/// folder has none until the release.
fn check_homepage_release(
    release: &str,
    projects: &[(&str, &str)],
    workspace: &str,
    released: &[&str],
) -> Result<String, String> {
    let read: HomepageRelease = toml::from_str(release)
        .map_err(|error| format!("homepage/release.toml doesn't read: {error}"))?;
    let version = read.version;
    let minor = match version.split('.').collect::<Vec<_>>()[..] {
        [major, minor, _] => format!("{major}.{minor}"),
        _ => {
            return Err(format!(
                "homepage/release.toml has `version = '{version}'`, which isn't a release \
                 X.Y.Z."
            ));
        }
    };
    for (path, project) in projects {
        if !project
            .lines()
            .any(|line| line == format!("skate = '{minor}'"))
        {
            return Err(format!(
                "homepage/release.toml names {version}, so {path}'s skate line is `skate = \
                 '{minor}'`: `make release` moves both."
            ));
        }
    }
    match read.tagged {
        Some(true) => Err(
            "homepage/release.toml has `tagged = true`: a tagged release has no `tagged` \
             line, so take it out."
                .to_string(),
        ),
        Some(false) if version != workspace => Err(format!(
            "homepage/release.toml names {version} with `tagged = false`, but the workspace \
             is {workspace}: only the version main carries can be untagged. Write `version = \
             '{workspace}'`, or take the `tagged` line out to pin a tagged release."
        )),
        Some(false) => Ok("editors/prism/prism-skate.js".to_string()),
        None if !released.contains(&minor.as_str()) => Err(format!(
            "homepage/release.toml names {version}, but docs/{minor}/ isn't a released \
             version's folder: the homepage is pinned to a release. Before it's tagged, say so \
             with `tagged = false`."
        )),
        None => Ok(format!("docs/{minor}/prism-skate.js")),
    }
}

/// The homepage (`homepage/`) is pinned to the release its
/// `release.toml` names, and serves that release's files: it can't embed
/// them from outside its own folder, so it keeps copies, which have to
/// be the release's bytes, or the live grammar's before the release is
/// tagged. `make homepage-test` checks the same before it runs the
/// homepage's own tests with the release's programs.
#[test]
fn the_homepage_serves_its_release_s_files() {
    let root = skate_conformance::root();
    let read = |path: &str| {
        std::fs::read(root.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
    };
    let text = |path: &str| String::from_utf8(read(path)).unwrap();
    let versions = list_versions();
    let released: Vec<&str> = versions
        .iter()
        .filter(|(_, released)| released.is_some())
        .map(|(version, _)| version.as_str())
        .collect();
    let projects =
        ["homepage/skate.toml", "homepage/examples/skate.toml"].map(|path| (path, text(path)));
    let projects: Vec<(&str, &str)> = projects
        .iter()
        .map(|(path, text)| (*path, text.as_str()))
        .collect();
    let grammar = check_homepage_release(
        &text("homepage/release.toml"),
        &projects,
        env!("CARGO_PKG_VERSION"),
        &released,
    )
    .unwrap_or_else(|message| panic!("{message}"));
    for (copy, original) in [
        ("homepage/assets/prism-skate.js", grammar),
        ("homepage/assets/prism.js", "docs/site/prism.js".to_string()),
        (
            "homepage/assets/favicon.svg",
            "docs/site/favicon.svg".to_string(),
        ),
    ] {
        assert!(
            read(copy) == read(&original),
            "{copy} differs from {original}, which it's a copy of: `cp {original} {copy}`."
        );
    }
}

/// The check's cases: a tagged release and one not tagged yet, each
/// with the grammar it copies, and the mistakes in each.
#[test]
fn the_homepage_is_pinned_to_a_tag_or_to_main_s_version() {
    let projects = [
        ("homepage/skate.toml", "[project]\nskate = '9.5'\n"),
        ("homepage/examples/skate.toml", "[project]\nskate = '9.5'\n"),
    ];
    let check = |release: &str, workspace: &str, released: &[&str]| {
        check_homepage_release(release, &projects, workspace, released)
    };
    assert_eq!(
        check("version = '9.5.0'\n", "9.6.0", &["9.4", "9.5"]),
        Ok("docs/9.5/prism-skate.js".to_string())
    );
    assert_eq!(
        check("version = '9.5.0'\ntagged = false\n", "9.5.0", &["9.4"]),
        Ok("editors/prism/prism-skate.js".to_string())
    );
    assert_eq!(
        check("version = '9.5.0'\n", "9.5.0", &["9.4"]),
        Err(
            "homepage/release.toml names 9.5.0, but docs/9.5/ isn't a released version's \
             folder: the homepage is pinned to a release. Before it's tagged, say so with \
             `tagged = false`."
                .to_string()
        )
    );
    assert_eq!(
        check(
            "version = '9.5.0'\ntagged = false\n",
            "9.6.0",
            &["9.4", "9.5"]
        ),
        Err(
            "homepage/release.toml names 9.5.0 with `tagged = false`, but the workspace is \
             9.6.0: only the version main carries can be untagged. Write `version = '9.6.0'`, \
             or take the `tagged` line out to pin a tagged release."
                .to_string()
        )
    );
    assert_eq!(
        check("version = '9.5.0'\ntagged = true\n", "9.6.0", &["9.5"]),
        Err(
            "homepage/release.toml has `tagged = true`: a tagged release has no `tagged` line, \
             so take it out."
                .to_string()
        )
    );
    assert_eq!(
        check("version = '9.4.0'\n", "9.5.0", &["9.4"]),
        Err(
            "homepage/release.toml names 9.4.0, so homepage/skate.toml's skate line is `skate \
             = '9.4'`: `make release` moves both."
                .to_string()
        )
    );
    let examples_behind = [
        projects[0],
        ("homepage/examples/skate.toml", "[project]\nskate = '9.4'\n"),
    ];
    assert_eq!(
        check_homepage_release(
            "version = '9.5.0'\ntagged = false\n",
            &examples_behind,
            "9.5.0",
            &[]
        ),
        Err(
            "homepage/release.toml names 9.5.0, so homepage/examples/skate.toml's skate line \
             is `skate = '9.5'`: `make release` moves both."
                .to_string()
        )
    );
}

#[test]
fn every_page_is_listed_once_and_every_listed_page_exists() {
    let contents = read_contents();
    let files: BTreeSet<String> = skate_conformance::list_page_files().into_iter().collect();
    let mut seen = BTreeSet::new();
    for page in contents.list_pages() {
        assert!(
            seen.insert(page),
            "contents.toml lists `{page}` twice: a page has one place in the contents."
        );
        if contents.is_unwritten(page) {
            assert!(
                !files.contains(page),
                "{} exists, so take `{page}` off contents.toml's `unwritten` list.",
                name(page)
            );
        } else {
            assert!(
                files.contains(page),
                "contents.toml lists `{page}`, but there's no {}. Write it, or add \
                 `\"{page}\"` to `unwritten` if it has its place before it's written.",
                name(page)
            );
        }
    }
    for page in &contents.unwritten {
        assert!(
            seen.contains(page.as_str()),
            "`{page}` is in contents.toml's `unwritten` list but in no part: give it \
             its place in a group's `pages`, or take it off the list."
        );
    }
    for file in &files {
        assert!(
            seen.contains(file.as_str()),
            "{} isn't in contents.toml, so nothing leads to it: add `\"{file}\"` to the \
             `pages` of the group it belongs in.",
            name(file)
        );
    }
}

#[test]
fn every_standard_library_file_has_one_page() {
    let contents = read_contents();
    let part = contents
        .parts
        .iter()
        .find(|part| part.id == "std")
        .expect("contents.toml has the standard library's part, `id = \"std\"`");
    let listed: Vec<&str> = part
        .groups
        .iter()
        .flat_map(|group| group.pages.iter().map(String::as_str))
        .collect();
    for (file, _) in STD_FILES {
        let page = format!(
            "std/{}",
            skate_semantics::locate_std_file(file).expect("a std file is under `@skate`")
        );
        let count = listed.iter().filter(|listed| **listed == page).count();
        assert_eq!(
            count, 1,
            "`{file}` should have one page in contents.toml's standard library, \
             `\"{page}\"`, in the group its subject belongs to."
        );
    }
    for page in listed {
        let file = format!(
            "@skate.{}",
            page.trim_start_matches("std/").replace('/', ".")
        );
        assert!(
            STD_FILES.iter().any(|(name, _)| *name == file),
            "contents.toml's standard library lists `{page}`, but there's no `{file}`."
        );
    }
}

#[test]
fn every_hand_written_std_page_waits_to_be_generated() {
    let written: Vec<String> = read_pages()
        .into_iter()
        .map(|page| page.id)
        .filter(|id| id.starts_with("std/"))
        .collect();
    let generated = list_generated_pages();
    for page in &written {
        assert!(
            NOT_YET_GENERATED.contains(&page.as_str())
                || generated.iter().any(|generated| &generated.page == page),
            "{} is written by hand, so it's on NOT_YET_GENERATED until its file has a \
             `//!` comment and `make docs` writes it.",
            name(page)
        );
    }
    for page in NOT_YET_GENERATED {
        assert!(
            written.iter().any(|written| written == page),
            "`{page}` is on NOT_YET_GENERATED but isn't a written page: take it off."
        );
        if let Some(generated) = generated.iter().find(|generated| generated.page == *page) {
            panic!(
                "{} has a `//!` comment now, so `make docs` writes {} from it: take \
                 `\"{page}\"` off NOT_YET_GENERATED in {}, and run `make docs`.",
                generated.source,
                name(page),
                file!(),
            );
        }
    }
}

#[test]
fn every_heading_has_an_id_of_its_own() {
    for page in read_pages() {
        let headings = page.list_headings();
        let titles: Vec<_> = headings.iter().filter(|h| h.level == 1).collect();
        assert!(
            titles.len() == 1 && headings[0].level == 1,
            "{} should start with its title, one `#` heading, and have no other: \
             the next level down is `##`.",
            name(&page.id)
        );
        let mut seen = BTreeMap::new();
        for heading in headings.iter().filter(|h| h.level > 1) {
            let Some(id) = &heading.id else {
                panic!(
                    "{}:{}: `{}` has no id, so nothing can link to it. Write one after \
                     it, lowercase words joined by `-`: `{} {{#{}}}`.",
                    name(&page.id),
                    heading.line,
                    heading.text,
                    heading.text,
                    heading.text.to_lowercase().replace(' ', "-"),
                )
            };
            if let Some(line) = seen.insert(id.clone(), heading.line) {
                panic!(
                    "{}:{}: `{{#{id}}}` is the id of line {line}'s heading too. An id \
                     names one heading of its page: give this one another.",
                    name(&page.id),
                    heading.line,
                );
            }
        }
    }
}

#[test]
fn every_link_between_pages_reaches_a_heading() {
    let pages = read_pages();
    let ids: BTreeMap<&str, BTreeSet<String>> = pages
        .iter()
        .map(|page| {
            let ids = page.list_headings().into_iter().filter_map(|h| h.id);
            (page.id.as_str(), ids.collect())
        })
        .collect();
    let mut checked = 0;
    for page in &pages {
        for (line, target) in list_links(page) {
            let (path, fragment) = target.split_once('#').unwrap_or((&target, ""));
            let reached = if path.is_empty() {
                Some(page.id.clone())
            } else {
                resolve_link(&page.id, path)
            };
            let Some(reached) = reached else {
                panic!(
                    "{}:{line}: `{target}` isn't a page of this version: a link between \
                     pages names another page's `.md` file, by its path from this one.",
                    name(&page.id)
                );
            };
            let Some(headings) = ids.get(reached.as_str()) else {
                panic!(
                    "{}:{line}: `{target}` names `{reached}`, which contents.toml \
                     doesn't list as a written page.",
                    name(&page.id)
                );
            };
            assert!(
                fragment.is_empty() || headings.contains(fragment),
                "{}:{line}: `{target}` names `#{fragment}`, but {} has no heading with \
                 that id. Its ids: {}.",
                name(&page.id),
                name(&reached),
                headings.iter().cloned().collect::<Vec<_>>().join(", "),
            );
            checked += 1;
        }
    }
    assert!(
        checked > 50,
        "the pages link to each other: {checked} links found"
    );
}

/// The page a link from `from` reaches, by its id: `../std/http.md` from
/// `language/records` is `std/http`. `None` when it isn't a `.md` file
/// inside the version's folder.
fn resolve_link(from: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in path.strip_suffix(".md")?.split('/') {
        match part {
            ".." => {
                parts.pop()?;
            }
            "." => {}
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// The targets of a page's Markdown links that go to another page or a
/// heading, with their lines: not a link to a website, and not anything in
/// a code block or a code span, which is code.
fn list_links(page: &Page) -> Vec<(usize, String)> {
    let mut links = Vec::new();
    let mut fenced = false;
    for (number, line) in page.text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut code = false;
        let mut rest = line;
        while let Some(at) = rest.find(['`', ']']) {
            let (found, after) = (rest.as_bytes()[at], &rest[at + 1..]);
            rest = after;
            if found == b'`' {
                code = !code;
                continue;
            }
            let Some(target) = after.strip_prefix('(') else {
                continue;
            };
            // A destination may hold balanced parentheses, as CommonMark
            // allows: a hook's id is `@add(Duration,Duration)`.
            let mut depth = 0;
            let Some(end) = target.find(|c| match c {
                '(' => {
                    depth += 1;
                    false
                }
                ')' if depth > 0 => {
                    depth -= 1;
                    false
                }
                ')' => true,
                _ => false,
            }) else {
                continue;
            };
            let target = &target[..end];
            if code || target.contains("://") || target.starts_with("mailto:") {
                continue;
            }
            links.push((number + 1, target.to_string()));
        }
    }
    links
}

/// A page read in a sequence gets its previous and next links from
/// contents.toml, so one it writes itself could disagree with the list.
#[test]
fn no_page_in_a_sequence_writes_its_own_next_link() {
    let contents = read_contents();
    let sequence = contents.list_sequence_pages();
    assert!(
        sequence.contains(&"learn/first-app/hello"),
        "Your first app is read in order"
    );
    for page in read_pages() {
        if !sequence.contains(&page.id.as_str()) {
            continue;
        }
        for (number, line) in page.text.lines().enumerate() {
            assert!(
                !line.contains("Next: ["),
                "docs/{}/{}.md:{}: `{page}` is read in a sequence, so the site links it to the \
                 page after it from contents.toml: take out its own \"Next:\" link.",
                read_docs_version(),
                page.id,
                number + 1,
                page = page.id,
            );
        }
    }
}

/// Where a file names a Skate version, `found` (`0.2`, or `0.2.0` for a
/// whole release), on line `line`, written after `form`.
#[derive(Debug, PartialEq)]
struct NamedVersion {
    line: usize,
    form: &'static str,
    after: &'static str,
    found: String,
}

/// The ways a page names the version it describes, each of which `make
/// release` moves forward in the folder it copies (`tools/release.sh`),
/// with the text after the number and whether it's a whole release:
///
/// - `skate = 'X.Y'`, a `skate.toml`'s minimum. An example of a project
///   written for an older Skate would rightly name that one, but no page
///   shows one, and the release moves every one forward, so each must be
///   the version's own until a page needs otherwise;
/// - `"skate": "X.Y"`, the same in JSON, as a lock records it;
/// - `skate X.Y.0` or `Skate X.Y.0`, a whole release, as `skate
///   --version` prints it: the workspace's own;
/// - `version X.Y`, as the introduction says which version it describes;
/// - `skate-X.Y.0.vsix`, the VS Code extension's package, which carries
///   the version of the Skate it comes with.
///
/// History is written `Skate 0.2`, without the patch number ("Skate 0.2
/// made `[files]` strict"), and isn't looked at, nor is a package's own
/// version, which has three numbers (`version = '1.4.0'`). No page shows
/// a diagnostic or a changelog entry naming another version; one that
/// does writes it as history, or its form is left out here with the
/// reason.
const VERSION_FORMS: &[(&str, &str, bool)] = &[
    ("skate = '", "'", false),
    ("skate = \"", "\"", false),
    ("\"skate\": \"", "\"", false),
    ("skate ", "", true),
    ("Skate ", "", true),
    ("version ", "", false),
    ("skate-", ".vsix", true),
];

/// The version at the start of `text`: `0.3`, or with `whole`, `0.3.0`.
/// Another digit, or a dot and a digit, after it means it's a different
/// number, so `0.30` isn't `0.3` and `0.3.0` isn't a `version 0.3`.
fn read_version(text: &str, whole: bool) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut end = 0;
    for part in 0..if whole { 3 } else { 2 } {
        if part > 0 {
            if bytes.get(end) != Some(&b'.') {
                return None;
            }
            end += 1;
        }
        let start = end;
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
        if end == start {
            return None;
        }
    }
    let more = bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit);
    (!more).then(|| &text[..end])
}

/// Every place in `text` that names a Skate version in one of
/// [`VERSION_FORMS`].
fn find_versions(text: &str) -> Vec<NamedVersion> {
    let mut named = Vec::new();
    for (number, line) in text.lines().enumerate() {
        for &(form, after, whole) in VERSION_FORMS {
            for (at, _) in line.match_indices(form) {
                // The form starts a word: `tree-sitter-skate 0.1` is a
                // package's version, and `subversion 1.2` something else's.
                let previous = line[..at].chars().next_back();
                if previous.is_some_and(|c| c.is_alphanumeric() || "-_.@".contains(c)) {
                    continue;
                }
                let rest = &line[at + form.len()..];
                let Some(found) = read_version(rest, whole) else {
                    continue;
                };
                if rest[found.len()..].starts_with(after) {
                    named.push(NamedVersion {
                        line: number + 1,
                        form,
                        after,
                        found: found.to_string(),
                    });
                }
            }
        }
    }
    named
}

/// What's wrong with the versions that `text`, the file `file` in
/// `version`'s folder, names while the workspace is at `release`
/// (`0.3.0`).
fn check_versions(file: &str, text: &str, version: &str, release: &str) -> Vec<String> {
    find_versions(text)
        .into_iter()
        .filter_map(|named| {
            let whole = named.found.matches('.').count() == 2;
            let own = if whole { release } else { version };
            if named.found == own {
                return None;
            }
            let history = if whole {
                named.found.rsplit_once('.').unwrap().0
            } else {
                named.found.as_str()
            };
            Some(format!(
                "{file}:{}: `{form}{found}{after}` names Skate {found}, but this is {version}'s \
                 folder, which `make release` copies forward for the next version: write \
                 `{form}{own}{after}`. (An older version, as history, is written `Skate {history}`.)",
                named.line,
                form = named.form,
                after = named.after,
                found = named.found,
            ))
        })
        .collect()
}

/// The current version's folder names no other version where it means
/// its own, so a copy `make release` made can't go on describing the
/// version before it.
#[test]
fn the_docs_name_only_their_own_version() {
    let folder = skate_conformance::find_docs();
    let version = read_docs_version();
    let mut problems = Vec::new();
    let mut stack = vec![folder.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let file = format!(
                "docs/{version}/{}",
                path.strip_prefix(&folder).unwrap().display()
            );
            problems.extend(check_versions(
                &file,
                &text,
                version,
                env!("CARGO_PKG_VERSION"),
            ));
        }
    }
    problems.sort();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The check's cases: each form with the version's own number passes,
/// and with the one before it, or one that starts the same, fails.
#[test]
fn a_page_naming_another_version_is_refused() {
    // Versions before any main carries again, which `make release`'s
    // move to the next one never rewrites, as it would the version it
    // moves from.
    let check = |text: &str| check_versions("page.md", text, "0.2", "0.2.0");
    for right in [
        "[project]\nskate = '0.2'\n",
        "skate = \"0.2\"",
        "      \"skate\": \"0.2\",",
        "prints `skate 0.2.0`, and",
        "Releasing Skate 0.2.0 today",
        "these pages describe version 0.2. Before 1.0,",
        "This writes `skate-0.2.0.vsix`.",
        // History, a package's version, another program's file and
        // numbers that aren't a version.
        "**Skate 0.1 made `[files]` strict**",
        "written by Skate 0.1; this Skate reads only 2.",
        "version = '1.4.0'",
        "This writes `skate-run-0.1.0.tar.gz`.",
        "has version `6`, and version 1 keeps serving",
    ] {
        assert_eq!(check(right), Vec::<String>::new(), "{right}");
    }
    for (wrong, line) in [
        ("[project]\nskate = '0.1'\n", 2),
        ("skate = \"0.20\"", 1),
        ("      \"skate\": \"0.1\",", 1),
        ("prints `skate 0.1.0`, and", 1),
        ("prints `skate 0.2.1`, and", 1),
        ("Releasing Skate 0.1.0 today", 1),
        ("these pages describe version 0.1. Before 1.0,", 1),
        ("This writes `skate-0.1.0.vsix`.", 1),
        ("install skate-0.2.1.vsix", 1),
    ] {
        let problems = check(wrong);
        assert_eq!(problems.len(), 1, "{wrong}: {problems:?}");
        assert!(
            problems[0].starts_with(&format!("page.md:{line}: ")),
            "{}",
            problems[0]
        );
    }
    assert_eq!(
        check("prints `skate 0.1.0`."),
        [
            "page.md:1: `skate 0.1.0` names Skate 0.1.0, but this is 0.2's folder, which \
             `make release` copies forward for the next version: write `skate 0.2.0`. (An \
             older version, as history, is written `Skate 0.1`.)"
        ]
    );
    // A quoted form is quoted whole in the message, and in its fix.
    assert_eq!(
        check("\n      \"skate\": \"0.1\","),
        [
            "page.md:2: `\"skate\": \"0.1\"` names Skate 0.1, but this is 0.2's folder, which \
             `make release` copies forward for the next version: write `\"skate\": \"0.2\"`. \
             (An older version, as history, is written `Skate 0.1`.)"
        ]
    );
}
