use super::*;

/// The vectors in `tools/lock-file#test-vectors`, computed independently (Python's
/// `hashlib`). The one with two files tests the sort order. By bytes,
/// `lib-x.sk8` (`-` is 0x2d) comes before `lib/money.sk8` (`/` is 0x2f);
/// a sort that goes directory by directory would put `lib/` first.
#[test]
fn the_tree_hash_matches_its_vectors() {
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(
        tree_hash(empty.path()).unwrap(),
        "sha512:cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
    );
    let one = tempfile::tempdir().unwrap();
    std::fs::write(one.path().join("index.sk8"), "export constant one = 1;\n").unwrap();
    // A dot-directory, such as `.git`, is never part of a package.
    std::fs::create_dir(one.path().join(".git")).unwrap();
    std::fs::write(one.path().join(".git/HEAD"), "ref: x\n").unwrap();
    assert_eq!(
        tree_hash(one.path()).unwrap(),
        "sha512:72bee02e0c3ad42c56d402c06ea21c3293cc3514435374ccfc908b8d447ad5e1df2c3dc1bd30bb9d69e27f57f7ea1ee89a1918af9eddf2c5eaee00f9955d8c6a"
    );
    let two = tempfile::tempdir().unwrap();
    std::fs::create_dir(two.path().join("lib")).unwrap();
    std::fs::write(two.path().join("lib/money.sk8"), "b\n").unwrap();
    std::fs::write(two.path().join("lib-x.sk8"), "a\n").unwrap();
    assert_eq!(
        tree_hash(two.path()).unwrap(),
        "sha512:53222aad588d7466e862ad48ddb32c371fb2ffab7df43689f063b674d0cea9ffa357b3da2f47b554547b3c34d84350d79432c4a922072ab7b3e4dd1569dccd39"
    );
}

/// Two packages, given out of name order: `@acme.tax` with every
/// optional field but `skate` and `api`, `@acme.billing` with those two.
/// Its git URL holds a quote and a backslash, which JSON escapes.
fn sample() -> Lock {
    Lock {
        paths: vec![],
        packages: vec![
            Locked {
                name: "@acme.tax".into(),
                version: Version::parse("0.4.1").unwrap(),
                git: "https://example.com/acme/\"tax\\\".git".into(),
                commit: "0123456789abcdef0123456789abcdef01234567".into(),
                hash: "sha512:00".into(),
                published: "2026-10-30T12:00:00Z".into(),
                skip_release_age: true,
                capabilities: vec!["network".into(), "files".into()],
                dependencies: vec![],
                api: String::new(),
                skate: String::new(),
            },
            Locked {
                name: "@acme.billing".into(),
                version: Version::parse("1.4.0").unwrap(),
                git: "https://example.com/acme/billing.git".into(),
                commit: "89abcdef0123456789abcdef0123456789abcdef".into(),
                hash: "sha512:11".into(),
                published: "2026-10-01T00:00:00Z".into(),
                skip_release_age: false,
                capabilities: vec![],
                dependencies: vec!["@acme.tax".into()],
                api: "sha512:22".into(),
                skate: "0.3".into(),
            },
        ],
    }
}

/// The JSON layout in `tools/lock-file.md`: packages in name order, each
/// field on its own line in the spec's order, lists sorted, two-space
/// indents and a trailing newline.
#[test]
fn a_lock_is_written_as_json() {
    let expected = r#"{
  "version": 2,
  "packages": [
    {
      "name": "@acme.billing",
      "version": "1.4.0",
      "skate": "0.3",
      "git": "https://example.com/acme/billing.git",
      "commit": "89abcdef0123456789abcdef0123456789abcdef",
      "hash": "sha512:11",
      "published": "2026-10-01T00:00:00Z",
      "capabilities": [],
      "dependencies": [
        "@acme.tax"
      ],
      "api": "sha512:22"
    },
    {
      "name": "@acme.tax",
      "version": "0.4.1",
      "git": "https://example.com/acme/\"tax\\\".git",
      "commit": "0123456789abcdef0123456789abcdef01234567",
      "hash": "sha512:00",
      "published": "2026-10-30T12:00:00Z",
      "skipReleaseAge": true,
      "capabilities": [
        "files",
        "network"
      ],
      "dependencies": []
    }
  ]
}
"#;
    assert_eq!(sample().render(), expected);
    assert_eq!(
        Lock::default().render(),
        "{\n  \"version\": 2,\n  \"packages\": []\n}\n"
    );
}

/// A lock written and read back is the same lock, and writing what was
/// read gives the same bytes. Lists come back sorted, as written.
#[test]
fn a_lock_round_trips() {
    let mut lock = sample();
    let text = lock.render();
    for p in &mut lock.packages {
        p.capabilities.sort();
    }
    let read = Lock::parse(&text).unwrap();
    assert_eq!(
        read.packages
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["@acme.billing", "@acme.tax"]
    );
    assert_eq!(read.get("@acme.tax"), lock.get("@acme.tax"));
    assert_eq!(read.get("@acme.billing"), lock.get("@acme.billing"));
    assert_eq!(read.render(), text);

    let dir = tempfile::tempdir().unwrap();
    lock.write(dir.path()).unwrap();
    let first = std::fs::read(dir.path().join(FILE_NAME)).unwrap();
    lock.write(dir.path()).unwrap();
    let second = std::fs::read(dir.path().join(FILE_NAME)).unwrap();
    assert_eq!(first, second);
    assert_eq!(first, text.as_bytes());
}

/// Moving one package to a new version changes only its own `version`,
/// `commit`, `hash` and `published` lines.
#[test]
fn a_one_package_change_is_a_small_diff() {
    let before = sample();
    let mut after = sample();
    let tax = after
        .packages
        .iter_mut()
        .find(|p| p.name == "@acme.tax")
        .unwrap();
    tax.version = Version::parse("0.4.2").unwrap();
    tax.commit = "fedcba9876543210fedcba9876543210fedcba98".into();
    tax.hash = "sha512:33".into();
    tax.published = "2026-11-02T09:30:00Z".into();
    let before = before.render();
    let after = after.render();
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    assert_eq!(old.len(), new.len());
    let changed: Vec<(&str, &str)> = old
        .iter()
        .zip(&new)
        .filter(|(a, b)| a != b)
        .map(|(a, b)| (*a, *b))
        .collect();
    assert_eq!(
        changed,
        [
            (
                r#"      "version": "0.4.1","#,
                r#"      "version": "0.4.2","#
            ),
            (
                r#"      "commit": "0123456789abcdef0123456789abcdef01234567","#,
                r#"      "commit": "fedcba9876543210fedcba9876543210fedcba98","#
            ),
            (
                r#"      "hash": "sha512:00","#,
                r#"      "hash": "sha512:33","#
            ),
            (
                r#"      "published": "2026-10-30T12:00:00Z","#,
                r#"      "published": "2026-11-02T09:30:00Z","#
            ),
        ]
    );
}

/// A lock this Skate can't read: another format version, or not JSON,
/// which is how a TOML lock written by Skate 0.2 reads.
#[test]
fn a_lock_it_cant_read_is_refused() {
    assert_eq!(
        Lock::parse("{\"version\": 3, \"packages\": []}").unwrap_err(),
        "skate.lock is format 3, which this Skate can't read: update Skate"
    );
    let toml = "version = 1\n\n[[package]]\nname = \"@acme.tax\"\n";
    assert_eq!(
        Lock::parse(toml).unwrap_err(),
        "skate.lock is damaged: it isn't valid JSON; delete it and run `skate package fetch` to write it again"
    );
    assert_eq!(
        Lock::parse("{\"packages\": []}").unwrap_err(),
        "skate.lock is damaged: it has no `version`; delete it and run `skate package fetch` to write it again"
    );
}

/// A path dependency is locked by its name and folder alone, with no
/// version, commit or hash, and sorted by name among the packages from
/// git: `@acme.shared` falls between `@acme.billing` and `@acme.tax`,
/// where writing the two kinds one after the other would put it last.
#[test]
fn a_path_dependency_is_locked_by_its_folder() {
    let mut lock = sample();
    lock.paths.push(LockedPath {
        name: "@acme.shared".into(),
        path: "../shared".into(),
    });
    let text = lock.render();
    let names: Vec<&str> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("\"name\": "))
        .collect();
    assert_eq!(
        names,
        ["\"@acme.billing\",", "\"@acme.shared\",", "\"@acme.tax\","]
    );
    assert!(
        text.contains(
            "    },\n    {\n      \"name\": \"@acme.shared\",\n      \"path\": \"../shared\"\n    },\n"
        ),
        "{text}"
    );
    let read = Lock::parse(&text).unwrap();
    assert_eq!(
        read.get_path("@acme.shared"),
        Some(&LockedPath {
            name: "@acme.shared".into(),
            path: "../shared".into(),
        })
    );
    assert!(read.get("@acme.shared").is_none());
    assert_eq!(read.render(), text);
    assert_eq!(
        Lock::parse("{\"version\": 2, \"packages\": [{\"name\": \"@acme.shared\", \"path\": 3}]}")
            .unwrap_err(),
        "skate.lock is damaged: a path dependency has no `name`, or its `path` isn't text; delete it and run `skate package fetch` to write it again"
    );
}
