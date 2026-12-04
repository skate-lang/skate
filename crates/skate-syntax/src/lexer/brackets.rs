//! Pairs up brackets after lexing, so the parser can look past a balanced
//! group in one step (e.g. to tell a lambda `(x) =>` from a parenthesised
//! expression) and recover at the right closing bracket.

use crate::SyntaxKind::{self, *};

fn closer(open: SyntaxKind) -> Option<SyntaxKind> {
    match open {
        L_PAREN => Some(R_PAREN),
        L_BRACK => Some(R_BRACK),
        L_CURLY => Some(R_CURLY),
        INTERPOLATION_START => Some(INTERPOLATION_END),
        _ => None,
    }
}

fn is_closer(kind: SyntaxKind) -> bool {
    matches!(kind, R_PAREN | R_BRACK | R_CURLY | INTERPOLATION_END)
}

/// For each token, the index of its partner bracket, if it has one.
///
/// A closer that doesn't match the innermost open bracket pairs with an
/// open bracket further out if one matches (abandoning the ones in
/// between, which stay unpaired); otherwise it stays unpaired itself.
/// Interpolations always pair correctly, because the lexer only produces an
/// interpolation's `}` when the braces inside it balance.
pub(super) fn match_brackets(kinds: &[SyntaxKind]) -> Vec<Option<usize>> {
    let mut matching = vec![None; kinds.len()];
    let mut open: Vec<usize> = Vec::new();
    for (index, &kind) in kinds.iter().enumerate() {
        if closer(kind).is_some() {
            open.push(index);
        } else if is_closer(kind) {
            if let Some(position) = open
                .iter()
                .rposition(|&opener| closer(kinds[opener]) == Some(kind))
            {
                let opener = open[position];
                open.truncate(position);
                matching[opener] = Some(index);
                matching[index] = Some(opener);
            }
        }
    }
    matching
}
