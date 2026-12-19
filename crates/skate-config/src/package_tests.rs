use std::time::Duration;

use skate_diagnostics::{Files, render_human};

use crate::{Config, FILE_NAME, Source, Version, normalize_path, parse};

/// Reads `text` for a test of the package settings: leaving out
/// `[project] skate` (E0718) is `tests.rs`'s to test.
fn check(text: &str) -> (Config, String) {
    let mut files = Files::new();
    let file = files.add(FILE_NAME, text);
    let (config, mut diagnostics) = parse(text, file);
    diagnostics.retain(|d| d.code != "E0718");
    (config, render_human(&diagnostics, &files, false))
}

/// `[package]` makes a library; `[dependencies]` names a git source and
/// one exact version or commit, with the capabilities granted;
/// `[packages]` sets the minimum release age, 7 days by default.
// describes: "tools/skate-toml/package", "tools/skate-toml/dependencies", "tools/skate-toml/packages"
#[test]
fn packages_and_dependencies_are_read() {
    let (config, problems) = check(concat!(
        "[package]\nname = '@acme.billing'\nversion = '0.4.2'\n",
        "exports = ['index', 'lib.money']\ncapabilities = ['network']\n\n",
        "[dependencies]\n",
        "'@acme.tax' = { git = 'https://example.com/acme/tax.git', version = '1.4.0', allow = ['network', 'files'] }\n",
        "'@acme.log' = { git = 'git@example.com:acme/log.git', commit = '0123456789abcdef0123456789abcdef01234567' }\n\n",
        "[packages]\nminimumReleaseAge = '3d'\n",
    ));
    assert_eq!(problems, "");
    let package = config.package.expect("a package");
    assert_eq!(package.name, "@acme.billing");
    assert_eq!(package.version.to_string(), "0.4.2");
    assert_eq!(package.exports, ["index", "lib.money"]);
    assert_eq!(package.capabilities, ["network"]);
    let found: Vec<(String, String, Vec<String>)> = config
        .dependencies
        .iter()
        .map(|d| {
            let (_, at) = d.git().expect("a git dependency");
            (d.name.clone(), at.to_string(), d.allow.clone())
        })
        .collect();
    assert_eq!(
        found,
        [
            (
                "@acme.tax".to_string(),
                "1.4.0".to_string(),
                vec!["network".to_string(), "files".to_string()]
            ),
            (
                "@acme.log".to_string(),
                "commit 0123456789abcdef0123456789abcdef01234567".to_string(),
                vec![]
            ),
        ]
    );
    assert_eq!(
        config.package_policy.minimum_release_age,
        Duration::from_secs(3 * 86_400)
    );
    let (defaults, _) = check("");
    assert!(defaults.package.is_none());
    assert_eq!(
        defaults.package_policy.minimum_release_age,
        Duration::from_secs(7 * 86_400)
    );
}

/// `minimumReleaseAge = '0s'` accepts a version of any age, as its error's
/// help says to write: unlike the runtime's durations, which wait or keep
/// something, an age of nothing means something.
// describes: "tools/skate-toml/packages#minimumReleaseAge"
#[test]
fn a_minimum_release_age_of_nothing_accepts_any_age() {
    let (config, problems) = check("[packages]\nminimumReleaseAge = '0s'\n");
    assert_eq!(problems, "");
    assert_eq!(config.package_policy.minimum_release_age, Duration::ZERO);
    let (_, problems) = check("[packages]\nminimumReleaseAge = '-1d'\n");
    assert!(
        problems.contains("packages.minimumReleaseAge"),
        "{problems}"
    );
}

/// A commit is named by its whole id: 40 digits, or 64 from a SHA-256
/// repository, and no length beside or between them.
// describes: "tools/skate-toml/dependencies#commit"
#[test]
fn a_commit_is_40_or_64_digits() {
    for length in [39, 40, 41, 63, 64, 65] {
        let id = "a1".repeat(33)[..length].to_string();
        let (_, problems) = check(&format!(
            "[dependencies]\n'@acme.tax' = {{ git = 'https://x.test/t.git', commit = '{id}' }}\n"
        ));
        let whole = length == 40 || length == 64;
        assert_eq!(problems.is_empty(), whole, "{length} digits");
    }
    assert!(!crate::is_commit_id(&"g".repeat(64)));
}

/// Each mistake gets its own message: a range instead of a version, the
/// standard library as a dependency, no source, a branch for a commit, an
/// unknown capability, a package without exports, and `@skate` as a
/// package's scope.
// describes: "tools/skate-toml/package", "tools/skate-toml/dependencies"
#[test]
fn package_mistakes_are_refused() {
    for (text, message) in [
        (
            "[dependencies]\n'@acme.tax' = { git = 'https://x.test/t.git', version = '^1.4' }\n",
            "a dependency's `version` is one exact version",
        ),
        (
            "[dependencies]\n'@skate.http' = { git = 'https://x.test/t.git', version = '1.0.0' }\n",
            "`@skate.http` is part of the standard library",
        ),
        (
            "[dependencies]\n'@acme.tax' = { version = '1.0.0' }\n",
            "`@acme.tax` has no `git` or `path` source",
        ),
        (
            "[dependencies]\n'@acme.tax' = { git = 'https://x.test/t.git', commit = 'main' }\n",
            "`commit` is a full commit, 40 hexadecimal digits (64 in a SHA-256 repository)",
        ),
        (
            "[dependencies]\n'@acme.tax' = { git = 'https://x.test/t.git', version = '1.0.0', allow = ['clock'] }\n",
            "`allow` lists capabilities",
        ),
        (
            "[package]\nname = '@acme.billing'\nversion = '1.0.0'\nexports = []\n",
            "a package exports at least one file",
        ),
        (
            "[package]\nname = '@skate.money'\nversion = '1.0.0'\nexports = ['index']\n",
            "`@skate` is the standard library's",
        ),
    ] {
        let (_, problems) = check(text);
        assert!(problems.contains(message), "{text}\n{problems}");
    }
}

/// A path dependency names a library's folder relative to this file's,
/// and nothing to fetch: `..` is allowed, and the grant is read as for
/// any dependency.
// describes: "tools/skate-toml/dependencies#path"
#[test]
fn a_path_dependency_is_read() {
    let (config, problems) = check(concat!(
        "[dependencies]\n",
        "'@local.shared' = { path = '../shared', allow = ['files'] }\n",
        "'@acme.wiki' = { path = 'libs/wiki' }\n",
    ));
    assert_eq!(problems, "");
    let found: Vec<(&str, &Source, &[String])> = config
        .dependencies
        .iter()
        .map(|d| (d.name.as_str(), &d.source, d.allow.as_slice()))
        .collect();
    assert_eq!(
        found,
        [
            (
                "@local.shared",
                &Source::Path("../shared".into()),
                &["files".to_string()][..]
            ),
            ("@acme.wiki", &Source::Path("libs/wiki".into()), &[][..]),
        ]
    );
    assert_eq!(config.dependencies[0].path(), Some("../shared"));
    assert!(config.dependencies[0].git().is_none());
}

/// A path is relative and written with `/`, so the project means the
/// same wherever it's checked out; a path dependency has no version to
/// pin; and `@local`, never published, can't come from a repository.
// describes: "tools/packages#path-dependencies", "tools/skate-toml/dependencies#path"
#[test]
fn path_dependency_mistakes_are_refused() {
    for (text, message) in [
        (
            "'@local.shared' = { path = '/srv/shared' }",
            "`path` is relative to this `skate.toml`, not absolute",
        ),
        (
            "'@local.shared' = { path = 'C:/shared' }",
            "`path` is relative to this `skate.toml`, not absolute",
        ),
        (
            "'@local.shared' = { path = '~/shared' }",
            "`path` is relative to this `skate.toml`, not to a home folder",
        ),
        (
            "'@local.shared' = { path = '..\\\\shared' }",
            "`path` separates folders with `/`",
        ),
        ("'@local.shared' = { path = '' }", "`path` is empty"),
        (
            "'@acme.shared' = { path = '../shared', version = '1.0.0' }",
            "`@acme.shared` is read from its folder, so it has no repository or version",
        ),
        (
            "'@local.shared' = { git = 'https://x.test/s.git', version = '1.0.0' }",
            "`@local.shared` is never published, so it can't come from a repository",
        ),
        (
            "'@skate.http' = { path = '../http' }",
            "`@skate.http` is part of the standard library",
        ),
    ] {
        let text = format!("[dependencies]\n{text}\n");
        let (config, problems) = check(&text);
        assert!(problems.contains(message), "{text}\n{problems}");
        assert!(problems.contains("E0713"), "{text}\n{problems}");
        assert!(config.dependencies.is_empty(), "{text}");
    }
}

/// A path is tidied without reading the disk: `..` takes away the folder
/// before it, and only where there is one.
#[test]
fn paths_are_tidied() {
    assert_eq!(normalize_path(".", "../shared"), "../shared");
    assert_eq!(normalize_path("../shared", "../util"), "../util");
    assert_eq!(normalize_path("../shared", "./lib/../x"), "../shared/x");
    assert_eq!(normalize_path("../../a", "../../b"), "../../../b");
    assert_eq!(normalize_path("libs/a", "../.."), ".");
}

/// Versions are exact and canonical, and compatible by Cargo's rule:
/// the same major, or below 1.0 the same minor.
#[test]
fn versions_follow_cargo_s_compatibility_rule() {
    let v = |text: &str| Version::parse(text).expect(text);
    assert!(Version::parse("1.04.0").is_none());
    assert!(Version::parse("1.4").is_none());
    assert!(v("1.4.0").compatible(v("1.9.3")));
    assert!(!v("1.4.0").compatible(v("2.0.0")));
    assert!(v("0.4.1").compatible(v("0.4.9")));
    assert!(!v("0.4.1").compatible(v("0.5.0")));
}
