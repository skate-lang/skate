//! N0001: `${` in a text or `html` template, which shows a `$` before
//! the value: right for a price, but also what a JavaScript habit types
//! for a plain interpolation. (In `sql` it's an error, from the checker.)

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId};
use skate_syntax::SyntaxKind::*;
use skate_syntax::SyntaxNode;

use crate::span;

pub(crate) fn find_dollar_before_interpolation(file: FileId, root: &SyntaxNode) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for template in root.descendants().filter(|n| n.kind() == TEMPLATE_LITERAL) {
        let label = template
            .children()
            .find(|c| c.kind() == NAME_REF)
            .map(|label| label.text().to_string());
        if label.as_deref() == Some("sql") {
            continue;
        }
        let parts: Vec<SyntaxNode> = template.children().collect();
        for pair in parts.windows(2) {
            let [text, interpolation] = pair else {
                continue;
            };
            if text.kind() != TEMPLATE_FRAGMENT
                || interpolation.kind() != TEMPLATE_INTERPOLATION
                || !text.text().to_string().ends_with('$')
            {
                continue;
            }
            let dollar: usize = usize::from(text.text_range().end()) - 1;
            let interpolation_end: usize = interpolation.text_range().end().into();
            let shown = interpolation.text().to_string();
            found.push(
                Diagnostic::notice("N0001", format!("`${shown}` shows a `$` before the value"))
                    .primary(span(file, dollar..interpolation_end), "a `$`, then the interpolation")
                    .note("In Skate an interpolation is just `{…}`; the `$` is text. That's what you want for a price (`${price}` shows `$19.99`), but `${…}` from JavaScript templates would show a stray `$`.")
                    .suggest(
                        "if the `$` isn't meant to show, remove it",
                        [Edit::delete(span(file, dollar..dollar + 1))],
                        Applicability::NeedsReview,
                    ),
            );
        }
    }
    found
}
