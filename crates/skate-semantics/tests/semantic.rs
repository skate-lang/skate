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

/// Functions using something the checker doesn't lower yet, by project
/// and function: text and `html` templates. Remove each once it lowers.
const NOT_LOWERED_YET: &[(&str, &str)] = &[
    ("app", "title"),
    ("operators", "label"),
    ("operators", "@toString"),
];

/// A function that lowered with an error but no diagnostic would only fail
/// when it runs: in a project without errors, none may be poisoned.
#[test]
fn ok_projects_lower_every_function() {
    insta::glob!("../../../corpus/semantic/ok", "*/skate.toml", |config| {
        let (program, analysis) = analyse(config);
        let project = config
            .parent()
            .and_then(|dir| dir.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let poisoned: Vec<&str> = analysis
            .module
            .functions
            .iter()
            .filter(|f| f.poisoned && !program.info(f.file).is_std)
            .filter(|f| !NOT_LOWERED_YET.contains(&(project, f.name.as_str())))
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
