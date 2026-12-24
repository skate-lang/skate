//! A `Diagnostic` from `@skate.diagnostics` built with a literal `code`:
//! the code is a name the author picks (`duplicateRoute`), which `refuse`
//! prefixes with who refused, so one that isn't a single word (a letter,
//! then letters, digits, `-` and `_`) is refused
//! here, when the program is checked, rather than by `refuse` as the
//! program loads. A code built while the program runs is `refuse`'s to
//! check. The standard library writes Skate's own codes (`E0692`), held
//! to the error index by a test instead.

use super::*;
use crate::collect::span;
use skate_diagnostics::error_index::is_library_name;
use skate_diagnostics::{Applicability, Diagnostic, Edit};

/// `code` written as such a name, when its words can be read from it:
/// the part after a package's name as written when that's already one
/// (`@acme.table/duplicate_route` is `duplicate_route`), and otherwise
/// its words in lowerCamelCase, the convention (`two words` is
/// `twoWords`).
fn suggest_library_code(code: &str) -> Option<String> {
    let local = code.rsplit('/').next().unwrap_or(code);
    if is_library_name(local) {
        return Some(local.to_string());
    }
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    for c in local.chars() {
        if !c.is_ascii_alphanumeric() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            continue;
        }
        if c.is_ascii_uppercase() && word.chars().last().is_some_and(|l| l.is_ascii_lowercase()) {
            words.push(std::mem::take(&mut word));
        }
        word.push(c);
    }
    if !word.is_empty() {
        words.push(word);
    }
    let mut fixed = String::new();
    for (i, word) in words.iter().enumerate() {
        let lower = word.to_ascii_lowercase();
        if i == 0 {
            fixed.push_str(&lower);
        } else {
            let mut chars = lower.chars();
            fixed.extend(chars.next().map(|c| c.to_ascii_uppercase()));
            fixed.push_str(chars.as_str());
        }
    }
    is_library_name(&fixed).then_some(fixed)
}

impl Checker<'_> {
    /// E0778 for `Diagnostic({ code: '…', … })` whose literal code isn't
    /// one word, outside the standard library.
    pub(super) fn check_diagnostic_code(&mut self, decl: TypeDeclId, record: &SyntaxNode) {
        let declared = self.sig.types.decl(decl);
        if declared.name != "Diagnostic"
            || self.program.info(declared.file).module != "@skate.diagnostics"
            || self.program.info(self.file()).is_std
        {
            return;
        }
        let file = self.file();
        for field in record.children().filter(|c| c.kind() == OBJECT_FIELD) {
            if !matches!(object_key(&field), Some((name, _)) if name == "code") {
                continue;
            }
            let Some(value) = field.children().filter(|c| is_expr(c.kind())).last() else {
                continue;
            };
            if value.kind() != LITERAL {
                continue;
            }
            let Some(code) = string_value(value.text().to_string().trim()) else {
                continue;
            };
            if is_library_name(&code) {
                continue;
            }
            let at = span(file, trimmed_range(&value));
            let diagnostic = Diagnostic::error(
                "E0778",
                format!("`{code}` can't be a diagnostic's code"),
            )
            .primary(at, "not one word")
            .note(
                "A code is one word: a letter, then letters, digits, `-` and `_`, such as `duplicateRoute`. When the program is refused, Skate shows it after your package's name, or `app` for the app's own code (`app/duplicateRoute`), so you don't write a package's name, and the code can be typed after `skate explain`.",
            );
            let diagnostic = match suggest_library_code(&code) {
                Some(fixed) => diagnostic.suggest(
                    format!("write it as `'{fixed}'`"),
                    [Edit::replace(at, format!("'{fixed}'"))],
                    Applicability::NeedsReview,
                ),
                None => diagnostic
                    .help("write one word that says what's wrong, such as `'duplicateRoute'`"),
            };
            self.analysis.diagnostics.push(diagnostic);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_suggested_as_the_name_its_words_make() {
        assert_eq!(
            suggest_library_code("@acme.table/duplicate_route").as_deref(),
            Some("duplicate_route")
        );
        assert_eq!(
            suggest_library_code("duplicate route").as_deref(),
            Some("duplicateRoute")
        );
        assert_eq!(
            suggest_library_code("Duplicate.Route!").as_deref(),
            Some("duplicateRoute")
        );
        assert_eq!(suggest_library_code("42").as_deref(), None);
        assert_eq!(suggest_library_code("").as_deref(), None);
    }
}
