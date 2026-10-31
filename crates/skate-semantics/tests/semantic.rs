//! Analyses each project in `corpus/semantic`: projects in `ok/` must have
//! no errors; projects in `err/` have their diagnostics snapshotted.

use skate_diagnostics::{Level, render_human};
use skate_semantics::{Program, Project, analyze};

fn analyse(config: &std::path::Path) -> (Program, skate_semantics::Analysis) {
    let project = Project::from_config(config).unwrap();
    let program = Program::load(&project).unwrap();
    let analysis = analyze(&program);
    (program, analysis)
}

#[test]
fn ok_projects_have_no_errors() {
    insta::glob!("../../../corpus/semantic/ok", "*/skate.toml", |config| {
        let (program, analysis) = analyse(config);
        let problems: Vec<_> = analysis
            .diagnostics
            .iter()
            .filter(|d| d.level != Level::Notice)
            .cloned()
            .collect();
        assert!(
            problems.is_empty(),
            "{}",
            render_human(&problems, &program.files, false)
        );
    });
}

/// A native type may not have parents yet: the runtime's handles carry no
/// type tag, so a requirement a native type claimed to provide could not
/// be dispatched. The clause is refused rather than ignored — see
/// `docs/planning/io-spec.md` §1.1, which wants `type Stdout extends
/// Writer = native;` to work and lists what that needs first.
///
/// `= native` is legal only in a standard-library file, and the standard
/// library is baked into the binary at build time, so no corpus project
/// can declare one. That is why this case lives here rather than beside
/// its siblings under `corpus/features/`.
#[test]
fn a_native_type_cannot_have_parents() {
    let mut program = Program::new();
    let id = program.add_file(
        "@skate.sink",
        "<@skate.sink>",
        "export type Sink extends Error = native;\n".to_string(),
    );
    program
        .infos
        .iter_mut()
        .find(|info| info.id == id)
        .expect("the file was added")
        .is_std = true;
    let analysis = analyze(&program);
    let problems: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level != Level::Notice)
        .cloned()
        .collect();
    insta::assert_snapshot!(render_human(&problems, &program.files, false));
}

/// One name, one member -- E0215 -- holds inside the standard library
/// too. It did not: the pass skipped every std file, so a `self`
/// function could be declared beside a field of its own type and the
/// field would win at the call site, leaving a member no program could
/// call. It nearly shipped that way, and only a hand-written call found
/// it.
///
/// Both halves here need a standard-library file: `= native` bodies and
/// `self: $P extends Parcel` (a `self` function for a type's subtypes)
/// are legal only in one, and the standard library is baked into the
/// binary at build time, so no corpus project can declare either. That
/// is why this case lives here rather than beside its siblings under
/// `corpus/features/self_functions/`.
#[test]
fn the_standard_library_obeys_one_name_one_member() {
    let mut program = Program::new();
    let id = program.add_file(
        "@skate.parcel",
        "<@skate.parcel>",
        concat!(
            "export type Parcel = { weight: integer };\n",
            "export type Crate extends Parcel = { label: string };\n",
            "\n",
            "// Beside `Parcel`'s own field.\n",
            "export constant weight = (self: Parcel): integer => native;\n",
            "\n",
            "// Declared once for every subtype, so `Crate`'s field is taken too.\n",
            "export constant label = (self: $P extends Parcel, text: string): $P => native;\n",
        )
        .to_string(),
    );
    program
        .infos
        .iter_mut()
        .find(|info| info.id == id)
        .expect("the file was added")
        .is_std = true;
    let analysis = analyze(&program);
    let problems: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level != Level::Notice)
        .cloned()
        .collect();
    let codes: Vec<&str> = problems.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(
        codes,
        ["E0215", "E0215"],
        "both collisions are reported:\n{}",
        render_human(&problems, &program.files, false)
    );
    insta::assert_snapshot!(render_human(&problems, &program.files, false));
}

/// `skate check` passing and the program then being refused by the VM is
/// the one outcome the checker must never allow, so the invariant is
/// asserted over every project in the repository, not just the corpus
/// written for the checker.
#[test]
fn a_project_without_errors_lowers_every_function() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut configs: Vec<std::path::PathBuf> = Vec::new();
    for corpus in ["corpus", "examples"] {
        let mut stack = vec![root.join(corpus)];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.file_name().is_some_and(|n| n == "skate.toml") {
                    configs.push(path);
                }
            }
        }
    }
    assert!(configs.len() > 20, "found only {} projects", configs.len());
    for config in configs {
        let Ok(project) = Project::from_config(&config) else {
            continue;
        };
        let Ok(program) = Program::load(&project) else {
            continue;
        };
        let analysis = analyze(&program);
        if analysis.diagnostics.iter().any(|d| d.level == Level::Error) {
            continue;
        }
        let poisoned: Vec<&str> = analysis
            .module
            .functions
            .iter()
            .filter(|f| f.poisoned && !program.info(f.file).is_std)
            .map(|f| f.name.as_str())
            .collect();
        assert!(
            poisoned.is_empty(),
            "{} passes `skate check` but the VM would refuse {poisoned:?}",
            config.display()
        );
    }
}

/// A function that lowered with an error but no diagnostic would only fail
/// when it runs: in a project without errors, none may be poisoned.
#[test]
fn ok_projects_lower_every_function() {
    insta::glob!("../../../corpus/semantic/ok", "*/skate.toml", |config| {
        let (program, analysis) = analyse(config);
        let poisoned: Vec<&str> = analysis
            .module
            .functions
            .iter()
            .filter(|f| f.poisoned && !program.info(f.file).is_std)
            .map(|f| f.name.as_str())
            .collect();
        assert!(
            poisoned.is_empty(),
            "poisoned without a diagnostic: {poisoned:?}"
        );
    });
}

#[test]
fn ok_projects_lower_to_ir() {
    insta::glob!("../../../corpus/semantic/ok", "*/skate.toml", |config| {
        let (program, analysis) = analyse(config);
        let ir = skate_semantics::ir::pretty_files(&analysis.module, &analysis.types, &|file| {
            !program.info(file).is_std
        });
        insta::assert_snapshot!(ir);
    });
}

#[test]
fn err_projects_report_their_mistakes() {
    insta::glob!("../../../corpus/semantic/err", "*/skate.toml", |config| {
        let (program, analysis) = analyse(config);
        insta::assert_snapshot!(render_human(&analysis.diagnostics, &program.files, false));
    });
}

#[test]
fn go_to_definition_and_references() {
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/semantic/ok/app/skate.toml");
    let (program, analysis) = analyse(&config);
    let index = program
        .infos
        .iter()
        .find(|info| info.module == "index")
        .unwrap()
        .id;
    let text = &program.files.get(index).text;
    // `findUser(` in main resolves to its declaration in lib/users.sk8.
    let use_at = text.find("lookUp(request").unwrap();
    let (file, range) = analysis.definition_at(index, use_at).unwrap();
    assert_eq!(program.info(file).module, "lib.users");
    assert_eq!(&program.files.get(file).text[range], "findUser");
    // `greeting` is used once and declared once.
    let greeting = text.find("greeting}").unwrap();
    assert_eq!(analysis.references(index, greeting).len(), 2);
    // The outline lists the file's top-level names in order.
    let names: Vec<&str> = analysis
        .symbols(index)
        .iter()
        .map(|d| d.name.as_str())
        .collect();
    assert_eq!(names[..3], ["routes", "main", "home"]);
}
