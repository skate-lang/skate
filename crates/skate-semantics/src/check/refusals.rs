//! A `Diagnostic` from `@skate.diagnostics` built with a literal `code`:
//! the code is a name the author picks (`duplicateRoute`), which `refuse`
//! prefixes with who refused, so one that isn't such a name is refused
//! here, when the program is checked, rather than by `refuse` as the
//! program loads. A code built while the program runs is `refuse`'s to
//! check. The standard library writes Skate's own codes (`E0692`), held
//! to the catalogue by a test instead.

use super::*;
use crate::collect::span;
use skate_diagnostics::{Applicability, Diagnostic, Edit};

/// Whether `code` is a name a library may give a diagnostic: a
/// lower-case letter, then letters and digits. The runtime holds codes
/// to the same rule.
pub(crate) fn is_library_code(code: &str) -> bool {
    let mut chars = code.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_alphanumeric())
        && code.len() <= 64
}

/// `code` written as such a name, when its words can be read from it:
/// `duplicate_route`, `Duplicate-Route` and `@acme.table/duplicateRoute`
/// are `duplicateRoute`.
fn suggest_library_code(code: &str) -> Option<String> {
    let local = code.rsplit('/').next().unwrap_or(code);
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
    // A code like Skate's own, `E0304`, has no words to read.
    let letters = fixed.chars().filter(char::is_ascii_alphabetic).count();
    (is_library_code(&fixed) && letters > 1).then_some(fixed)
}

impl Checker<'_> {
    /// E0778 for `Diagnostic({ code: '…', … })` whose literal code isn't
    /// a name, outside the standard library.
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
            if is_library_code(&code) {
                continue;
            }
            let at = span(file, trimmed_range(&value));
            let diagnostic = Diagnostic::error(
                "E0778",
                format!("`{code}` can't be a diagnostic's code"),
            )
            .primary(at, "not a name in lowerCamelCase")
            .note(
                "A code is a name that starts with a lower-case letter and has only letters and digits (lowerCamelCase), such as `duplicateRoute`. When the program is refused, Skate shows it after your package's name, or `app` for the app's own code (`app/duplicateRoute`), so it can't pass for one of Skate's codes or another package's.",
            );
            let diagnostic = match suggest_library_code(&code) {
                Some(fixed) => diagnostic.suggest(
                    format!("write it as `'{fixed}'`"),
                    [Edit::replace(at, format!("'{fixed}'"))],
                    Applicability::NeedsReview,
                ),
                None => diagnostic
                    .help("write a name that says what's wrong, such as `'duplicateRoute'`"),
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
            suggest_library_code("duplicate_route").as_deref(),
            Some("duplicateRoute")
        );
        assert_eq!(
            suggest_library_code("Duplicate-Route").as_deref(),
            Some("duplicateRoute")
        );
        assert_eq!(
            suggest_library_code("@acme.table/duplicateRoute").as_deref(),
            Some("duplicateRoute")
        );
        assert_eq!(suggest_library_code("E0304").as_deref(), None);
        assert_eq!(suggest_library_code("42").as_deref(), None);
        assert_eq!(suggest_library_code("").as_deref(), None);
    }
}
