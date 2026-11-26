//! The editor packages published as the Skate they describe carry its
//! version: `prism-skate` 0.4.x highlights Skate 0.4, and so on. Each is
//! published from the release's tag, `vX.Y.Z`, so its version is the
//! workspace's, in its `package.json` and both places its
//! `package-lock.json` repeats it. `make release` moves them with the
//! workspace (`versioned_packages` in `tools/release.sh`); this catches
//! a package that was left behind or set by hand. The Zed extension, a
//! Rust crate, follows the same rule in its own files.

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

/// What's wrong with the Zed extension's versions, against `version`:
/// its `extension.toml` (what Zed's registry reads), its crate's
/// `Cargo.toml` and that crate's entry in its `Cargo.lock`.
fn check_zed(extension: &str, manifest: &str, lock: &str, version: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let mut expect = |file: &str, found: Option<&str>| {
        if found != Some(version) {
            problems.push(format!(
                "editors/zed/{file}: says {}, not the workspace's {version}: write version = \"{version}\"",
                found.map_or("no version".to_string(), |found| format!("\"{found}\"")),
            ));
        }
    };
    let extension: toml::Table = extension.parse().expect("extension.toml is TOML");
    expect(
        "extension.toml",
        extension.get("version").and_then(|v| v.as_str()),
    );
    let manifest: toml::Table = manifest.parse().expect("Cargo.toml is TOML");
    expect(
        "Cargo.toml",
        manifest
            .get("package")
            .and_then(|package| package.get("version"))
            .and_then(|v| v.as_str()),
    );
    let lock: toml::Table = lock.parse().expect("Cargo.lock is TOML");
    let entry = lock
        .get("package")
        .and_then(|packages| packages.as_array())
        .and_then(|packages| {
            packages
                .iter()
                .find(|package| package.get("name").and_then(|n| n.as_str()) == Some("zed-skate"))
        });
    expect(
        "Cargo.lock (zed-skate)",
        entry
            .and_then(|entry| entry.get("version"))
            .and_then(|v| v.as_str()),
    );
    problems
}

#[test]
fn the_zed_extension_carries_the_workspace_version() {
    let read = |file: &str| {
        std::fs::read_to_string(root().join("editors/zed").join(file))
            .unwrap_or_else(|error| panic!("editors/zed/{file}: {error}"))
    };
    let problems = check_zed(
        &read("extension.toml"),
        &read("Cargo.toml"),
        &read("Cargo.lock"),
        env!("CARGO_PKG_VERSION"),
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The Zed check's cases: the workspace's version in all three places
/// passes; one left behind in any of them fails, naming it.
#[test]
fn a_zed_extension_on_another_version_is_refused() {
    let extension = |version: &str| format!("id = \"skate\"\nversion = \"{version}\"\n");
    let manifest = |version: &str| {
        format!(
            "[package]\nname = \"zed-skate\"\nversion = \"{version}\"\n\n[dependencies]\nserde = {{ version = \"0.4.0\" }}\n"
        )
    };
    let lock = |version: &str| {
        format!(
            "version = 4\n\n[[package]]\nname = \"serde\"\nversion = \"0.4.0\"\n\n[[package]]\nname = \"zed-skate\"\nversion = \"{version}\"\n"
        )
    };
    let check = |e: &str, m: &str, l: &str| check_zed(e, m, l, "0.4.0");

    assert_eq!(
        check(&extension("0.4.0"), &manifest("0.4.0"), &lock("0.4.0")),
        Vec::<String>::new()
    );
    for (e, m, l, place) in [
        (
            extension("0.3.0"),
            manifest("0.4.0"),
            lock("0.4.0"),
            "editors/zed/extension.toml: says \"0.3.0\"",
        ),
        (
            extension("0.4.0"),
            manifest("0.4.1"),
            lock("0.4.0"),
            "editors/zed/Cargo.toml: says \"0.4.1\"",
        ),
        (
            extension("0.4.0"),
            manifest("0.4.0"),
            lock("0.3.0"),
            "editors/zed/Cargo.lock (zed-skate): says \"0.3.0\"",
        ),
    ] {
        let problems = check(&e, &m, &l);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with(place), "{}", problems[0]);
    }
}
