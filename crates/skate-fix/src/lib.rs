//! The fix stage of `skate check --write`: applies the mechanical fixes
//! diagnostics suggest.
//!
//! Only a fix marked [`Applicability::Mechanical`] is applied: meaning-
//! preserving and unambiguous, such as adding a missing `;` or an import
//! only one file offers. Anything that needs a decision is left for the
//! reader, who sees it as a suggestion.

use std::collections::BTreeMap;

use skate_diagnostics::{Applicability, Diagnostic, FileId};

/// Applies one round of the mechanical fixes in `found` to `texts`, the
/// current text of each file being fixed, and returns how many
/// diagnostics it fixed. A fix that overlaps one already chosen is left
/// for the next round, which sees the changed text.
pub fn apply(texts: &mut BTreeMap<FileId, String>, found: &[Diagnostic]) -> usize {
    let mut edits: BTreeMap<FileId, Vec<(usize, usize, String)>> = BTreeMap::new();
    let mut fixed = 0;
    for diagnostic in found {
        let Some(help) = diagnostic
            .help
            .iter()
            .find(|help| help.applicability == Applicability::Mechanical && !help.edits.is_empty())
        else {
            continue;
        };
        // Every edit must land in a file being fixed.
        if !help
            .edits
            .iter()
            .all(|edit| texts.contains_key(&edit.span.file))
        {
            continue;
        }
        let new: Vec<(FileId, usize, usize, String)> = help
            .edits
            .iter()
            .map(|edit| {
                (
                    edit.span.file,
                    edit.span.start,
                    edit.span.end,
                    edit.replacement.clone(),
                )
            })
            .collect();
        // Identical edits count once.
        let overlaps = new.iter().any(|(file, start, end, text)| {
            edits.get(file).is_some_and(|list| {
                list.iter()
                    .any(|(s, e, t)| (s, e, t) != (start, end, text) && start < e && s < end)
            })
        });
        if overlaps {
            continue;
        }
        for (file, start, end, text) in new {
            let list = edits.entry(file).or_default();
            if !list.contains(&(start, end, text.clone())) {
                list.push((start, end, text));
            }
        }
        fixed += 1;
    }
    for (file, mut list) in edits {
        list.sort_by_key(|(start, end, _)| (*start, *end));
        let text = texts.get_mut(&file).expect("checked above");
        for (start, end, replacement) in list.into_iter().rev() {
            text.replace_range(start..end, &replacement);
        }
    }
    fixed
}
