//! A `.sk8r` holds a program's source, and any patch of the minor version
//! that built it compiles and runs it. What a file runs to is
//! `programs.rs`'s, which runs every `corpus/vm/ok` program from both;
//! the commands' own cases are in their crates' `tests/`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use skate_config::{DEFAULT_BUILD_SIZE, LARGEST_BUILD_SIZE};
use skate_program::bundle::{
    BundledEmbed, BundledFile, BundledMessages, BundledPackage, Contents, FORMAT,
};
use skate_program::{Bundle, CompiledConfig, LoadError, ReadError};
use skate_semantics::Project;
use skate_semantics::embed::sha256;

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus")
}

/// Every case in `corpus/features` that builds compiles from its `.sk8r`
/// to the code its folder gives, to the last instruction and line:
/// message files, embedded files and patterns, tests left out, and the
/// rest. Reading the file's program from the disk instead would fail
/// here, since its files name no folder that exists.
// describes: "tools/build"
#[test]
fn every_feature_compiles_from_its_file_as_from_its_folder() {
    let mut cases: Vec<PathBuf> = std::fs::read_dir(corpus().join("features"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|case| case.join("src/index.sk8").is_file())
        .collect();
    cases.sort();
    let next = AtomicUsize::new(0);
    let built = AtomicUsize::new(0);
    let embedding = AtomicUsize::new(0);
    let translated = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let threads = std::thread::available_parallelism().map_or(4, usize::from);
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let name = case.display();
                    let project = Project::load_case(case).unwrap();
                    // A case that's only about its tests has no program.
                    let Ok((bundle, compiled)) = skate_program::bundle(&project) else {
                        continue;
                    };
                    let bytes = bundle.to_bytes(DEFAULT_BUILD_SIZE).unwrap();
                    let read = Bundle::from_bytes(&bytes, LARGEST_BUILD_SIZE)
                        .unwrap_or_else(|error| panic!("{name}: {error}"));
                    built.fetch_add(1, Ordering::Relaxed);
                    embedding.fetch_add(
                        usize::from(!read.contents.embedded.is_empty()),
                        Ordering::Relaxed,
                    );
                    translated.fetch_add(
                        usize::from(!read.contents.messages.is_empty()),
                        Ordering::Relaxed,
                    );
                    let (from_file, _) = read
                        .compile()
                        .unwrap_or_else(|error| panic!("{name}: {error}"));
                    assert_eq!(from_file.version(), compiled.version(), "{name}");
                }
            });
        }
    });
    let count = |of: &AtomicUsize| of.load(Ordering::Relaxed);
    assert!(
        count(&built) * 10 > cases.len() * 9,
        "{} of {} cases were built",
        count(&built),
        cases.len()
    );
    assert!(count(&embedding) > 3 && count(&translated) > 0);
}

/// This minor version with another patch: `0.5.999`.
fn other_patch() -> String {
    format!("{}.999", skate_config::read_current_minor())
}

/// A program of one file, `src/index.sk8`, as `built_by` wrote it.
fn write_program(built_by: &str, index: &str) -> Bundle {
    let text = format!(
        "[project]\nskate = '{}'\n",
        skate_config::read_current_minor()
    );
    Bundle {
        built_by: built_by.to_string(),
        contents: Contents {
            config: CompiledConfig::new(text),
            dependencies: Vec::new(),
            packages: Vec::new(),
            files: vec![BundledFile {
                package: None,
                module: "index".into(),
                name: "src/index.sk8".into(),
                text: index.into(),
            }],
            entrypoint: Some(0),
            scripts: Vec::new(),
            embedded: Vec::new(),
            messages: Vec::new(),
        },
    }
}

/// A file runs on another patch of the minor version that built it, and
/// not on another minor version, which is refused before the rest of the
/// file is read. The nearest wrong rule, "the exact version", refuses the
/// first; "any version with this format" takes the second.
// describes: "tools/build"
#[test]
fn a_file_runs_on_its_minor_version_and_no_other() {
    let source = "export constant main = (): integer => 6 * 7;\n";
    let bytes = write_program(&other_patch(), source)
        .to_bytes(DEFAULT_BUILD_SIZE)
        .unwrap();
    let read = Bundle::from_bytes(&bytes, LARGEST_BUILD_SIZE).unwrap();
    assert_eq!(read.built_by, other_patch());
    assert!(read.compile().is_ok());

    let running = skate_config::read_current_minor();
    // `0.50` starts as `0.5` does, and isn't it.
    for version in [
        format!("{}.{}.0", running.major, running.minor + 1),
        format!("{}.{}0.0", running.major, running.minor),
        format!("{}.{}.0", running.major + 1, running.minor),
    ] {
        let bytes = write_program(&version, source)
            .to_bytes(DEFAULT_BUILD_SIZE)
            .unwrap();
        assert_eq!(
            Bundle::from_bytes(&bytes, LARGEST_BUILD_SIZE).unwrap_err(),
            ReadError::OtherMinor { version }
        );
    }
}

/// A file from Skate 0.4, which held bytecode: `SK8R`, a hash where the
/// format's number is now, and its version. It's refused by its version,
/// with what to do.
// describes: "tools/build"
#[test]
fn a_file_of_bytecode_is_refused_by_its_version() {
    let mut old = b"SK8R".to_vec();
    old.extend_from_slice(&0x9c3e_51d2_77ab_0416_u64.to_le_bytes());
    old.extend_from_slice(&5u16.to_le_bytes());
    old.extend_from_slice(b"0.4.1");
    old.extend_from_slice(b"\x00\x00\x00\x10\x00\x00\x00\x00bytecode");
    let refused = Bundle::from_bytes(&old, LARGEST_BUILD_SIZE).unwrap_err();
    assert_eq!(
        refused,
        ReadError::OtherMinor {
            version: "0.4.1".into()
        }
    );
    assert!(refused.to_string().contains("serve it with Skate 0.4, or"));
}

/// When this Skate refuses the source, the errors in it come first. A
/// file from another patch then gets E0786, naming the version that can
/// run it; one this version built doesn't, since going back wouldn't
/// help.
#[test]
fn a_file_that_does_not_compile_says_who_built_it() {
    let source = "constant count: integer = 'three';\n";
    let codes = |built_by: &str| {
        let Err(LoadError::Diagnostics { diagnostics, .. }) =
            write_program(built_by, source).compile()
        else {
            panic!("the source has an error");
        };
        diagnostics
    };
    let elsewhere = codes(&other_patch());
    let found: Vec<&str> = elsewhere.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(found, ["E0304", "E0786"]);
    assert!(
        elsewhere[1].help[0]
            .message
            .starts_with(&format!("run it with Skate {} for now", other_patch())),
        "{:?}",
        elsewhere[1].help
    );
    let here = codes(env!("CARGO_PKG_VERSION"));
    let found: Vec<&str> = here.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(found, ["E0304"]);
}

/// A file whose parts don't agree is damaged, and never a crash or a
/// report that leaves something out: each change alone is refused, for
/// its own reason.
#[test]
fn a_file_whose_parts_do_not_agree_is_damaged() {
    let whole = || write_program(env!("CARGO_PKG_VERSION"), "constant one = 1;\n");
    let refused = |change: &dyn Fn(&mut Contents)| {
        let mut bundle = whole();
        change(&mut bundle.contents);
        let bytes = bundle.to_bytes(DEFAULT_BUILD_SIZE).unwrap();
        match Bundle::from_bytes(&bytes, LARGEST_BUILD_SIZE) {
            Err(ReadError::Damaged(reason)) => reason,
            other => panic!("not damaged: {other:?}"),
        }
    };
    let bytes = whole().to_bytes(DEFAULT_BUILD_SIZE).unwrap();
    assert!(Bundle::from_bytes(&bytes, LARGEST_BUILD_SIZE).is_ok());

    let missing = "it names a file that it doesn't hold";
    // One past the last, not far past it.
    assert_eq!(refused(&|c| c.entrypoint = Some(1)), missing);
    assert_eq!(refused(&|c| c.scripts.push(("prune".into(), 1))), missing);
    // As the standard library's files are named, which `skate check`
    // leaves out of its list of sources.
    let disguised = "is named as a file of the standard library is";
    assert_eq!(
        refused(&|c| c.files[0].name = "<@skate.http>".into()),
        format!("`<@skate.http>` {disguised}")
    );
    assert_eq!(
        refused(&|c| c.files[0].module = "@skate.http".into()),
        format!("`src/index.sk8` {disguised}")
    );
    assert_eq!(
        refused(&|c| {
            let again = c.files[0].clone();
            c.files.push(again);
        }),
        "it holds `src/index.sk8` twice"
    );
    assert_eq!(
        refused(&|c| c.files[0].package = Some("@acme.ui".into())),
        "it holds a file of `@acme.ui`, which isn't one of its packages"
    );
    assert_eq!(
        refused(&|c| c.config.text.push('\n')),
        "its `skate.toml` doesn't match its hash"
    );
}

/// The format itself, from a file kept in `tests/fixtures`: this Skate
/// reads what an earlier one wrote, and writes the same bytes. Every
/// field has a value of its own, so two swapped would show. If this
/// fails, files already deployed can't be read: put the types in
/// `bundle.rs` back. Only a new minor version may change them, with a new
/// number in `FORMAT` and a new file here.
#[test]
fn the_format_has_not_changed() {
    let contents = Contents {
        // It names no version, since a release rewrites those that name
        // the running one, and the file kept wouldn't match.
        config: CompiledConfig::new("[project]\nsource = 'site'\n".into()),
        dependencies: vec!["@acme.ui".into()],
        packages: vec![BundledPackage {
            name: "@acme.ui".into(),
            version: "2.1.0".into(),
            exports: vec!["index".into()],
            dependencies: vec!["@acme.base".into()],
            declared: vec!["network".into()],
            hash: "tree-hash".into(),
            capabilities: vec!["files".into()],
        }],
        files: vec![
            BundledFile {
                package: Some("@acme.ui".into()),
                module: "index".into(),
                name: "@acme.ui 2.1.0/index.sk8".into(),
                text: "export constant two = 2;\n".into(),
            },
            BundledFile {
                package: None,
                module: "lib.one".into(),
                name: "src/lib/one.sk8".into(),
                text: "export constant one = 1;\n".into(),
            },
        ],
        entrypoint: Some(1),
        scripts: vec![("prune".into(), 0)],
        embedded: vec![BundledEmbed {
            written: "assets/*.bin".into(),
            path: "assets/raw.bin".into(),
            package: Some("@acme.ui".into()),
            hash: sha256(&[0xff, 0x00, 0x0a]),
            contents: vec![0xff, 0x00, 0x0a],
        }],
        messages: vec![BundledMessages {
            package: None,
            prefix: "i18n/pages".into(),
            locale: "fr".into(),
            path: "i18n/pages.fr.mf2".into(),
            text: "hello = Bonjour\n".into(),
        }],
    };
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/fixtures/bundle-format-{FORMAT}.bin"));
    let written = postcard::to_allocvec(&contents).unwrap();
    // Written once, for a new format, and then kept.
    if std::env::var_os("WRITE_NEW_BUNDLE_FORMAT").is_some() && !fixture.exists() {
        std::fs::write(&fixture, &written).unwrap();
    }
    let kept = std::fs::read(&fixture)
        .unwrap_or_else(|error| panic!("couldn't read {}: {error}", fixture.display()));
    assert_eq!(postcard::from_bytes::<Contents>(&kept).unwrap(), contents);
    assert_eq!(written, kept);
}
