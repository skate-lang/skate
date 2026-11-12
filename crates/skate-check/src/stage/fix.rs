//! Fix: applies the mechanical fixes validate and lint suggest (from
//! `skate-fix`). It changes files, so it runs only under `--write`.

use std::collections::BTreeMap;

use skate_diagnostics::Diagnostic;

use super::validate::Validated;
use crate::sources::Sources;

/// One round of fixes to `sources`, from what `validated` and the lints
/// found in them; returns how many problems it fixed.
pub fn run(sources: &mut Sources, validated: &Validated, found: &[Diagnostic]) -> usize {
    let mut texts: BTreeMap<_, String> = validated
        .ids
        .iter()
        .map(|(path, id)| (*id, sources.texts[path].clone()))
        .collect();
    // `skate.toml` too: its own fixes, such as naming the Skate version.
    if let (Some(id), Some(config)) = (validated.config, &sources.config) {
        texts.insert(id, config.text.clone());
    }
    let fixed = skate_fix::apply(&mut texts, found);
    if let (Some(id), Some(config)) = (validated.config, &mut sources.config) {
        config.text = texts.remove(&id).expect("the config's text");
    }
    for (path, id) in &validated.ids {
        sources
            .texts
            .insert(path.clone(), texts.remove(id).expect("a text per id"));
    }
    fixed
}
