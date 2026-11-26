//! The editor packages published as the Skate they describe carry its
//! version: `prism-skate` 0.4.x highlights Skate 0.4, and so on. Each is
//! published from the release's tag, `vX.Y.Z`, so its version is the
//! workspace's, in its `package.json` and both places its
//! `package-lock.json` repeats it. `make release` moves them with the
//! workspace (`versioned_packages` in `tools/release.sh`); this catches
//! a package that was left behind or set by hand.

use skate_conformance::root;

/// The packages whose version is Skate's, as `tools/release.sh` lists
/// them.
const PACKAGES: &[&str] = &["editors/prism", "editors/vscode"];

/// What's wrong with one package's versions, against `version`: each
/// place that names another, as `file: says X, not Y`.
fn check_package(package: &str, manifest: &str, lock: Option<&str>, version: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let mut expect = |file: &str, found: Option<&str>| {
        if found != Some(version) {
            problems.push(format!(
                "{package}/{file}: says {}, not the workspace's {version}: write \"version\": \"{version}\"",
                found.map_or("no version".to_string(), |found| format!("\"{found}\"")),
            ));
        }
    };
    let manifest: serde_json::Value = serde_json::from_str(manifest).expect("package.json is JSON");
    expect("package.json", manifest["version"].as_str());
    if let Some(lock) = lock {
        let lock: serde_json::Value =
            serde_json::from_str(lock).expect("package-lock.json is JSON");
        expect("package-lock.json", lock["version"].as_str());
        expect(
            "package-lock.json (packages.\"\")",
            lock["packages"][""]["version"].as_str(),
        );
    }
    problems
}

#[test]
fn the_versioned_editor_packages_carry_the_workspace_version() {
    let mut problems = Vec::new();
    for package in PACKAGES {
        let dir = root().join(package);
        let manifest = std::fs::read_to_string(dir.join("package.json"))
            .unwrap_or_else(|error| panic!("{package}/package.json: {error}"));
        let lock = std::fs::read_to_string(dir.join("package-lock.json")).ok();
        problems.extend(check_package(
            package,
            &manifest,
            lock.as_deref(),
            env!("CARGO_PKG_VERSION"),
        ));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The release script moves the same packages this checks, so a package
/// added to one list and not the other is caught.
#[test]
fn the_release_moves_the_packages_this_checks() {
    let script = std::fs::read_to_string(root().join("tools/release.sh")).unwrap();
    let line = script
        .lines()
        .find_map(|line| line.strip_prefix("versioned_packages='"))
        .and_then(|rest| rest.strip_suffix('\''))
        .expect("tools/release.sh sets versioned_packages='…'");
    assert_eq!(line.split(' ').collect::<Vec<_>>(), PACKAGES);
}

/// The check's cases: the workspace's version everywhere passes; the
/// version before it, one sharing its minor, or a lock left behind
/// fails, naming the place.
#[test]
fn a_package_on_another_version_is_refused() {
    let manifest =
        |version: &str| format!("{{\n  \"name\": \"p\",\n  \"version\": \"{version}\"\n}}");
    let lock = |top: &str, root: &str| {
        format!(
            "{{\n  \"name\": \"p\",\n  \"version\": \"{top}\",\n  \"packages\": {{\n    \"\": {{\n      \"version\": \"{root}\"\n    }}\n  }}\n}}"
        )
    };
    let check = |manifest: &str, lock: Option<&str>| check_package("p", manifest, lock, "0.4.0");

    assert_eq!(
        check(&manifest("0.4.0"), Some(&lock("0.4.0", "0.4.0"))),
        Vec::<String>::new()
    );
    assert_eq!(check(&manifest("0.4.0"), None), Vec::<String>::new());

    for (manifest, lock, place) in [
        (
            manifest("0.3.0"),
            lock("0.4.0", "0.4.0"),
            "p/package.json: says \"0.3.0\"",
        ),
        (
            manifest("0.4.1"),
            lock("0.4.0", "0.4.0"),
            "p/package.json: says \"0.4.1\"",
        ),
        (
            manifest("0.4.0"),
            lock("0.3.0", "0.4.0"),
            "p/package-lock.json: says \"0.3.0\"",
        ),
        (
            manifest("0.4.0"),
            lock("0.4.0", "0.3.0"),
            "p/package-lock.json (packages.\"\"): says \"0.3.0\"",
        ),
        (
            "{ \"name\": \"p\" }".to_string(),
            lock("0.4.0", "0.4.0"),
            "p/package.json: says no version",
        ),
    ] {
        let problems = check(&manifest, Some(&lock));
        assert_eq!(problems.len(), 1, "{manifest} {lock}: {problems:?}");
        assert!(problems[0].starts_with(place), "{}", problems[0]);
    }
}
