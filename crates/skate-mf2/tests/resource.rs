//! Message resource files, rule by rule of the pinned grammar
//! (`data/message-resources/resource.abnf`): the head, entries,
//! multi-line values, escapes, sections, comments and metadata, and what
//! each mistake reports. Expectations are written by hand; the rendered
//! diagnostics are snapshots, read when accepted.

use skate_diagnostics::{Diagnostic, Files, render_human};
use skate_mf2::message::{Body, Part};
use skate_mf2::resource::{Item, Resource};
use skate_mf2::{parse_resource, write_value};

fn read(text: &str) -> (Resource, Vec<Diagnostic>) {
    let mut files = Files::new();
    let file = files.add("i18n/pages.en.mf2", text);
    parse_resource(text, file)
}

/// A file that must read cleanly.
fn read_clean(text: &str) -> Resource {
    let (resource, diagnostics) = read(text);
    assert!(diagnostics.is_empty(), "{}", render(text, &diagnostics));
    assert_eq!(resource.write(), text, "the file must write back as it was");
    resource
}

fn render(text: &str, diagnostics: &[Diagnostic]) -> String {
    let mut files = Files::new();
    files.add("i18n/pages.en.mf2", text);
    render_human(diagnostics, &files, false)
}

/// The codes a file reports, and the rendered report.
fn report(text: &str) -> (Vec<String>, String) {
    let (resource, diagnostics) = read(text);
    assert_eq!(
        resource.write(),
        text,
        "a file with errors still writes back as it was"
    );
    (
        diagnostics.iter().map(|d| d.code.clone()).collect(),
        render(text, &diagnostics),
    )
}

/// Each entry's key and the text MF2 reads.
fn entries(resource: &Resource) -> Vec<(String, String)> {
    resource
        .list_entries()
        .map(|e| (e.show_key(), e.value.text.clone()))
        .collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

// ---- resource-head ----

#[test]
fn the_head_holds_comments_then_metadata_then_the_separator() {
    let text =
        "# The guestbook's pages.\n# Translated by Ann.\n\n@locale en\n---\n\ntitle = Guestbook\n";
    let resource = read_clean(text);
    assert_eq!(resource.head.comments.len(), 1);
    assert_eq!(
        resource.head.comments[0].read_text(),
        "The guestbook's pages.\nTranslated by Ann."
    );
    let locale = resource.find_locale().unwrap();
    assert_eq!(locale.value.as_ref().unwrap().text, "en");
    assert_eq!(
        resource.head.source,
        "# The guestbook's pages.\n# Translated by Ann.\n\n@locale en\n---\n"
    );
    assert_eq!(entries(&resource), pairs(&[("title", "Guestbook")]));
}

#[test]
fn the_separator_may_have_trailing_spaces() {
    let resource = read_clean("@locale fr-CA\n---  \ntitle = Livre d’or\n");
    assert_eq!(
        resource.find_locale().unwrap().value.as_ref().unwrap().text,
        "fr-CA"
    );
    assert_eq!(entries(&resource), pairs(&[("title", "Livre d’or")]));
}

#[test]
fn a_head_without_locale_is_refused() {
    let (codes, shown) = report("@author Ann\n---\ntitle = Guestbook\n");
    assert_eq!(codes, ["E0741"]);
    insta::assert_snapshot!(shown);
}

#[test]
fn a_file_without_a_head_is_refused() {
    let (codes, shown) = report("title = Guestbook\n");
    assert_eq!(codes, ["E0741"]);
    insta::assert_snapshot!(shown);
}

#[test]
fn locale_without_a_separator_is_refused() {
    let (codes, shown) = report("@locale en\n\ntitle = Guestbook\n");
    assert_eq!(codes, ["E0741"]);
    insta::assert_snapshot!(shown);
}

#[test]
fn a_stray_separator_is_refused() {
    let (codes, shown) = report("@locale en\n---\ntitle = Guestbook\n---\nback = Back\n");
    assert_eq!(codes, ["E0741"]);
    insta::assert_snapshot!(shown);
    // The entries on either side are still read.
    let (resource, _) = read("@locale en\n---\ntitle = Guestbook\n---\nback = Back\n");
    assert_eq!(
        entries(&resource),
        pairs(&[("title", "Guestbook"), ("back", "Back")])
    );
}

#[test]
fn an_entry_above_the_separator_is_refused() {
    let (codes, shown) = report("@locale en\ntitle = Guestbook\n---\n");
    assert_eq!(codes, ["E0741"]);
    insta::assert_snapshot!(shown);
}

#[test]
fn nothing_may_come_between_the_head_metadata_and_the_separator() {
    let (codes, shown) = report("@locale en\n# Ann's\n---\n");
    assert_eq!(codes, ["E0741"]);
    insta::assert_snapshot!("comment_in_head", shown);
    let (codes, shown) = report("@locale en\n\n---\n");
    assert_eq!(codes, ["E0741"]);
    insta::assert_snapshot!("blank_in_head", shown);
}

#[test]
fn locale_given_twice_is_refused() {
    let (codes, _) = report("@locale en\n@locale fr\n---\n");
    assert_eq!(codes, ["E0741"]);
}

// ---- entry ----

#[test]
fn spaces_around_the_equals_sign_are_optional() {
    let resource = read_clean("@locale en\n---\na=one\nb   =   two\nc\t=\tthree\n");
    assert_eq!(
        entries(&resource),
        pairs(&[("a", "one"), ("b", "two"), ("c", "three")])
    );
}

#[test]
fn an_empty_value_is_an_empty_message() {
    let resource = read_clean("@locale en\n---\nnothing =\n");
    assert_eq!(entries(&resource), pairs(&[("nothing", "")]));
}

#[test]
fn a_key_with_a_space_is_refused() {
    let (codes, shown) = report("@locale en\n---\nwelcome back = Welcome back!\n");
    assert_eq!(codes, ["E0740"]);
    insta::assert_snapshot!(shown);
}

#[test]
fn a_line_without_equals_is_refused() {
    let (codes, shown) = report("@locale en\n---\nWelcome back!\n");
    assert_eq!(codes, ["E0740"]);
    insta::assert_snapshot!(shown);
}

#[test]
fn a_symbol_in_a_key_is_refused() {
    let (codes, shown) = report("@locale en\n---\nbutton:save = Save\n");
    assert_eq!(codes, ["E0740"]);
    insta::assert_snapshot!(shown);
}

#[test]
fn the_same_key_twice_is_refused() {
    let (codes, shown) = report("@locale en\n---\ntitle = Guestbook\ntitle = Livre\n");
    assert_eq!(codes, ["E0744"]);
    insta::assert_snapshot!(shown);
}

#[test]
fn a_section_path_and_a_dotted_key_can_name_the_same_message() {
    let (codes, _) = report("@locale en\n---\nbutton.save = Save\n[button]\nsave = Keep\n");
    assert_eq!(codes, ["E0744"]);
}

// ---- value: multi-line values and trimming ----

#[test]
fn a_value_continues_on_indented_lines_each_trimmed() {
    let text = "@locale en\n---\nintro =\n    Welcome  \n\n  to the guestbook.\t\nnext = x\n";
    let resource = read_clean(text);
    // The empty line after `=` is dropped, each line loses its
    // indentation and trailing spaces, and the empty line between stays.
    assert_eq!(
        entries(&resource),
        pairs(&[("intro", "Welcome\n\nto the guestbook."), ("next", "x")])
    );
}

#[test]
fn empty_lines_after_a_value_belong_to_the_file_not_the_value() {
    let text = "@locale en\n---\na = one\n  two\n\n   \nb = three\n";
    let resource = read_clean(text);
    assert_eq!(
        entries(&resource),
        pairs(&[("a", "one\ntwo"), ("b", "three")])
    );
    let kinds: Vec<&str> = resource
        .items
        .iter()
        .map(|i| match i {
            Item::Entry(_) => "entry",
            Item::Blank(_) => "blank",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["entry", "blank", "blank", "entry"]);
}

#[test]
fn a_plural_message_reads_across_lines() {
    let text = "@locale en\n---\ncount =\n  .input {$count :integer}\n  .match $count\n  one {{{$count} entry}}\n  *   {{{$count} entries}}\n";
    let resource = read_clean(text);
    let entry = resource.find_entry("count").unwrap();
    assert_eq!(
        entry.value.text,
        ".input {$count :integer}\n.match $count\none {{{$count} entry}}\n*   {{{$count} entries}}"
    );
    let Body::Matcher(matcher) = &entry.message.as_ref().unwrap().body else {
        panic!("a matcher");
    };
    assert_eq!(matcher.variants.len(), 2);
}

#[test]
fn an_indented_line_that_continues_nothing_is_refused() {
    let (codes, shown) = report("@locale en\n---\n# A note\n  more of it\ntitle = Guestbook\n");
    assert_eq!(codes, ["E0740"]);
    insta::assert_snapshot!(shown);
}

#[test]
fn line_endings_may_be_crlf_and_a_value_reads_lf() {
    let text = "@locale en\r\n---\r\nintro =\r\n  one\r\n  two\r\n";
    let resource = read_clean(text);
    assert_eq!(entries(&resource), pairs(&[("intro", "one\ntwo")]));
}

// ---- escaped ----

#[test]
fn escapes_keep_whitespace_and_name_characters() {
    let text = "@locale en\n---\na = \\  indented\nb = trailing\\ \nc = tab\\there\nd = \\x41\\u00E9\\U01F600\ne = line\\nbreak\nf = carriage\\rreturn\ng = \\\ttab kept\n";
    let resource = read_clean(text);
    assert_eq!(
        entries(&resource),
        pairs(&[
            ("a", "  indented"),
            ("b", "trailing "),
            ("c", "tab\there"),
            ("d", "Aé😀"),
            ("e", "line\nbreak"),
            ("f", "carriage\rreturn"),
            ("g", "\ttab kept"),
        ])
    );
}

#[test]
fn message_escapes_pass_through_as_written() {
    // `\\`, `\{`, `\|` and `\}` are MF2's, so the value keeps them for
    // MF2 to read: no double escaping.
    let text = "@locale en\n---\nbraces = Use \\{ and \\} and \\\\ and \\|\n";
    let resource = read_clean(text);
    let entry = resource.find_entry("braces").unwrap();
    assert_eq!(entry.value.text, "Use \\{ and \\} and \\\\ and \\|");
    let Body::Pattern(pattern) = &entry.message.as_ref().unwrap().body else {
        panic!("a pattern");
    };
    let [Part::Text(text)] = pattern.parts.as_slice() else {
        panic!("one text part");
    };
    assert_eq!(text.value, "Use { and } and \\ and |");
}

#[test]
fn a_backslash_before_a_line_break_joins_the_lines() {
    let text = "@locale en\n---\nlong = a very long \\\n    sentence\n";
    let resource = read_clean(text);
    assert_eq!(
        entries(&resource),
        pairs(&[("long", "a very long sentence")])
    );
}

#[test]
fn an_unknown_escape_is_refused() {
    let (codes, shown) = report("@locale en\n---\npath = C:\\temp\\q\n");
    assert_eq!(codes, ["E0740"]);
    insta::assert_snapshot!(shown);
}

#[test]
fn a_short_hex_escape_is_refused() {
    let (codes, _) = report("@locale en\n---\nx = \\u12\n");
    assert_eq!(codes, ["E0740"]);
}

#[test]
fn a_control_character_is_refused() {
    let (codes, shown) = report("@locale en\n---\nbell = ding\u{7}\n");
    assert_eq!(codes, ["E0740"]);
    insta::assert_snapshot!(shown);
}

#[test]
fn an_escaped_symbol_is_part_of_an_id() {
    let resource = read_clean("@locale en\n---\nbutton\\:save = Save\n");
    let entry = resource.list_entries().next().unwrap();
    assert_eq!(entry.key[0].name, "button:save");
    assert_eq!(entry.key[0].written, "button\\:save");
    assert!(entry.key[0].escaped);
}

// ---- section-head and id ----

#[test]
fn a_section_puts_its_path_before_each_key_below_it() {
    let text = "@locale en\n---\ntitle = Guestbook\n[button]\nsave = Save\ncancel = Cancel\n[ entry . form ]\nname = Your name\n";
    let resource = read_clean(text);
    assert_eq!(
        entries(&resource),
        pairs(&[
            ("title", "Guestbook"),
            ("button.save", "Save"),
            ("button.cancel", "Cancel"),
            ("entry.form.name", "Your name"),
        ])
    );
}

#[test]
fn sections_do_not_nest() {
    let resource = read_clean("@locale en\n---\n[entry]\n[form]\nname = Your name\n");
    assert_eq!(entries(&resource), pairs(&[("form.name", "Your name")]));
}

#[test]
fn dotted_keys_name_a_path_with_spaces_allowed_around_dots() {
    let resource = read_clean("@locale en\n---\nentry.title = Title\nentry . body = Message\n");
    assert_eq!(
        entries(&resource),
        pairs(&[("entry.title", "Title"), ("entry.body", "Message")])
    );
}

#[test]
fn a_section_header_must_close_and_stand_alone() {
    let (codes, shown) = report("@locale en\n---\n[button\nsave = Save\n");
    assert_eq!(codes, ["E0740"]);
    insta::assert_snapshot!("unclosed", shown);
    let (codes, shown) = report("@locale en\n---\n[button] save = Save\n");
    assert_eq!(codes, ["E0740"]);
    insta::assert_snapshot!("not_alone", shown);
}

// ---- comment and metadata attachment ----

#[test]
fn a_comment_directly_above_an_entry_is_its_note() {
    let text = "@locale en\n---\n# Greets a visitor who has signed before.\n# {$name} is the name they gave.\nwelcomeBack = Welcome back, {$name}!\n";
    let resource = read_clean(text);
    let entry = resource.find_entry("welcomeBack").unwrap();
    assert_eq!(
        entry.comment.as_ref().unwrap().read_text(),
        "Greets a visitor who has signed before.\n{$name} is the name they gave."
    );
    assert_eq!(resource.items.len(), 1, "the comment is part of the entry");
}

#[test]
fn a_comment_separated_by_an_empty_line_describes_nothing() {
    let text = "@locale en\n---\n# The buttons.\n\nsave = Save\n";
    let resource = read_clean(text);
    assert!(resource.find_entry("save").unwrap().comment.is_none());
    let Item::Comment(comment) = &resource.items[0] else {
        panic!("a comment of its own");
    };
    assert_eq!(comment.read_text(), "The buttons.");
}

#[test]
fn metadata_may_stand_between_a_comment_and_its_entry() {
    let text = "@locale en\n---\n# Shown on the button.\n@param none\nsave = Save\n";
    let resource = read_clean(text);
    let entry = resource.find_entry("save").unwrap();
    assert_eq!(
        entry.comment.as_ref().unwrap().read_text(),
        "Shown on the button."
    );
    assert_eq!(entry.metadata.len(), 1);
    assert_eq!(entry.metadata[0].name, "param");
    assert_eq!(entry.metadata[0].value.as_ref().unwrap().text, "none");
}

#[test]
fn a_comment_above_a_section_is_the_sections() {
    let text = "@locale en\n---\n# The buttons.\n[button]\nsave = Save\n";
    let resource = read_clean(text);
    let Item::Section(section) = &resource.items[0] else {
        panic!("a section");
    };
    assert_eq!(
        section.comment.as_ref().unwrap().read_text(),
        "The buttons."
    );
    assert!(
        resource
            .find_entry("button.save")
            .unwrap()
            .comment
            .is_none()
    );
}

#[test]
fn metadata_values_continue_on_indented_lines() {
    let text =
        "@locale en\n---\n@param $name - who signed\n  the guestbook\nwelcome = Hi {$name}\n";
    let resource = read_clean(text);
    let entry = resource.find_entry("welcome").unwrap();
    assert_eq!(
        entry.metadata[0].value.as_ref().unwrap().text,
        "$name - who signed\nthe guestbook"
    );
}

#[test]
fn nothing_may_come_between_metadata_and_its_entry() {
    let (codes, shown) = report("@locale en\n---\n@param none\n\nsave = Save\n");
    assert_eq!(codes, ["E0740"]);
    insta::assert_snapshot!("blank", shown);
    let (codes, _) = report("@locale en\n---\n@param none\n# note\nsave = Save\n");
    assert_eq!(codes, ["E0740"]);
}

#[test]
fn metadata_with_nothing_after_it_is_refused() {
    let (codes, shown) = report("@locale en\n---\nsave = Save\n@param none\n");
    assert_eq!(codes, ["E0740"]);
    insta::assert_snapshot!(shown);
}

// ---- values as MF2 ----

#[test]
fn a_message_that_isnt_mf2_points_into_the_file() {
    let text = "@locale en\n---\ncount =\n  .input {$count :integer}\n  .match $count\n  one {{{$count entry}}\n  * {{{$count} entries}}\n";
    let (codes, shown) = report(text);
    assert_eq!(codes, ["E0742"]);
    insta::assert_snapshot!(shown);
}

#[test]
fn a_message_that_breaks_a_data_model_rule_is_refused() {
    let text = "@locale en\n---\ncount =\n  .input {$count :integer}\n  .match $count\n  one {{{$count} entry}}\n";
    let (codes, shown) = report(text);
    assert_eq!(codes, ["E0743"]);
    insta::assert_snapshot!(shown);
}

#[test]
fn a_span_inside_a_message_counts_escapes_in_the_file() {
    // `\u00E9` is six characters in the file and one in the message, so
    // the `{` after it is found where it is in the file.
    let text = "@locale en\n---\nx = caf\\u00E9 {oops\n";
    let (resource, diagnostics) = read(text);
    assert_eq!(resource.write(), text);
    let label = &diagnostics[0].labels[0];
    assert_eq!(&text[label.span.start..label.span.end], "{");
    assert_eq!(label.span.start, text.find("{oops").unwrap());
}

// ---- writing back ----

#[test]
fn a_file_writes_back_exactly_comments_and_all() {
    let text = "# The guestbook, in English.\n\n@locale en\n---\n\n# The site's name.\ntitle = Guestbook\n\n# A note on nothing.\n\n[entry]\n# Above the list.\n@param $count - how many\ncount =\n  .input {$count :integer}\n  .match $count\n  one {{{$count} entry}}\n  *   {{{$count} entries}}\n\nlong = one \\\n  line  \nlast = no line break at the end";
    read_clean(text);
}

#[test]
fn replacing_one_message_leaves_the_rest_as_written() {
    let text = "@locale en\n---\n# The site's name.\ntitle = Guestbook\n\n[button]\nsave = Save\n";
    let resource = read_clean(text);
    let changed = resource.replace_message("button.save", "Keep").unwrap();
    assert_eq!(
        changed,
        "@locale en\n---\n# The site's name.\ntitle = Guestbook\n\n[button]\nsave = Keep\n"
    );
    let changed = resource
        .replace_message(
            "title",
            ".input {$n :integer}\n.match $n\none {{one}}\n* {{many}}",
        )
        .unwrap();
    assert_eq!(
        changed,
        "@locale en\n---\n# The site's name.\ntitle =\n  .input {$n :integer}\n  .match $n\n  one {{one}}\n  * {{many}}\n\n[button]\nsave = Save\n"
    );
    let reread = read_clean(&changed);
    assert_eq!(
        reread.find_entry("title").unwrap().value.text,
        ".input {$n :integer}\n.match $n\none {{one}}\n* {{many}}"
    );
    assert!(resource.replace_message("missing", "x").is_none());
}

#[test]
fn a_written_value_reads_back_as_the_same_message() {
    for message in [
        "plain",
        "  leading and trailing  ",
        "\ttabs\t",
        "line one\nline two",
        "\nstarts with a break",
        "ends with a break\n",
        "a\n\nb",
        "with\rcarriage return",
        "{$name} and \\{ braces \\}",
        "",
    ] {
        let text = format!("@locale en\n---\nm ={}\n", write_value(message));
        let resource = read_clean(&text);
        assert_eq!(
            resource.find_entry("m").unwrap().value.text,
            message,
            "{text}"
        );
    }
}
