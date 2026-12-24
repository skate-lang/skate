//! Locales: which served message file suits a visitor, where a message a
//! message file lacks comes from, and how a number is written in a language.
//!
//! Matching is RFC 4647's lookup with likely subtags (ICU4X's CLDR
//! data): `zh-TW` is `zh-Hant-TW`, so it finds `zh-Hant`, and a tag
//! never reaches a message file of another script (`sr-Latn` doesn't get
//! `sr`, which is Cyrillic). A `fallback` entry names the language for
//! one a tag's shape can't reach (`gsw`, Swiss German, to `de`), and
//! everything ends at the default.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use fixed_decimal::Decimal;
use icu_decimal::DecimalFormatter;
use icu_locale::LocaleExpander;
use icu_locale::subtags::{Language, Region, Script};
use icu_locale_core::{LanguageIdentifier, Locale};

/// A tag's language, script and region, with the likely ones filled in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Likely {
    language: Language,
    script: Option<Script>,
    region: Option<Region>,
}

/// `tag` read as a BCP 47 language identifier, with its likely script
/// and region added; `None` when it isn't one.
fn find_likely(tag: &str) -> Option<(LanguageIdentifier, Likely)> {
    let written = LanguageIdentifier::try_from_str(tag).ok()?;
    let mut full = written.clone();
    LocaleExpander::new_common().maximize(&mut full);
    let likely = Likely {
        language: full.language,
        script: full.script,
        region: full.region,
    };
    Some((written, likely))
}

/// Whether two tags are the same, as tags compare: case aside.
pub fn is_same_tag(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The tags an `Accept-Language` header asks for, best first: each
/// `tag;q=0.8` by its quality (1 when none is given), ties in the order
/// written. `*`, a quality of 0 and anything that isn't a tag are left
/// out.
pub fn read_accept_language(header: &str) -> Vec<String> {
    let mut asked: Vec<(u32, usize, String)> = Vec::new();
    for (index, part) in header.split(',').enumerate() {
        let mut pieces = part.split(';');
        let tag = pieces.next().unwrap_or_default().trim();
        if tag.is_empty() || tag == "*" {
            continue;
        }
        let mut quality = 1000;
        for parameter in pieces {
            let Some((name, value)) = parameter.split_once('=') else {
                continue;
            };
            if name.trim().eq_ignore_ascii_case("q") {
                quality = read_quality(value.trim()).unwrap_or(0);
            }
        }
        if quality == 0 || LanguageIdentifier::try_from_str(tag).is_err() {
            continue;
        }
        asked.push((quality, index, tag.to_string()));
    }
    asked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    asked.into_iter().map(|(_, _, tag)| tag).collect()
}

/// A quality value in thousandths: `0.8` is 800. RFC 9110 allows up to
/// three decimals, and at most 1.
fn read_quality(text: &str) -> Option<u32> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if fraction.len() > 3 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let whole: u32 = whole.parse().ok()?;
    let fraction: u32 = format!("{fraction:0<3}").parse().ok()?;
    let value = whole * 1000 + fraction;
    (value <= 1000).then_some(value)
}

/// What a translator serves, for choosing among it.
#[derive(Debug, Clone)]
pub struct Served<'a> {
    /// Every message file's locale, as its file names it.
    pub locales: &'a [String],
    /// `fallback`'s entries: a language and the one to serve for it.
    pub fallback: &'a [(String, String)],
    pub default: &'a str,
}

impl Served<'_> {
    /// The served locale written as `tag`, case aside.
    fn find(&self, tag: &str) -> Option<&str> {
        self.locales
            .iter()
            .find(|served| is_same_tag(served, tag))
            .map(String::as_str)
    }

    /// The served locale for a visitor: the one they chose
    /// (`preferred`), else the best for what their browser asks for
    /// (`header`, an `Accept-Language`), in its order, else the default.
    pub fn match_locale(&self, header: Option<&str>, preferred: Option<&str>) -> String {
        let asked = preferred
            .map(str::to_string)
            .into_iter()
            .chain(header.map(read_accept_language).unwrap_or_default());
        for tag in asked {
            if let Some(found) = self.match_tag(&tag, 0) {
                return found;
            }
        }
        self.default.to_string()
    }

    /// The served locale for one tag: itself; else one of its language
    /// and script whose region is the tag's or none; else through a
    /// `fallback` entry for it or a shorter form of it.
    fn match_tag(&self, tag: &str, depth: usize) -> Option<String> {
        if let Some(found) = self.find(tag) {
            return Some(found.to_string());
        }
        let (_, wanted) = find_likely(tag)?;
        let mut best: Option<(u8, &str)> = None;
        for served in self.locales {
            let Some((written, likely)) = find_likely(served) else {
                continue;
            };
            if likely.language != wanted.language || likely.script != wanted.script {
                continue;
            }
            let rank = match written.region {
                Some(region) if Some(region) == wanted.region => 0,
                Some(_) => continue,
                // The language with its script written (`zh-Hant`) before
                // the bare language.
                None if written.script.is_some() => 1,
                None => 2,
            };
            if best.is_none_or(|(r, _)| rank < r) {
                best = Some((rank, served));
            }
        }
        if let Some((_, found)) = best {
            return Some(found.to_string());
        }
        if depth > self.fallback.len() {
            return None;
        }
        let target = self.find_fallback(tag)?;
        self.match_tag(target, depth + 1)
    }

    /// The `fallback` entry for `tag`, or for a shorter form of it
    /// (`gsw-CH` finds `gsw`).
    fn find_fallback(&self, tag: &str) -> Option<&str> {
        let mut tag = tag;
        loop {
            if let Some((_, to)) = self
                .fallback
                .iter()
                .find(|(from, _)| is_same_tag(from, tag))
            {
                return Some(to);
            }
            tag = &tag[..tag.rfind('-')?];
        }
    }

    /// Where a message `locale` lacks comes from, in order: `locale`,
    /// the shorter forms of it that are served and in its script
    /// (`fr-CA`, then `fr`), then each one's `fallback` entry's chain,
    /// then the default. Each locale once.
    pub fn list_chain(&self, locale: &str) -> Vec<String> {
        let mut chain: Vec<String> = Vec::new();
        self.extend_chain(locale, &mut chain);
        if !chain.iter().any(|c| is_same_tag(c, self.default)) {
            chain.push(self.default.to_string());
        }
        chain
    }

    /// [`Served::list_chain`] without the default it ends at unless
    /// something on the way names it: the locales a missing message is
    /// taken from by choice, a regional message file's language or a
    /// `fallback` entry.
    pub fn list_chosen_chain(&self, locale: &str) -> Vec<String> {
        let mut chain: Vec<String> = Vec::new();
        self.extend_chain(locale, &mut chain);
        chain
    }

    fn extend_chain(&self, locale: &str, chain: &mut Vec<String>) {
        let script = find_likely(locale).map(|(_, likely)| likely.script);
        let mut own: Vec<String> = Vec::new();
        let mut tag = locale;
        loop {
            if let Some(found) = self.find(tag)
                && find_likely(found).map(|(_, likely)| likely.script) == script
                && !chain.iter().chain(&own).any(|c| is_same_tag(c, found))
            {
                own.push(found.to_string());
            }
            match tag.rfind('-') {
                Some(at) => tag = &tag[..at],
                None => break,
            }
        }
        chain.extend(own.iter().cloned());
        for served in own {
            let mut tag = served.as_str();
            let target = loop {
                if let Some((_, to)) = self
                    .fallback
                    .iter()
                    .find(|(from, _)| is_same_tag(from, tag))
                {
                    break Some(to.clone());
                }
                match tag.rfind('-') {
                    Some(at) => tag = &tag[..at],
                    None => break None,
                }
            };
            if let Some(target) = target
                && !chain.iter().any(|c| is_same_tag(c, &target))
            {
                self.extend_chain(&target, chain);
            }
        }
    }
}

/// Whether `locale` is written right to left: Arabic, Hebrew, …, by its
/// likely script.
pub fn is_right_to_left(locale: &str) -> bool {
    LanguageIdentifier::try_from_str(locale)
        .is_ok_and(|id| icu_locale::LocaleDirectionality::new_common().is_right_to_left(&id))
}

/// A language's name in English, for a message to a developer: `Italian`
/// for `it`. A region is shown as its tag: `fr-CA` is `French (fr-CA)`,
/// not `Canadian French`. A language not in the list is its tag, in backticks.
pub fn name_language(tag: &str) -> String {
    const NAMES: &[(&str, &str)] = &[
        ("ar", "Arabic"),
        ("bg", "Bulgarian"),
        ("bn", "Bengali"),
        ("ca", "Catalan"),
        ("cs", "Czech"),
        ("cy", "Welsh"),
        ("da", "Danish"),
        ("de", "German"),
        ("el", "Greek"),
        ("en", "English"),
        ("eo", "Esperanto"),
        ("es", "Spanish"),
        ("et", "Estonian"),
        ("eu", "Basque"),
        ("fa", "Persian"),
        ("fi", "Finnish"),
        ("fr", "French"),
        ("ga", "Irish"),
        ("gl", "Galician"),
        ("gsw", "Swiss German"),
        ("he", "Hebrew"),
        ("hi", "Hindi"),
        ("hr", "Croatian"),
        ("hu", "Hungarian"),
        ("id", "Indonesian"),
        ("is", "Icelandic"),
        ("it", "Italian"),
        ("ja", "Japanese"),
        ("ko", "Korean"),
        ("lt", "Lithuanian"),
        ("lv", "Latvian"),
        ("ms", "Malay"),
        ("mt", "Maltese"),
        ("nb", "Norwegian Bokmål"),
        ("nl", "Dutch"),
        ("nn", "Norwegian Nynorsk"),
        ("no", "Norwegian"),
        ("pl", "Polish"),
        ("pt", "Portuguese"),
        ("ro", "Romanian"),
        ("ru", "Russian"),
        ("sk", "Slovak"),
        ("sl", "Slovenian"),
        ("sr", "Serbian"),
        ("sv", "Swedish"),
        ("sw", "Swahili"),
        ("ta", "Tamil"),
        ("th", "Thai"),
        ("tr", "Turkish"),
        ("uk", "Ukrainian"),
        ("ur", "Urdu"),
        ("vi", "Vietnamese"),
        ("zh", "Chinese"),
    ];
    let language = tag.split('-').next().unwrap_or(tag);
    match NAMES
        .iter()
        .find(|(code, _)| code.eq_ignore_ascii_case(language))
    {
        Some((_, name)) if is_same_tag(language, tag) => name.to_string(),
        Some((_, name)) => format!("{name} ({tag})"),
        None => format!("`{tag}`"),
    }
}

thread_local! {
    /// Each language's number formatter, made once per thread.
    static FORMATTERS: RefCell<HashMap<String, Option<Rc<DecimalFormatter>>>> =
        RefCell::new(HashMap::new());
}

/// `number` (as Skate shows a number: `1234`, `-2.50`) written as
/// `locale` writes it, every digit kept: `1,234` in English, `1 234` in
/// French. `None` when either isn't what it should be.
pub fn format_number(locale: &str, number: &str) -> Option<String> {
    let found = FORMATTERS.with(|f| f.borrow().get(locale).cloned());
    let formatter = match found {
        Some(formatter) => formatter,
        None => {
            let made = Locale::try_from_str(locale)
                .ok()
                .and_then(|parsed| {
                    DecimalFormatter::try_new((&parsed).into(), Default::default()).ok()
                })
                .map(Rc::new);
            FORMATTERS.with(|f| f.borrow_mut().insert(locale.to_string(), made.clone()));
            made
        }
    }?;
    let decimal = Decimal::try_from_str(number).ok()?;
    Some(formatter.format_to_string(&decimal))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| t.to_string()).collect()
    }

    #[test]
    fn a_header_is_read_best_first() {
        assert_eq!(
            read_accept_language("fr-CA, fr;q=0.9, en;q=0.8, de;q=0, *;q=0.5"),
            ["fr-CA", "fr", "en"]
        );
        // Ties keep the order written; no quality is 1.
        assert_eq!(
            read_accept_language("de;q=0.5, it, es;q=0.5"),
            ["it", "de", "es"]
        );
        assert_eq!(read_accept_language("not a tag, en"), ["en"]);
    }

    #[test]
    fn a_tag_finds_its_script_never_another() {
        let locales = tags(&["en", "zh-Hans", "zh-Hant", "sr"]);
        let served = Served {
            locales: &locales,
            fallback: &[],
            default: "en",
        };
        assert_eq!(served.match_locale(Some("zh-TW"), None), "zh-Hant");
        assert_eq!(served.match_locale(Some("zh-CN"), None), "zh-Hans");
        assert_eq!(served.match_locale(Some("zh"), None), "zh-Hans");
        // Serbian in Latin script doesn't get the Cyrillic message file.
        assert_eq!(served.match_locale(Some("sr-Latn"), None), "en");
    }

    #[test]
    fn a_region_finds_its_own_message_file_or_its_language() {
        let locales = tags(&["en", "fr", "fr-CA"]);
        let served = Served {
            locales: &locales,
            fallback: &[],
            default: "en",
        };
        assert_eq!(served.match_locale(Some("fr-CA"), None), "fr-CA");
        assert_eq!(served.match_locale(Some("fr-BE"), None), "fr");
        assert_eq!(served.match_locale(Some("de, fr-ca;q=0.5"), None), "fr-CA");
        assert_eq!(served.match_locale(Some("de"), None), "en");
        // The visitor's own choice first.
        assert_eq!(served.match_locale(Some("fr"), Some("en-GB")), "en");
        assert_eq!(served.list_chain("fr-CA"), ["fr-CA", "fr", "en"]);
    }

    #[test]
    fn a_fallback_entry_reaches_what_a_tag_cant() {
        let locales = tags(&["en", "de", "fr"]);
        let fallback = vec![("gsw".to_string(), "de".to_string())];
        let served = Served {
            locales: &locales,
            fallback: &fallback,
            default: "en",
        };
        assert_eq!(served.match_locale(Some("gsw-CH"), None), "de");
        let locales = tags(&["en", "de", "gsw"]);
        let served = Served {
            locales: &locales,
            fallback: &fallback,
            default: "en",
        };
        assert_eq!(served.list_chain("gsw"), ["gsw", "de", "en"]);
    }

    #[test]
    fn numbers_are_written_as_the_language_writes_them() {
        assert_eq!(format_number("en", "1234").as_deref(), Some("1,234"));
        assert_eq!(format_number("en", "-2.50").as_deref(), Some("-2.50"));
        assert_eq!(format_number("de", "1234.5").as_deref(), Some("1.234,5"));
        assert_eq!(format_number("fr", "1234").as_deref(), Some("1\u{202f}234"));
        assert!(is_right_to_left("ar"));
        assert!(!is_right_to_left("fr"));
    }
}
