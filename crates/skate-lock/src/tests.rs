use super::*;

/// The vectors in `docs/packages.md`, computed independently (Python's
/// `hashlib`). The two-file one discriminates the sort: by bytes,
/// `lib-x.sk8` (`-` is 0x2d) comes before `lib/money.sk8` (`/` is
/// 0x2f), where sorting directory by directory would put `lib/` first.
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

/// A lock written and read back is the same lock, packages in name
/// order, and the format version is checked.
#[test]
fn a_lock_round_trips() {
    let lock = Lock {
        packages: vec![
            Locked {
                name: "@acme.tax".into(),
                version: Version::parse("0.4.1").unwrap(),
                git: "https://example.com/acme/tax.git".into(),
                commit: "0123456789abcdef0123456789abcdef01234567".into(),
                hash: "sha512:00".into(),
                published: "2026-10-30T12:00:00Z".into(),
                skip_release_age: true,
                capabilities: vec!["network".into()],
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
                skate: skate_config::toolchain().to_string(),
            },
        ],
    };
    let text = lock.render();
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
    assert!(
        Lock::parse("version = 2\n")
            .unwrap_err()
            .contains("format 2")
    );
}
