//! A check that can only run as the program loads refuses it with
//! diagnostics a trap carries, and loading says them as the checker's
//! are, with the source. Any native can: here one stands in for
//! `toUpperCase` to refuse the line that called it. The standard
//! library's own, a route table's conflicts found by `finish`, is
//! `corpus/vm/err/route_conflict` and the routes feature's cases.

use skate_semantics::Project;
use skate_vm::{Args, Limits, Trap, TrapDiagnostic, Value, Vm};

/// A project whose `src/index.sk8` is `index`.
fn project(index: &str) -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), index).unwrap();
    let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
    (dir, project)
}

/// Refuses the app's line that called it, and the one before it in the
/// file, as context.
fn refuse(vm: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
    let at = vm.app_caller();
    let earlier = skate_vm::Location {
        line: at.line - 1,
        column: 1,
        ..at.clone()
    };
    let missing = skate_vm::Location {
        file: "src/elsewhere.sk8".to_string(),
        ..at.clone()
    };
    Err(Trap::refusing(
        "shouting refused",
        vec![
            TrapDiagnostic::error("E0001", "shouting isn't allowed here")
                .primary(at, "shouts")
                .secondary(earlier, "said quietly first")
                .secondary(missing, "and in a file that isn't there")
                .note("A note.")
                .help("say it quietly"),
        ],
    ))
}

const SHOUTING: &str = "constant quiet = 'a';
constant loud = quiet.toUpperCase();

export constant main = (): string => loud;
";

#[test]
fn a_trap_that_carries_diagnostics_refuses_the_load_with_them() {
    let (_dir, project) = project(SHOUTING);
    let mut natives = skate_std::natives();
    natives.register("@skate.string.string.toUpperCase", refuse);
    let error = match skate_program::load_with(
        &project,
        natives,
        Limits::default().enable_checks(),
        &Default::default(),
        skate_program::Tests::LeaveOut,
    ) {
        Ok(_) => panic!("loaded, though its top level refused"),
        Err(error) => error,
    };
    let skate_program::LoadError::Refused { diagnostics, files } = &error else {
        panic!("not refused with diagnostics: {error}");
    };
    let [diagnostic] = &diagnostics[..] else {
        panic!("one diagnostic: {diagnostics:?}");
    };
    assert_eq!(diagnostic.code, "E0001");
    assert_eq!(diagnostic.message, "shouting isn't allowed here");
    // Each label on the word at its line and column: the name called,
    // `toUpperCase`, and the line before's first word.
    let text = &files.get(diagnostic.labels[0].span.file).text;
    let labelled: Vec<(&str, &str, bool)> = diagnostic
        .labels
        .iter()
        .map(|label| {
            (
                &text[label.span.range()],
                label.message.as_str(),
                label.primary,
            )
        })
        .collect();
    assert_eq!(
        labelled,
        [
            ("toUpperCase", "shouts", true),
            ("constant", "said quietly first", false),
        ]
    );
    // One in a file the program hasn't is said with its line instead.
    assert_eq!(
        diagnostic.notes,
        [
            "and in a file that isn't there (src/elsewhere.sk8:2:23)",
            "A note."
        ]
    );
    assert_eq!(diagnostic.help[0].message, "say it quietly");
}

/// Without the source, as from a `.sk8r`, the trap's own text gives
/// each diagnostic with its lines.
#[test]
fn without_the_source_a_trap_says_its_diagnostics_with_their_lines() {
    let (_dir, project) = project(SHOUTING);
    let mut natives = skate_std::natives();
    natives.register("@skate.string.string.toUpperCase", refuse);
    let (compiled, _) = skate_program::compile_to_run(&project).unwrap();
    let error = match skate_program::load_compiled(
        compiled,
        None,
        natives,
        Limits::default().enable_checks(),
        &Default::default(),
        project.root.clone(),
    ) {
        Ok(_) => panic!("loaded, though its top level refused"),
        Err(error) => error,
    };
    let skate_program::LoadError::Trap(trap) = &error else {
        panic!("not a trap: {error}");
    };
    assert_eq!(
        trap.to_string(),
        "shouting refused
    at loud (src/index.sk8:2:23)
error[E0001]: shouting isn't allowed here
    src/index.sk8:2:23: shouts
    src/index.sk8:1:1: said quietly first
    src/elsewhere.sk8:2:23: and in a file that isn't there
    note: A note.
    help: say it quietly"
    );
}
