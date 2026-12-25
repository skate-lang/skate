//! A built program records the packages compiled into it, with the
//! lock's hash and capabilities, so a `.sk8r` says which code it holds
//! with no lock or cache beside it.

use std::process::Command;

use skate_lock::{Lock, Locked};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// A package that embeds a file: its path starts from the package's own
/// folder, not the project's (both hold an `assets/badge.svg`, with
/// different bytes), it needs no capability, and the project's test
/// file's embed stays out of the built program.
#[test]
fn a_package_embeds_from_its_own_folder() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("app");
    let package = home.path().join("packages/acme.ui").join(COMMIT);
    std::fs::create_dir_all(package.join("src")).unwrap();
    std::fs::create_dir_all(package.join("assets")).unwrap();
    std::fs::write(
        package.join("skate.toml"),
        format!("[project]\nskate = '{}'\n\n[package]\nname = '@acme.ui'\nversion = '2.0.0'\nexports = ['index']\n", skate_config::read_current_minor()),
    )
    .unwrap();
    std::fs::write(package.join("assets/badge.svg"), "<svg>package</svg>\n").unwrap();
    std::fs::write(
        package.join("src/index.sk8"),
        "import @skate.embed [EmbeddedFile, embedFile];\n\
         export constant badge = (): EmbeddedFile => embedFile('assets/badge.svg');\n",
    )
    .unwrap();
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::create_dir_all(project.join("assets")).unwrap();
    std::fs::write(project.join("assets/badge.svg"), "<svg>project</svg>\n").unwrap();
    std::fs::write(project.join("assets/fixture.txt"), "only for tests\n").unwrap();
    std::fs::write(
        project.join("skate.toml"),
        format!("[project]\nskate = '{}'\n\n[dependencies]\n'@acme.ui' = {{ git = 'https://example.com/acme/ui.git', version = '2.0.0' }}\n", skate_config::read_current_minor()),
    )
    .unwrap();
    std::fs::write(
        project.join("src/index.sk8"),
        "import @acme.ui [badge];\nimport @skate.http [Application];\n\n\
         export constant app = Application.create(\n    \
         context = {},\n    \
         onRequest = (request, response, context) => response.setBody(badge().contents, 'image/svg+xml'),\n\
         );\n",
    )
    .unwrap();
    std::fs::write(
        project.join("src/index.test.sk8"),
        "import @skate.embed [embedFile];\nconstant fixture = embedFile('assets/fixture.txt');\n",
    )
    .unwrap();
    let build = || {
        Lock {
            paths: vec![],
            packages: vec![Locked {
                name: "@acme.ui".into(),
                version: skate_config::Version::parse("2.0.0").unwrap(),
                git: "https://example.com/acme/ui.git".into(),
                commit: COMMIT.into(),
                hash: skate_lock::tree_hash(&package).unwrap(),
                published: "2026-10-01T00:00:00Z".into(),
                skip_release_age: false,
                // None: the build refuses a package reaching beyond its grant.
                capabilities: vec![],
                dependencies: vec![],
                api: String::new(),
                skate: skate_config::read_current_minor().to_string(),
            }],
        }
        .write(&project)
        .unwrap();
        Command::new(env!("CARGO_BIN_EXE_skate-build"))
            .current_dir(&project)
            .env("SKATE_HOME", home.path())
            .output()
            .unwrap()
    };
    let output = build();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bytes = std::fs::read(project.join("app.sk8r")).unwrap();
    let compiled = skate_program::Bundle::from_bytes(&bytes, skate_config::LARGEST_BUILD_SIZE)
        .unwrap()
        .compile()
        .unwrap()
        .0;
    let embedded: Vec<(&str, &[u8])> = compiled
        .code
        .embedded
        .iter()
        .map(|f| (f.path.as_str(), f.contents.as_slice()))
        .collect();
    assert_eq!(
        embedded,
        [("assets/badge.svg", &b"<svg>package</svg>\n"[..])]
    );
    assert_eq!(compiled.packages[0].capabilities, Vec::<String>::new());

    // `..` would take the project's file, or anything on the computer.
    std::fs::write(
        package.join("src/index.sk8"),
        "import @skate.embed [EmbeddedFile, embedFile];\n\
         export constant badge = (): EmbeddedFile => embedFile('../../../../app/assets/badge.svg');\n",
    )
    .unwrap();
    let output = build();
    let shown = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{shown}");
    assert!(shown.contains("error[E0652]"), "{shown}");
}

#[test]
fn a_built_program_records_its_packages() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("app");
    let package = home.path().join("packages/acme.billing").join(COMMIT);
    std::fs::create_dir_all(package.join("src")).unwrap();
    std::fs::write(
        package.join("skate.toml"),
        format!("[project]\nskate = '{}'\n\n[package]\nname = '@acme.billing'\nversion = '1.4.0'\nexports = ['index']\n", skate_config::read_current_minor()),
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
        format!("[project]\nskate = '{}'\n\n[dependencies]\n'@acme.billing' = {{ git = 'https://example.com/acme/billing.git', version = '1.4.0' }}\n", skate_config::read_current_minor()),
    )
    .unwrap();
    std::fs::write(
        project.join("src/index.sk8"),
        "import @acme.billing [total];\nimport @skate.http [Application];\n\n\
         export constant app = Application.create(\n    \
         context = {},\n    \
         onRequest = (request, response, context) => response.setText(`{total(21)}`),\n\
         );\n",
    )
    .unwrap();
    let hash = skate_lock::tree_hash(&package).unwrap();
    Lock {
        paths: vec![],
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
            skate: skate_config::read_current_minor().to_string(),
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
    let compiled = skate_program::Bundle::from_bytes(&bytes, skate_config::LARGEST_BUILD_SIZE)
        .unwrap()
        .compile()
        .unwrap()
        .0;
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

/// A package's files are built in only when the project reaches them: a
/// file the package's `index` imports is, one nothing imports isn't (its
/// type error doesn't stop the build), and a dependency nothing imports
/// contributes no file and isn't recorded as compiled in.
#[test]
fn only_the_package_files_the_project_reaches_are_built() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("app");
    let package = |name: &str, files: &[(&str, &str)]| {
        let root = home.path().join("packages").join(name).join(COMMIT);
        std::fs::create_dir_all(root.join("src/lib")).unwrap();
        std::fs::write(
            root.join("skate.toml"),
            format!("[project]\nskate = '{}'\n\n[package]\nname = '@{name}'\nversion = '1.0.0'\nexports = ['index']\n", skate_config::read_current_minor()),
        )
        .unwrap();
        for (path, text) in files {
            std::fs::write(root.join("src").join(path), text).unwrap();
        }
        Locked {
            name: format!("@{name}"),
            version: skate_config::Version::parse("1.0.0").unwrap(),
            git: format!("https://example.com/{name}.git"),
            commit: COMMIT.into(),
            hash: skate_lock::tree_hash(&root).unwrap(),
            published: "2026-10-01T00:00:00Z".into(),
            skip_release_age: false,
            capabilities: vec![],
            dependencies: vec![],
            api: String::new(),
            skate: skate_config::read_current_minor().to_string(),
        }
    };
    let billing = package(
        "acme.billing",
        &[
            (
                "index.sk8",
                "import lib.rates [rate];\n\nexport constant total = (cents: integer): integer => cents * rate;\n",
            ),
            ("lib/rates.sk8", "export constant rate = 2;\n"),
            (
                "lib/unused.sk8",
                "export constant count: integer = 'three';\n",
            ),
        ],
    );
    let extra = package(
        "acme.extra",
        &[("index.sk8", "export constant extra = 1;\n")],
    );
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(
        project.join("skate.toml"),
        format!("[project]\nskate = '{}'\n\n[dependencies]\n'@acme.billing' = {{ git = 'https://example.com/acme.billing.git', version = '1.0.0' }}\n'@acme.extra' = {{ git = 'https://example.com/acme.extra.git', version = '1.0.0' }}\n", skate_config::read_current_minor()),
    )
    .unwrap();
    std::fs::write(
        project.join("src/index.sk8"),
        "import @acme.billing [total];\nimport @skate.http [Application];\n\n\
         export constant app = Application.create(\n    \
         context = {},\n    \
         onRequest = (request, response, context) => response.setText(`{total(21)}`),\n\
         );\n",
    )
    .unwrap();
    Lock {
        paths: vec![],
        packages: vec![billing, extra],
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
    let compiled = skate_program::Bundle::from_bytes(&bytes, skate_config::LARGEST_BUILD_SIZE)
        .unwrap()
        .compile()
        .unwrap()
        .0;
    let own: Vec<&str> = compiled
        .files
        .iter()
        .map(|(_, name)| name.as_str())
        .filter(|name| !name.starts_with('<'))
        .collect();
    assert_eq!(
        own,
        [
            "@acme.billing 1.0.0/index.sk8",
            "@acme.billing 1.0.0/lib/rates.sk8",
            "src/index.sk8"
        ]
    );
    let names: Vec<&str> = compiled.packages.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["@acme.billing"]);
}
