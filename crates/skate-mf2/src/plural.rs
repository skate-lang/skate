//! Plural categories: which of CLDR's `zero`, `one`, `two`, `few`,
//! `many` and `other` a number takes in a language, from ICU4X's rules
//! (`icu_plurals`, its compiled CLDR data).
//!
//! A number arrives as the text Skate shows it as (`3`, `-1`, `2.50`),
//! which is exact, so a `decimal`'s trailing zeros count as CLDR says
//! they do: English `1` is `one`, but `1.0` is `other`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use fixed_decimal::Decimal;
use icu_locale_core::Locale;
use icu_plurals::{PluralCategory, PluralOperands, PluralRules};

thread_local! {
    /// Each language's rules, made once per thread.
    static RULES: RefCell<HashMap<String, Option<Rc<PluralRules>>>> = RefCell::new(HashMap::new());
}

/// The cardinal rules for `locale`, a BCP 47 tag; `None` when it isn't
/// one. A language CLDR has no rules for gets the root's: everything is
/// `other`.
fn find_rules(locale: &str) -> Option<Rc<PluralRules>> {
    if let Some(found) = RULES.with(|rules| rules.borrow().get(locale).cloned()) {
        return found;
    }
    let made = Locale::try_from_str(locale)
        .ok()
        .and_then(|parsed| PluralRules::try_new_cardinal((&parsed).into()).ok())
        .map(Rc::new);
    RULES.with(|rules| rules.borrow_mut().insert(locale.to_string(), made.clone()));
    made
}

/// The category `number` (written as Skate shows a number) takes in
/// `locale`: `"one"`, `"few"`, … `None` when either isn't what it should
/// be.
pub fn find_category(locale: &str, number: &str) -> Option<&'static str> {
    let rules = find_rules(locale)?;
    let decimal = Decimal::try_from_str(number).ok()?;
    let operands = PluralOperands::from(&decimal);
    Some(show_category(rules.category_for(operands)))
}

/// The categories `locale`'s rules use, `other` always among them, in
/// CLDR's order: `zero`, `one`, `two`, `few`, `many`, `other`.
pub fn list_categories(locale: &str) -> Vec<&'static str> {
    let Some(rules) = find_rules(locale) else {
        return vec!["other"];
    };
    let used: Vec<PluralCategory> = rules.categories().collect();
    ORDER
        .iter()
        .filter(|(category, _)| used.contains(category))
        .map(|(_, name)| *name)
        .collect()
}

/// The smallest whole number `locale` puts in `category`, below a
/// million: `None` when none is, which is how the checker tells a
/// category no count of things reaches in practice (French `many`,
/// first at 1,000,000) from one a sentence needs.
pub fn find_smallest_integer(locale: &str, category: &str) -> Option<u64> {
    let rules = find_rules(locale)?;
    let wanted = PluralCategory::get_for_cldr_string(category)?;
    (0..1_000_000u64).find(|&n| rules.category_for(n) == wanted)
}

/// Whether a variant's key is the number itself, as MF2 matches a key
/// such as `0` before any category: the same value, however it's
/// written (`1` and `1.0`).
pub fn is_same_number(key: &str, number: &str) -> bool {
    let normal = |text: &str| -> Option<String> {
        let text = text.strip_prefix('+').unwrap_or(text);
        let (negative, digits) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let valid = !whole.is_empty()
            && whole.bytes().all(|b| b.is_ascii_digit())
            && fraction.bytes().all(|b| b.is_ascii_digit());
        if !valid {
            return None;
        }
        let whole = whole.trim_start_matches('0');
        let fraction = fraction.trim_end_matches('0');
        let zero = whole.is_empty() && fraction.is_empty();
        let sign = if negative && !zero { "-" } else { "" };
        Some(format!("{sign}{whole}.{fraction}"))
    };
    match (normal(key), normal(number)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

const ORDER: [(PluralCategory, &str); 6] = [
    (PluralCategory::Zero, "zero"),
    (PluralCategory::One, "one"),
    (PluralCategory::Two, "two"),
    (PluralCategory::Few, "few"),
    (PluralCategory::Many, "many"),
    (PluralCategory::Other, "other"),
];

fn show_category(category: PluralCategory) -> &'static str {
    ORDER
        .iter()
        .find(|(c, _)| *c == category)
        .map_or("other", |(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_has_one_and_other() {
        assert_eq!(find_category("en", "1"), Some("one"));
        assert_eq!(find_category("en", "0"), Some("other"));
        assert_eq!(find_category("en", "2"), Some("other"));
        // A visible fraction digit makes it `other`.
        assert_eq!(find_category("en", "1.0"), Some("other"));
        assert_eq!(list_categories("en"), ["one", "other"]);
    }

    #[test]
    fn french_counts_zero_as_one() {
        assert_eq!(find_category("fr", "0"), Some("one"));
        assert_eq!(find_category("fr", "1"), Some("one"));
        assert_eq!(find_category("fr", "2"), Some("other"));
        assert_eq!(find_category("fr", "1000000"), Some("many"));
        assert_eq!(find_smallest_integer("fr", "many"), None);
        assert_eq!(find_smallest_integer("fr", "one"), Some(0));
    }

    #[test]
    fn polish_has_few_for_two_to_four() {
        assert_eq!(find_category("pl", "1"), Some("one"));
        assert_eq!(find_category("pl", "2"), Some("few"));
        assert_eq!(find_category("pl", "4"), Some("few"));
        assert_eq!(find_category("pl", "5"), Some("many"));
        assert_eq!(find_category("pl", "22"), Some("few"));
        assert_eq!(find_smallest_integer("pl", "many"), Some(0));
        assert_eq!(list_categories("pl"), ["one", "few", "many", "other"]);
    }

    #[test]
    fn a_number_matches_its_own_key_however_written() {
        assert!(is_same_number("1", "1"));
        assert!(is_same_number("1", "1.0"));
        assert!(is_same_number("0", "-0"));
        assert!(!is_same_number("1", "10"));
        assert!(!is_same_number("one", "1"));
    }
}
