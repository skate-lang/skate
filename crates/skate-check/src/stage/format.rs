//! Format: the one canonical Skate layout (from `skate-format`). Needs
//! only a parse, so it runs on a file with type errors too, and leaves a
//! file with syntax errors alone (validate reports those).

use skate_diagnostics::Diagnostic;

use super::validate::Validated;
use crate::sources::Sources;

/// F0001 for each requested file that isn't formatted.
pub fn check(sources: &Sources, validated: &Validated) -> Vec<Diagnostic> {
    validated
        .ids
        .iter()
        .filter_map(|(path, id)| {
            skate_format::unformatted(*id, &validated.files.get(*id).name, &sources.texts[path])
        })
        .collect()
}

/// Formats every requested file that parses; returns how many changed.
pub fn write(sources: &mut Sources) -> usize {
    let mut changed = 0;
    for text in sources.texts.values_mut() {
        if let Ok(formatted) = skate_format::format(text)
            && formatted != *text
        {
            *text = formatted;
            changed += 1;
        }
    }
    changed
}
