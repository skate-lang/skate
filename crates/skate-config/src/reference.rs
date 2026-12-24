//! The `skate.toml` reference: a Markdown page for each table of the
//! file, written from the schema the parser and `skate explain config`
//! read too, so the three can't disagree. The pages are
//! `docs/<minor>/tools/skate-toml/<page>.md`; a test in
//! `skate-conformance` checks the committed ones against what this writes
//! now, and `make docs` writes them again. The tables the schema doesn't
//! describe have pages written by hand ([`list_hand_written_tables`]).

use crate::packages::{DEPENDENCY_KEYS, PACKAGE_KEYS, PACKAGES_KEYS};
use crate::schema::{
    DEVELOPMENT, Kind, PARAMETERS, PRODUCTION, PROFILE, PROFILE_SECTIONS, SCRIPT,
    SCRIPT_ENTRYPOINT, SCRIPT_SECTIONS, SECTIONS, Section, Setting, must_declare,
};

/// One page of the reference.
#[derive(Debug)]
pub struct ReferencePage {
    /// Its file's name in `tools/skate-toml/`, without `.md`: `server`.
    pub name: String,
    /// The page, as Markdown.
    pub text: String,
}

/// The tables whose pages are written by hand, since the schema doesn't
/// describe them, each with the keys the parser accepts in it: its page
/// gives each key a heading whose id is the key. A dependency's keys are
/// those of its entry, `'@acme.billing' = { git = …, version = … }`.
pub fn list_hand_written_tables() -> Vec<(&'static str, &'static [&'static str])> {
    vec![
        ("package", PACKAGE_KEYS),
        ("dependencies", DEPENDENCY_KEYS),
        ("packages", PACKAGES_KEYS),
    ]
}

/// Settings refused unless others are written beside them, so the
/// example of each writes those too.
const WRITTEN_WITH: &[(&str, &[&str])] = &[
    ("trustedProxies", &["forwardedHeader", "scheme"]),
    ("forwardedHeader", &["trustedProxies", "scheme"]),
    ("scheme", &["trustedProxies", "forwardedHeader"]),
    ("rotateLog", &["logFile", "keepLogs"]),
    ("keepLogs", &["logFile", "rotateLog"]),
];

/// Every page the schema writes, in the order of the annotated file:
/// a page for each section name, the top-level `[files]` and a
/// profile's `[profiles.<name>.files]` on one; then a profile's own
/// settings, its parameters, and the declared scripts.
pub fn write_reference_pages() -> Vec<ReferencePage> {
    let mut names: Vec<&str> = SECTIONS.iter().map(|s| s.name).collect();
    for section in PROFILE_SECTIONS {
        if !names.contains(&section.name) {
            names.push(section.name);
        }
    }
    let mut pages: Vec<ReferencePage> = names.into_iter().map(write_table_page).collect();
    pages.push(write_profiles_page());
    pages.push(write_parameters_page());
    pages.push(write_scripts_page());
    pages
}

/// Where a section is written: `[files]`, or a profile's, or a script's.
struct Place {
    /// The table as a reader writes it, with `<name>` for the profile's
    /// or the script's: `profiles.<name>.files`.
    table: String,
    section: &'static Section,
    /// Whether it's a profile's.
    profile: bool,
}

impl Place {
    /// The table as an example writes it: the `production` profile's,
    /// or a script called `prune`.
    fn write_example_table(&self) -> String {
        self.table
            .replace("profiles.<name>", &format!("profiles.{PRODUCTION}"))
            .replace("scripts.<name>", "scripts.prune")
    }
}

/// The page's file name for a section's name: `event-streams` for
/// `eventStreams`.
fn write_page_name(section: &str) -> String {
    let mut name = String::new();
    for c in section.chars() {
        if c.is_ascii_uppercase() {
            name.push('-');
            name.push(c.to_ascii_lowercase());
        } else {
            name.push(c);
        }
    }
    name
}

/// Whether every setting of a script's section is the same as one of
/// the program's sections of that name, so its page can say so rather
/// than describe them again.
fn shares_settings(section: &Section) -> bool {
    section.settings.iter().all(|setting| {
        SECTIONS
            .iter()
            .chain(PROFILE_SECTIONS)
            .filter(|s| s.name == section.name)
            .flat_map(|s| s.settings)
            .any(|other| other.name == setting.name && other.doc == setting.doc)
    })
}

fn list_places(name: &str) -> Vec<Place> {
    let mut places = Vec::new();
    if let Some(section) = SECTIONS.iter().find(|s| s.name == name) {
        places.push(Place {
            table: name.to_string(),
            section,
            profile: false,
        });
    }
    if let Some(section) = PROFILE_SECTIONS.iter().find(|s| s.name == name) {
        places.push(Place {
            table: format!("profiles.<name>.{name}"),
            section,
            profile: true,
        });
    }
    if let Some(section) = SCRIPT_SECTIONS.iter().find(|s| s.name == name)
        && shares_settings(section)
    {
        places.push(Place {
            table: format!("scripts.<name>.{name}"),
            section,
            profile: false,
        });
    }
    places
}

/// A section's page: what it's for in each place it's written, then
/// each of its settings under its own heading.
fn write_table_page(name: &'static str) -> ReferencePage {
    let places = list_places(name);
    let mut out = format!("# [{name}]\n\n");
    if let [place] = places.as_slice() {
        out.push_str(&format!("{}\n\n", join_lines(place.section.doc)));
    } else {
        for place in &places {
            out.push_str(&format!(
                "- **`[{}]`**: {}\n",
                place.table,
                join_lines(place.section.doc)
            ));
        }
        out.push('\n');
    }
    if !places.iter().any(|place| !place.profile) {
        out.push_str(&format!(
            "Each profile has its own, `[profiles.<name>.{name}]`: \
             `[profiles.{PRODUCTION}.{name}]` for the built-in `{PRODUCTION}` profile \
             ([*Profiles*](../skate-toml.md#profiles)). Written at the top of the file, `[{name}]` is \
             refused (E0704), since it would belong to no profile in particular.\n\n"
        ));
    }
    for place in &places {
        if !place.section.details.is_empty() {
            out.push_str(&format!("{}\n\n", place.section.details.trim_end()));
        }
    }
    // Each setting once, in the order the places list them.
    let mut settings: Vec<&'static Setting> = Vec::new();
    for place in &places {
        for setting in place.section.settings {
            if !settings.iter().any(|s| s.name == setting.name) {
                settings.push(setting);
            }
        }
    }
    write_index(
        &mut out,
        &settings.iter().map(|s| s.name).collect::<Vec<_>>(),
    );
    for setting in settings {
        let wherever: Vec<&Place> = places
            .iter()
            .filter(|place| {
                place
                    .section
                    .settings
                    .iter()
                    .any(|s| s.name == setting.name)
            })
            .collect();
        write_entry(&mut out, setting, &wherever, "", 2);
    }
    ReferencePage {
        name: write_page_name(name),
        text: finish(out),
    }
}

/// `[profiles.<name>]`: what a profile is, its own settings, and links
/// to its sections' pages.
fn write_profiles_page() -> ReferencePage {
    let mut out = format!("# [{}]\n\n{}\n\n", PROFILE.name, join_lines(PROFILE.doc));
    if !PROFILE.details.is_empty() {
        out.push_str(&format!("{}\n\n", PROFILE.details.trim_end()));
    }
    let tables: Vec<String> = PROFILE_SECTIONS
        .iter()
        .map(|s| s.name)
        .chain([PARAMETERS.name])
        .map(|name| format!("[`{name}`]({}.md)", write_page_name(name)))
        .collect();
    out.push_str(&format!(
        "A profile's sections are `[profiles.<name>.<section>]`, each on its own page: {}. \
         Its own settings, outside any section, are below, under `[profiles.<name>]`.\n\n",
        tables.join(" · ")
    ));
    let place = Place {
        table: "profiles.<name>".to_string(),
        section: &PROFILE,
        profile: true,
    };
    write_index(
        &mut out,
        &PROFILE.settings.iter().map(|s| s.name).collect::<Vec<_>>(),
    );
    for setting in PROFILE.settings {
        write_entry(&mut out, setting, &[&place], "", 2);
    }
    ReferencePage {
        name: PROFILE.name.to_string(),
        text: finish(out),
    }
}

/// `[profiles.<name>.parameters]`: the app's own values, whose names
/// are its own.
fn write_parameters_page() -> ReferencePage {
    let name = PARAMETERS.name;
    let mut out = format!("# [{name}]\n\n{}\n\n", join_lines(PARAMETERS.doc));
    out.push_str(&format!(
        "Each profile has its own, `[profiles.<name>.{name}]`, with names the app chooses: \
         nothing in this table is a setting of Skate's.\n\n"
    ));
    if !PARAMETERS.details.is_empty() {
        out.push_str(&format!("{}\n\n", PARAMETERS.details.trim_end()));
    }
    out.push_str(&format!(
        "```toml\n[profiles.{PRODUCTION}.{name}]\npayments = 'live'\n```\n"
    ));
    ReferencePage {
        name: name.to_string(),
        text: finish(out),
    }
}

/// `[scripts.<name>]`: a declared script's `entrypoint`, and its
/// sections, which link to the program's where they're the same.
fn write_scripts_page() -> ReferencePage {
    let mut out = format!("# [{}]\n\n{}\n\n", SCRIPT.name, join_lines(SCRIPT.doc));
    out.push_str(
        "Each script has its own table, `[scripts.<name>]`, named by what `skate run` is given: \
         `[scripts.prune]` is `skate run prune`.\n\n",
    );
    if !SCRIPT.details.is_empty() {
        out.push_str(&format!("{}\n\n", SCRIPT.details.trim_end()));
    }
    let index: Vec<&str> = SCRIPT
        .settings
        .iter()
        .map(|s| s.name)
        .chain(SCRIPT_SECTIONS.iter().map(|s| s.name))
        .collect();
    write_index(&mut out, &index);
    let place = Place {
        table: "scripts.<name>".to_string(),
        section: &SCRIPT,
        profile: false,
    };
    for setting in SCRIPT.settings {
        write_entry(&mut out, setting, &[&place], "", 2);
    }
    for section in SCRIPT_SECTIONS {
        out.push_str(&format!(
            "## {0} {{#{0}}}\n\n`[scripts.<name>.{0}]`: {1}\n\n",
            section.name,
            join_lines(section.doc)
        ));
        if !section.details.is_empty() {
            out.push_str(&format!("{}\n\n", section.details.trim_end()));
        }
        if shares_settings(section) {
            let page = write_page_name(section.name);
            let links: Vec<String> = section
                .settings
                .iter()
                .map(|s| format!("[`{0}`]({page}.md#{0})", s.name))
                .collect();
            out.push_str(&format!(
                "Its settings are those of [`[{0}]`]({page}.md): {1}.\n\n",
                section.name,
                join_words(&links)
            ));
        } else {
            let place = Place {
                table: format!("scripts.<name>.{}", section.name),
                section,
                profile: false,
            };
            let prefix = format!("{}.", section.name);
            for setting in section.settings {
                write_entry(&mut out, setting, &[&place], &prefix, 3);
            }
        }
    }
    ReferencePage {
        name: SCRIPT.name.to_string(),
        text: finish(out),
    }
}

/// The line of links to a page's entries.
fn write_index(out: &mut String, names: &[&str]) {
    if names.is_empty() {
        return;
    }
    let links: Vec<String> = names
        .iter()
        .map(|name| format!("[`{name}`](#{name})"))
        .collect();
    out.push_str(&format!("**On this page:** {}\n\n", links.join(" · ")));
}

/// One setting's entry: its heading, what it does, its value, its
/// default and where it's written, and an example; then, for a table
/// such as `queue`, each of its own settings the same way, a level down.
fn write_entry(out: &mut String, setting: &Setting, places: &[&Place], prefix: &str, level: usize) {
    let id = format!("{prefix}{}", setting.name);
    out.push_str(&format!(
        "{} {id} {{#{id}}}\n\n{}\n\n",
        "#".repeat(level),
        capitalise(&join_lines(setting.doc))
    ));
    if !setting.details.is_empty() {
        out.push_str(&format!("{}\n\n", setting.details.trim_end()));
    }
    out.push_str(&format!("- **Value:** {}\n", setting.kind.describe()));
    match (setting.default, setting.development) {
        (Some(default), None) => out.push_str(&format!("- **Default:** `{default}`\n")),
        (Some(default), Some(development)) => out.push_str(&format!(
            "- **Default:** `{default}` in `{PRODUCTION}`, `{development}` in `{DEVELOPMENT}`\n"
        )),
        // What happens without it is said above.
        (None, _) => {}
    }
    let tables: Vec<String> = places
        .iter()
        .map(|place| format!("`[{}]`", place.table))
        .collect();
    let mut wherever = format!("- **Where:** {}", join_words(&tables));
    if let Some(place) = places.iter().find(|place| place.profile) {
        let section = place.section.name;
        let required = !std::ptr::eq(place.section, &PROFILE)
            && match setting.kind {
                Kind::Table(inner) => inner.iter().any(|s| must_declare(section, s)),
                _ => must_declare(section, setting),
            };
        wherever.push_str(if required {
            ". A profile you declare must set it (E0705)"
        } else {
            ". Optional in a profile you declare"
        });
    }
    out.push_str(&format!("{wherever}.\n\n"));
    if let Some(place) = places.first() {
        write_example(out, setting, place, prefix);
    }
    if let Kind::Table(inner) = setting.kind {
        let prefix = format!("{id}.");
        for inner in inner {
            write_entry(out, inner, places, &prefix, level + 1);
        }
    }
}

/// A TOML block setting `setting` in `place`'s table: to its default,
/// or where that says nothing (an empty list, or none), to an example.
fn write_example(out: &mut String, setting: &Setting, place: &Place, prefix: &str) {
    let partners = WRITTEN_WITH
        .iter()
        .find(|(name, _)| *name == setting.name)
        .map_or(&[][..], |(_, partners)| *partners);
    // The key within the table: `queue.capacity` for a table's own
    // setting, the setting's name otherwise. A script's `daemon.` is its
    // table, not part of the key.
    let key = if prefix.is_empty()
        || place
            .table
            .ends_with(&format!(".{}", prefix.trim_end_matches('.')))
    {
        setting.name.to_string()
    } else {
        format!("{prefix}{}", setting.name)
    };
    let mut lines = Vec::new();
    for written in place.section.settings {
        if written.name == setting.name {
            lines.push(format!("{key} = {}", show_value(setting)));
        } else if partners.contains(&written.name) {
            lines.push(format!("{} = {}", written.name, show_value(written)));
        }
    }
    if lines.is_empty() {
        lines.push(format!("{key} = {}", show_value(setting)));
    }
    // A script's section is refused without the script's file.
    let script = if place.table.starts_with("scripts.<name>.") {
        format!(
            "[scripts.prune]\n{} = {}\n\n",
            SCRIPT_ENTRYPOINT.name,
            SCRIPT_ENTRYPOINT.kind.example()
        )
    } else {
        String::new()
    };
    out.push_str(&format!(
        "```toml\n{script}[{}]\n{}\n```\n\n",
        place.write_example_table(),
        lines.join("\n")
    ));
}

fn show_value(setting: &Setting) -> String {
    match setting.default {
        Some(default) if default != "[]" => default.to_string(),
        _ => setting.kind.example(),
    }
}

/// A doc's lines, written for a comment 72 characters wide, as one
/// paragraph.
fn join_lines(doc: &str) -> String {
    doc.lines().map(str::trim).collect::<Vec<_>>().join(" ")
}

/// `a`, `a and b`, `a, b, and c`.
fn join_words(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [first, last] => format!("{first} and {last}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The page with one newline at its end.
fn finish(out: String) -> String {
    format!("{}\n", out.trim_end())
}
