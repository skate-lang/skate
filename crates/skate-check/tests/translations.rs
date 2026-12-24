//! `skate check --translations`, end to end, against the projects in
//! `corpus/lint/translations` (English and French complete, Polish
//! partial) and `corpus/features/translated_messages` (a regional
//! `fr-CA` that takes its missing messages from `fr`). Every expected report is
//! written out here, by hand.

use std::path::Path;
use std::process::Command;

/// `skate check --no-format <args>`, run from the repository's root:
/// standard output, and the exit status.
fn run(args: &[&str]) -> (String, i32) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .current_dir(&root)
        .arg("--no-format")
        .args(args)
        .env_remove("CI")
        .output()
        .expect("skate-check runs");
    let text = String::from_utf8(output.stdout).expect("UTF-8");
    (text, output.status.code().unwrap_or(-1))
}

const LINT: &str = "corpus/lint/translations";
const SITE: &str = "corpus/features/translated_messages";

/// The default view: each partial language's missing messages, with the
/// default's text and where each comes from. French is complete, so
/// it isn't listed; the exit status is the check's, which the project's
/// warnings fail.
#[test]
fn missing_lists_each_partial_languages_gaps() {
    let (report, code) = run(&["--translations", LINT]);
    assert_eq!(
        report,
        "pl (Polish): 2 of 4 messages missing
  i18n/pages
    welcome    ← en  Welcome, {$name}!
    signed-in  ← en  You're signed in, {$name}.
"
    );
    assert_eq!(code, 1);
}

/// A regional message file's missing messages come from its language's, and
/// say so; a project without warnings passes.
#[test]
fn missing_says_where_a_gap_is_filled_from() {
    let (report, code) = run(&["--translations=missing", SITE]);
    assert_eq!(
        report,
        "fr-CA (French (fr-CA)): 5 of 6 messages missing
  i18n/site
    visits     ← fr  {$count :integer} visits
    price      ← fr  Membership: {$amount :number}
    rules      ← fr  Please read {#link}the rules for {$name}{/link} first.
    greeting   ← fr  Hello, {$name}!
    form.sign  ← fr  Sign the book
"
    );
    assert_eq!(code, 0);
}

/// A complete language asked for by name has nothing missing.
#[test]
fn missing_for_a_complete_language_is_nothing() {
    let (report, _) = run(&["--translations", "--locale", "fr", LINT]);
    assert_eq!(report, "fr (French): nothing missing\n");
}

/// `all` for one language: every message, its own wording, the first
/// line of one that chooses between variants.
#[test]
fn all_shows_one_languages_every_message() {
    let (report, _) = run(&["--translations=all", "--locale", "fr", LINT]);
    assert_eq!(
        report,
        "fr (French): 4 messages
  i18n/pages
    title        Livre d’or
    welcome      Bienvenue !
    signed-in    .input {$gender :string} …
    entry-count  .input {$count :integer} …
"
    );
}

/// `all` for two languages: side by side, a missing message shown as an
/// arrow to where it comes from.
#[test]
fn all_puts_two_languages_side_by_side() {
    let (report, _) = run(&[
        "--translations=all",
        "--locale",
        "en",
        "--locale",
        "pl",
        LINT,
    ]);
    assert_eq!(
        report,
        "i18n/pages   en                          pl
title        Guestbook                   Księga gości
welcome      Welcome, {$name}!           ← en
signed-in    You're signed in, {$name}.  ← en
entry-count  .input {$count :integer} …  .input {$count :integer} …
"
    );
}

/// `--match` narrows to keys as the file writes them, `*` across dots;
/// a pattern that matches nothing is said so, and so is a locale that
/// isn't served.
#[test]
fn match_narrows_and_reports_what_finds_nothing() {
    let (report, _) = run(&[
        "--translations=all",
        "--locale",
        "pl",
        "--locale",
        "it",
        "--match",
        "entry*",
        "--match",
        "nope*",
        LINT,
    ]);
    assert_eq!(
        report,
        "pl (Polish): 1 message
  i18n/pages
    entry-count  .input {$count :integer} …
No message's key matches `--match nope*`.
`--locale it` isn't served: no message file is in it.
"
    );
}

/// A word that names no file is a prefix: only its group is reported,
/// and one the program doesn't name is said so.
#[test]
fn a_prefix_chooses_the_group() {
    let (report, _) = run(&["--translations", LINT, "i18n/pages", "i18n/other"]);
    assert_eq!(
        report,
        "pl (Polish): 2 of 4 messages missing
  i18n/pages
    welcome    ← en  Welcome, {$name}!
    signed-in  ← en  You're signed in, {$name}.
`i18n/other` isn't a prefix the program's `addMessages` names.
"
    );
}

/// With `--format json`, the report is the document's `translations`,
/// beside the diagnostics, each message with the file and line its text
/// is from.
#[test]
fn json_gives_the_report_as_data() {
    let (report, code) = run(&["--format=json", "--translations", LINT]);
    assert_eq!(code, 1);
    let document: serde_json::Value = serde_json::from_str(&report).expect("JSON");
    assert!(
        document["diagnostics"]
            .as_array()
            .is_some_and(|d| !d.is_empty())
    );
    assert_eq!(
        document["translations"],
        serde_json::json!({
            "view": "missing",
            "locales": [{
                "locale": "pl",
                "language": "Polish",
                "complete": false,
                "messages": [
                    {
                        "prefix": "i18n/pages",
                        "key": "welcome",
                        "own": false,
                        "from": "en",
                        "text": "Welcome, {$name}!",
                        "file": "i18n/pages.en.mf2",
                        "line": 7,
                        "sourceText": "Welcome, {$name}!",
                    },
                    {
                        "prefix": "i18n/pages",
                        "key": "signed-in",
                        "own": false,
                        "from": "en",
                        "text": "You're signed in, {$name}.",
                        "file": "i18n/pages.en.mf2",
                        "line": 11,
                        "sourceText": "You're signed in, {$name}.",
                    },
                ],
            }],
            "unmatchedPatterns": [],
            "unservedLocales": [],
            "unknownPrefixes": [],
        })
    );
}

/// `all` as data marks each message's own wording and names the file
/// an inherited one comes from.
#[test]
fn json_all_names_where_each_message_comes_from() {
    let (report, _) = run(&[
        "--format=json",
        "--translations=all",
        "--locale",
        "fr-CA",
        "--match",
        "title",
        "--match",
        "greeting",
        SITE,
    ]);
    let document: serde_json::Value = serde_json::from_str(&report).expect("JSON");
    assert_eq!(
        document["translations"]["locales"][0]["messages"],
        serde_json::json!([
            {
                "prefix": "i18n/site",
                "key": "title",
                "own": true,
                "from": "fr-CA",
                "text": "Livre d’or (Québec)",
                "file": "i18n/site.fr-CA.mf2",
                "line": 5,
                "sourceText": "Guestbook",
            },
            {
                "prefix": "i18n/site",
                "key": "greeting",
                "own": false,
                "from": "fr",
                "text": "Bonjour, {$name} !",
                "file": "i18n/site.fr.mf2",
                "line": 8,
                "sourceText": "Hello, {$name}!",
            },
        ])
    );
}
