//! The lint stage: `skate check --no-format` on the projects in
//! `corpus/lint`, with the human report snapshotted beside the exit code.

use std::path::Path;
use std::process::Command;

fn run(project: &Path, args: &[&str]) -> (String, i32) {
    let output = Command::new(env!("CARGO_BIN_EXE_skate-check"))
        .arg("--no-format")
        .arg(project)
        .args(args)
        .env_remove("CI")
        .output()
        .expect("skate-check runs");
    // The human report is on stderr, JSON on stdout.
    let mut text = String::from_utf8(output.stdout).expect("UTF-8");
    text.push_str(&String::from_utf8(output.stderr).expect("UTF-8"));
    (text, output.status.code().unwrap_or(-1))
}

#[test]
fn reports_each_lint() {
    insta::glob!("../../../corpus/lint", "*/skate.toml", |config| {
        let project = config.parent().expect("a project directory");
        let (report, code) = run(project, &[]);
        insta::assert_snapshot!(format!("exit {code}\n{report}"));
    });
}

#[test]
fn json_uses_the_shared_document() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/lint/findings");
    let (report, code) = run(&project, &["--format=json", "--quiet"]);
    assert_eq!(code, 1);
    let report: serde_json::Value = serde_json::from_str(&report).expect("JSON");
    let codes: Vec<&str> = report["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter_map(|d| d["code"].as_str())
        .collect();
    for code in [
        "L0001", "L0002", "L0003", "L0004", "L0005", "L0006", "L0007", "L0008", "L0009", "N0001",
    ] {
        assert!(codes.contains(&code), "{code} missing from {codes:?}");
    }
}

/// L0002 names exactly the locals nothing reads where a name can be left
/// out: a local constant, a destructured field, `match` and `is`
/// bindings. Never a parameter, a `for` variable, an array pattern's
/// elements, a lambda's parameter or a field named beside a rest; and
/// `allow` silences the ones it names. The nearest wrong answers: every
/// local (would add `unread`, `item`, `first`, `second`, `each`,
/// `secret`), the old constants-only lint (would drop `name`, `card`
/// and `transfer`), or sparing the entrypoint's private `main`, which
/// the server called before it read `app` (would drop `main`).
#[test]
fn unused_names_are_reported_where_a_name_can_go() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/lint/findings");
    let (report, _) = run(&project, &["--format=json", "--quiet"]);
    let report: serde_json::Value = serde_json::from_str(&report).expect("JSON");
    let mut names: Vec<String> = report["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter(|d| d["code"] == "L0002")
        .filter_map(|d| d["message"].as_str())
        .map(str::to_string)
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "`card` is never used",
            "`label` is never used",
            "`name` is never used",
            "`third` is never used",
            "`transfer` is never used",
            "`unused` is never used",
            "the function `helper` is never used",
            "the function `main` is never used",
        ]
    );
}

/// L0003 (`language/collections`, *Sorting*) names each
/// dropped value of a call that does nothing else, with the call's own
/// text in the fix. A `self` function giving back its `mutable`
/// receiver's type, as `sort` does, is told to keep it in that binding;
/// `sort` with its comparison left to its default is lowered with the
/// default in a block, and found the same. The nearest wrong answers:
/// reading only a bare call (would drop line 197, `items.sort()`),
/// offering the binding's fix to a parameter or to a value of another
/// type (lines 199 and 201), or counting `pop`, which changes `items`,
/// or a comparison that can panic (would add lines 204 and 205).
#[test]
fn dropped_values_are_reported_with_the_fix() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/lint/findings");
    let (report, _) = run(&project, &["--format=json", "--quiet"]);
    let report: serde_json::Value = serde_json::from_str(&report).expect("JSON");
    let found: Vec<(u64, String, String)> = report["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter(|d| d["code"] == "L0003")
        .map(|d| {
            (
                d["labels"][0]["span"]["startLine"].as_u64().unwrap_or(0),
                d["notes"][0].as_str().unwrap_or("").to_string(),
                d["help"][0]["message"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    let nothing_else = |name: &str| {
        format!(
            "`{name}` has no other effect: it doesn't change anything it's given or do any I/O, so a call does nothing if its value isn't used."
        )
    };
    let kept = "`sort` returns a new `integer[]` and doesn't change `items`, so a call does nothing if its value isn't used.";
    assert_eq!(
        found,
        [
            (
                45,
                nothing_else("trim"),
                "use the value, such as `constant result = who.trim();`, or remove the call"
                    .to_string()
            ),
            (
                197,
                kept.to_string(),
                "keep what `sort` returns: `items = items.sort();`".to_string()
            ),
            (
                198,
                kept.to_string(),
                "keep what `sort` returns: `items = items.sort((a, b) => b.compare(a));`"
                    .to_string()
            ),
            (
                199,
                nothing_else("sort"),
                "use the value, such as `constant result = given.sort();`, or remove the call"
                    .to_string()
            ),
            (
                201,
                nothing_else("split"),
                "use the value, such as `constant result = line.split(',');`, or remove the call"
                    .to_string()
            ),
        ]
    );
}

/// L0024 (`language/templates`) names each `\n`, `\t` and
/// `\r` in a bare template, at its own column, and nothing else. The
/// nearest wrong answers: reading `\\n` as a backslash before `\n`
/// (would add a fourth, at column 69), one warning per template (would
/// drop two), or looking inside labelled templates too (`clean` holds
/// `\n` in a `regex`, an `html` and a `sql` template, and `\\n`).
#[test]
fn string_escapes_in_bare_templates_are_reported() {
    let columns = |project: &str| {
        let project = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/lint")
            .join(project);
        let (report, _) = run(&project, &["--format=json", "--quiet"]);
        let report: serde_json::Value = serde_json::from_str(&report).expect("JSON");
        report["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .filter(|d| d["code"] == "L0024")
            .map(|d| {
                let at = &d["labels"][0]["span"];
                (
                    d["message"].as_str().unwrap_or("").to_string(),
                    at["startColumn"].as_u64().unwrap_or(0),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        columns("findings"),
        [
            (
                "`\\n` in a text template is a backslash and `n`, not a line break".to_string(),
                58
            ),
            (
                "`\\t` in a text template is a backslash and `t`, not a tab".to_string(),
                60
            ),
            (
                "`\\r` in a text template is a backslash and `r`, not a carriage return"
                    .to_string(),
                66
            ),
        ]
    );
    assert_eq!(columns("clean"), []);
}

/// L0012 (`language/doc-comments`) names exactly the doc links that
/// name nothing, each with the
/// nearest name as its fix where there is one. The nearest wrong
/// answers: resolving a renamed import by its old name (would drop
/// `Money`), letting a link see another file's private type (would drop
/// `lib.money.Ledger`), treating Markdown's own links, code spans and
/// escaped brackets as links (would add `code`, `0`, `Name`), resolving
/// a file named without its `.sk8` (would drop `lib.money`), or not
/// counting a link as a use of the import it names (would add an L0001
/// for `Duration`, which only a link uses).
#[test]
fn doc_links_that_name_nothing_are_reported() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/lint/doc_links");
    let (report, _) = run(&project, &["--format=json", "--quiet"]);
    let report: serde_json::Value = serde_json::from_str(&report).expect("JSON");
    let diagnostics = report["diagnostics"].as_array().expect("diagnostics");
    let found: Vec<(String, String)> = diagnostics
        .iter()
        .map(|d| {
            let fix = d["help"]
                .as_array()
                .and_then(|help| help.first())
                .and_then(|help| help["edits"].as_array())
                .and_then(|edits| edits.first())
                .and_then(|edit| edit["replacement"].as_str())
                .unwrap_or("")
                .to_string();
            (d["message"].as_str().unwrap_or("").to_string(), fix)
        })
        .collect();
    let expected = [
        (
            "this doc comment links to `Amont`, which isn't a name this file can see",
            "Amount",
        ),
        (
            "this doc comment links to `Amount.cent`, which isn't a name this file can see",
            "Amount.cents",
        ),
        (
            "this doc comment links to `Nothing`, which isn't a name this file can see",
            "",
        ),
        (
            "this doc comment links to `lib.money.Ledger`, which its file doesn't export",
            "",
        ),
        (
            "this doc comment links to `Money`, which isn't a name this file can see",
            "",
        ),
        (
            "this doc comment links to the file `lib.money` without its `.sk8`",
            ".sk8",
        ),
    ];
    let expected: Vec<(String, String)> = expected
        .iter()
        .map(|(message, fix)| (message.to_string(), fix.to_string()))
        .collect();
    assert_eq!(found, expected);
}

/// L0025 (`crates/skate-diagnostics/codes/L0025.md`) names a position
/// kept by hand beside a `for` over an array, and no tally. The
/// nearest wrong answers: flagging any counter stepped in a loop (would
/// add `clean`'s `offers` and `read`, which count some iterations, and
/// `seen`, read only after the loop), a rule looser in any one of its
/// conditions (each other counter in `tallies` breaks exactly one),
/// `index` where the step comes first (the fix would number lines from
/// 0), or offering a rewrite after a `continue`, where only the reader
/// knows which number was meant.
#[test]
fn a_position_kept_by_hand_is_reported_and_a_tally_is_not() {
    let read = |project: &str| {
        let project = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/lint")
            .join(project);
        let (report, _) = run(&project, &["--format=json", "--quiet"]);
        let report: serde_json::Value = serde_json::from_str(&report).expect("JSON");
        let source = std::fs::read_to_string(project.join("src/index.sk8")).expect("source");
        report["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .filter(|d| d["code"] == "L0025")
            .map(|d| {
                let help = &d["help"][0];
                let mut fixed = source.clone();
                let mut edits: Vec<&serde_json::Value> =
                    help["edits"].as_array().into_iter().flatten().collect();
                edits.sort_by_key(|edit| edit["span"]["start"].as_u64());
                for edit in edits.iter().rev() {
                    let start = edit["span"]["start"].as_u64().unwrap() as usize;
                    let end = edit["span"]["end"].as_u64().unwrap() as usize;
                    fixed.replace_range(start..end, edit["replacement"].as_str().unwrap());
                }
                (
                    d["message"].as_str().unwrap_or("").to_string(),
                    help["message"].as_str().unwrap_or("").to_string(),
                    (!edits.is_empty()).then_some(fixed),
                )
            })
            .collect::<Vec<_>>()
    };
    let found = read("findings");
    let [(numbered, renumber, Some(fixed)), (kept, both, None)] = &found[..] else {
        panic!("two L0025 warnings, the first with a fix: {found:?}");
    };
    assert_eq!(
        numbered,
        "`number` is kept by hand as each item's position: use `text.split('\\n').enumerate()`"
    );
    assert_eq!(
        renumber,
        "loop over `text.split('\\n').enumerate()` and read `index + 1` for `number`"
    );
    let start = fixed
        .find("export constant numberLines")
        .expect("numberLines");
    let end = start + fixed[start..].find("\n};\n").expect("its end") + 4;
    assert_eq!(
        &fixed[start..end],
        "export constant numberLines = (text: string): Numbered[] => {
    mutable kept: Numbered[] = [];
    for (constant { index, item as line } in text.split('\\n').enumerate()) {
        if (line.length > 0) {
            kept.push(Numbered({ line: index + 1, text: line }));
        }
    }
    return kept;
};
"
    );
    assert_eq!(
        kept,
        "`at` falls behind each item's position after a `continue`: use `rows.enumerate()`"
    );
    assert_eq!(
        both,
        "for each item's position, loop over `for (constant { index, item as line } in rows.enumerate())` and read `index` for `at`; to number only the items that aren't skipped, filter them first: `for (constant { index, item as line } in rows.filter((line) => line != 'bb').enumerate())`"
    );
    assert_eq!(read("clean"), []);
}

#[test]
fn a_project_with_errors_isnt_linted() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/semantic/err/types");
    let (report, code) = run(&project, &[]);
    assert_eq!(code, 1);
    assert!(
        report.contains("not linted: lints need a program with no errors"),
        "{report}"
    );
    assert!(!report.contains("warning[L"), "{report}");
}

#[test]
fn no_lint_leaves_the_lints_out() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/lint/findings");
    let (report, _) = run(&project, &["--no-lint"]);
    assert!(!report.contains("[L0"), "{report}");
}

/// A translator's warnings, each where it's earned and silenced where a
/// reasoned `allow` says so: `welcome`'s `$name` missing from French
/// (L0015; `signed-in`'s `$gender` is acknowledged), Polish lacking
/// `welcome` (L0016; `signed-in` is acknowledged), Polish lacking `few`
/// (L0017; French `many`, first at a million, isn't needed), and a
/// `fallback` entry for a complete language (L0018). The nearest wrong
/// answers: an `allow` ignored, French `many` required, or the
/// acknowledged missing messages reported.
#[test]
fn translations_warn_where_a_visitor_would_see_the_gap() {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/lint/translations");
    let (report, code) = run(&project, &["--format=json", "--quiet"]);
    assert_eq!(code, 1);
    let report: serde_json::Value = serde_json::from_str(&report).expect("JSON");
    let mut found: Vec<String> = report["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .map(|d| {
            format!(
                "{} {}",
                d["code"].as_str().unwrap_or(""),
                d["message"].as_str().unwrap_or("")
            )
        })
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            "L0015 `welcome` takes `$name` in `en` but not in `fr`",
            "L0016 `i18n/pages.pl.mf2` has no `welcome`",
            "L0017 `entry-count` in `pl` has no variant for `few` (2, …)",
            "L0018 the fallback entry `fr: 'en'` changes nothing",
        ]
    );
}
