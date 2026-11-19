//! What a translator's catalogs give the program beyond its types: the
//! partial languages announced when it starts. The checks of the
//! catalogs themselves are `corpus/features/*/rejects` and
//! `corpus/lint/translations`.

use std::path::Path;

use skate_semantics::{Program, Project};

fn analyze(project: &str) -> skate_semantics::Analysis {
    let config = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus")
        .join(project)
        .join("skate.toml");
    let project = Project::from_config(&config).expect("a project");
    let program = Program::load(&project).expect("its files");
    skate_semantics::analyze(&program)
}

/// Polish lacks two of the four messages, `welcome` and `signed-in`,
/// and no `fallback` entry says where they come from, so it's announced
/// with the decided text. `# allow L0016` acknowledges a gap for the
/// check, not for the announcement: a visitor still sees English. The
/// nearest wrong answers: counting the acknowledged gap out (1 of 4,
/// 75%), or announcing French, which is complete.
#[test]
fn a_partial_language_is_announced_with_what_to_do() {
    let analysis = analyze("lint/translations");
    assert_eq!(
        analysis.module.announcements,
        [[
            "Polish is served with only 50% of its messages translated",
            "2 of 4 messages in i18n/pages.pl.mf2 are missing, so Polish visitors",
            "see them in English (the default) instead.",
            "To fix it, do one of:",
            "  - translate the missing messages (`skate check --translations --locale pl`",
            "    lists them with the English text);",
            "  - if another language should fill the gaps, name it: fallback = { pl: 'fr' };",
            "  - if English is acceptable here, say so: fallback = { pl: 'en' };",
            "  - if Polish isn't ready to be served, move i18n/pages.pl.mf2 out of the",
            "    folder addMessages reads.",
        ]]
    );
}

/// A regional catalog's gaps are filled by its language's catalog, and a
/// language `fallback` names is filled by that one: neither is
/// announced.
#[test]
fn gaps_filled_by_choice_are_not_announced() {
    let analysis = analyze("features/translated_messages");
    assert!(
        analysis.module.announcements.is_empty(),
        "{:?}",
        analysis.module.announcements
    );
}
