//! A built program records the packages compiled into it, with the
//! lock's hash and capabilities, so a `.sk8r` says which code it holds
//! with no lock or cache beside it.

use std::process::Command;

use skate_lock::{Lock, Locked};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

#[test]
fn a_built_program_records_its_packages() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("app");
    let package = home.path().join("packages/acme.billing").join(COMMIT);
    std::fs::create_dir_all(package.join("src")).unwrap();
    std::fs::write(
        package.join("skate.toml"),
        "[project]\nskate = '0.1'\n\n[package]\nname = '@acme.billing'\nversion = '1.4.0'\nexports = ['index']\n",
    )
    .unwrap();
    std::fs::write(
        package.join("src/index.sk8"),
        "export constant total = (cents: integer): integer => cents * 2;\n",
    )
    .unwrap();
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(
        project.join("skate.toml"),
        "[project]\nskate = '0.1'\n\n[dependencies]\n'@acme.billing' = { git = 'https://example.com/acme/billing.git', version = '1.4.0' }\n",
    )
    .unwrap();
    std::fs::write(
        project.join("src/index.sk8"),
        "import @acme.billing [total];\nexport constant main = (): integer => total(21);\n",
    )
    .unwrap();
    let hash = skate_lock::tree_hash(&package).unwrap();
    Lock {
        packages: vec![Locked {
            name: "@acme.billing".into(),
            version: skate_config::Version::parse("1.4.0").unwrap(),
            git: "https://example.com/acme/billing.git".into(),
            commit: COMMIT.into(),
            hash: hash.clone(),
            published: "2026-10-01T00:00:00Z".into(),
            skip_release_age: false,
            capabilities: vec![],
            dependencies: vec![],
            api: String::new(),
            skate: "0.1".into(),
        }],
    }
    .write(&project)
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_skate-build"))
        .current_dir(&project)
        .env("SKATE_HOME", home.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bytes = std::fs::read(project.join("app.sk8r")).unwrap();
    let compiled = skate_program::Compiled::from_bytes(&bytes).unwrap();
    assert_eq!(
        compiled.packages,
        [skate_program::CompiledPackage {
            name: "@acme.billing".into(),
            version: "1.4.0".into(),
            hash,
            capabilities: vec![],
        }]
    );
    assert!(
        compiled.describe().ends_with(", 1 package"),
        "{}",
        compiled.describe()
    );
}
