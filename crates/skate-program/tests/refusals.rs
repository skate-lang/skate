//! A check written in Skate refuses the program with `refuse` from
//! `@skate.diagnostics`, and loading says what it was given as the
//! checker's errors are said, with the source: each label on the word at
//! its line and column, the code prefixed with who refused. A malformed
//! call is a plain panic. The feature's cases, run through every stage,
//! are `corpus/features/library_refusals`; the standard library's own
//! refusal, a route table's conflicts found by `finish`, is
//! `corpus/vm/err/route_conflict` and the routes feature's cases; a
//! refusal during a request or in `onStart` is `skate-serve`'s
//! `a_refusal_during_a_request_…` and `a_refusal_in_on_start_…`.

use skate_program::LoadError;
use skate_semantics::Project;
use skate_vm::Limits;

/// A project whose `src/index.sk8` is `index`, with `more` files beside
/// it (path and text, from the project's folder).
fn project(index: &str, more: &[(&str, &str)]) -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    };
    write(
        "skate.toml",
        &format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    );
    write("src/index.sk8", index);
    for (path, text) in more {
        write(path, text);
    }
    let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
    (dir, project)
}

/// Loads the project from its source, expecting it not to load.
fn load(project: &Project) -> LoadError {
    match skate_program::load_with(
        project,
        skate_std::natives(),
        Limits::default().enable_checks(),
        &Default::default(),
        skate_program::Tests::LeaveOut,
    ) {
        Ok(_) => panic!("loaded, though its top level refused"),
        Err(error) => error,
    }
}

/// A table of names that remembers where each was added, and refuses
/// one added twice: `{table}` builds it, and `{extra}` goes at the top.
fn make_table(extra: &str, table: &str) -> String {
    format!(
        "import @skate.diagnostics [Diagnostic, Label, SourceLocation, refuse];
{extra}
type Entry = {{ name: string, location: SourceLocation }};
type Table = {{ entries: Entry[] }};

constant add = (self: Table, name: string): Table => {{
    constant location = SourceLocation.readCaller();
    return Table({{ entries: [...self.entries, Entry({{ name, location }})] }});
}};

constant findDuplicates = (self: Table): Diagnostic[] => {{
    mutable first: Map<string, SourceLocation> = Map();
    mutable found: Diagnostic[] = [];
    for (constant entry in self.entries) {{
        constant earlier = first[entry.name];
        if (earlier == null) {{
            first.set(entry.name, entry.location);
            continue;
        }}
        found.push(Diagnostic({{
            code: 'duplicateName',
            message: `the name {{entry.name}} is added twice`,
            primary: Label({{ location: entry.location, message: 'added again' }}),
            related: [Label({{ location: earlier, message: 'first added here' }})],
            notes: ['A name is looked up by its text.'],
            help: 'remove one of the two',
        }}));
    }}
    return found;
}};

constant check = (self: Table): Table => {{
    constant found = self.findDuplicates();
    refuse(found) if (found.length > 0);
    return self;
}};

{table}

export constant main = (): string => 'never called';
"
    )
}

/// Two names added twice, on lines 38 to 40 of [`make_table`]'s file
/// with no extra lines: each `add` at a column of its own.
const TWICE: &str = "constant started = Table({ entries: [] }).add('alpha').add('beta');
constant table = started.add('alpha')
    .add('beta')
    .check();";

/// Each diagnostic as `(code, message, labels, notes, help)`, a label
/// as `(the word it's on, line:column, its text, whether it's primary)`.
type Said = (
    String,
    String,
    Vec<(String, String, String, bool)>,
    Vec<String>,
    String,
);

fn read_refusal(error: &LoadError) -> Vec<Said> {
    let LoadError::Refused { diagnostics, files } = error else {
        panic!("not refused with diagnostics: {error}");
    };
    diagnostics
        .iter()
        .map(|diagnostic| {
            let labels = diagnostic
                .labels
                .iter()
                .map(|label| {
                    let file = files.get(label.span.file);
                    let at = file.position(label.span.range().start);
                    (
                        file.text[label.span.range()].to_string(),
                        format!("{}:{}", at.line, at.column),
                        label.message.clone(),
                        label.primary,
                    )
                })
                .collect();
            let help = diagnostic.help.iter().map(|h| h.message.clone()).collect();
            (
                diagnostic.code.clone(),
                diagnostic.message.clone(),
                labels,
                diagnostic.notes.clone(),
                help,
            )
        })
        .collect()
}

/// Every diagnostic `refuse` was given, in order, as the checker's are:
/// the app's code prefixed `app/`, the primary label on the second `add`
/// of a name and the related one on the first, each on the called name
/// at the line and column `readCaller` gave, the note and the help.
// describes: "@skate.diagnostics.sk8"
#[test]
fn a_refusal_at_load_says_every_diagnostic_as_the_checker_does() {
    let (_dir, project) = project(&make_table("", TWICE), &[]);
    let said = read_refusal(&load(&project));
    let label = |word: &str, at: &str, text: &str, primary: bool| {
        (word.to_string(), at.to_string(), text.to_string(), primary)
    };
    let expected = |name: &str, again: &str, first: &str| -> Said {
        (
            "app/duplicateName".to_string(),
            format!("the name {name} is added twice"),
            vec![
                label("add", again, "added again", true),
                label("add", first, "first added here", false),
            ],
            vec!["A name is looked up by its text.".to_string()],
            "remove one of the two".to_string(),
        )
    };
    assert_eq!(
        said,
        [
            expected("alpha", "39:26", "38:43"),
            expected("beta", "40:6", "38:56"),
        ]
    );
}

/// Without the source, as from a `.sk8r`, the trap's own text gives each
/// diagnostic with its prefixed code and its lines.
#[test]
fn without_the_source_a_refusal_says_its_diagnostics_with_their_lines() {
    let (_dir, project) = project(&make_table("", TWICE), &[]);
    let (compiled, _) = skate_program::compile_to_run(&project).unwrap();
    let error = match skate_program::load_compiled(
        compiled,
        None,
        skate_std::natives(),
        Limits::default().enable_checks(),
        &Default::default(),
        project.root.clone(),
    ) {
        Ok(_) => panic!("loaded, though its top level refused"),
        Err(error) => error,
    };
    let LoadError::Trap(trap) = &error else {
        panic!("not a trap: {error}");
    };
    let text = trap.to_string();
    let (summary, rest) = text.split_once('\n').unwrap();
    assert_eq!(
        summary,
        "2 problems stop the program from running, the first: the name alpha is added twice"
    );
    let diagnostics = &rest[rest.find("error[").unwrap()..];
    assert_eq!(
        diagnostics,
        "error[app/duplicateName]: the name alpha is added twice
    src/index.sk8:39:26: added again
    src/index.sk8:38:43: first added here
    note: A name is looked up by its text.
    help: remove one of the two
error[app/duplicateName]: the name beta is added twice
    src/index.sk8:40:6: added again
    src/index.sk8:38:56: first added here
    note: A name is looked up by its text.
    help: remove one of the two"
    );
}

/// A package's refusal is prefixed with the package's name, though its
/// files are named by their path: the same check in a library depended
/// on by path says `@acme.table/duplicateName`, at the app's lines.
// describes: "@skate.diagnostics.sk8"
#[test]
fn a_package_s_refusal_is_prefixed_with_its_name() {
    let library = make_table("", "")
        .replace("type Entry", "export type Entry")
        .replace("type Table", "export type Table")
        .replace("constant add", "export constant add")
        .replace("constant check", "export constant check")
        .replace("export constant main = (): string => 'never called';\n", "");
    let skate = skate_config::read_current_minor();
    let (_dir, project) = project(
        "import @acme.table [Table];

constant names = Table({ entries: [] }).add('alpha').add('alpha').check();
",
        &[
            ("shared/index.sk8", &library),
            (
                "shared/skate.toml",
                &format!(
                    "[project]\nskate = '{skate}'\nsource = '.'\n\n[package]\nname = '@acme.table'\nversion = '0.0.0'\nexports = ['index']\n"
                ),
            ),
            (
                "skate.toml",
                &format!(
                    "[project]\nskate = '{skate}'\n\n[dependencies]\n'@acme.table' = {{ path = 'shared' }}\n"
                ),
            ),
            (
                "skate.lock",
                "{\n  \"version\": 2,\n  \"packages\": [\n    {\n      \"name\": \"@acme.table\",\n      \"path\": \"shared\"\n    }\n  ]\n}\n",
            ),
        ],
    );
    let project = Project::from_config(&project.root.join("skate.toml")).unwrap();
    let said = read_refusal(&load(&project));
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].0, "@acme.table/duplicateName");
    assert_eq!(said[0].2[0].1, "3:54");
    assert_eq!(said[0].2[1].1, "3:41");
}

/// A code's casing is its author's, as a name's is in Skate code: one
/// in snake_case, perhaps a column's name, is refused with as it's
/// written, and so is one shaped like Skate's own, which the prefix
/// keeps apart from it.
// describes: "@skate.diagnostics.sk8"
#[test]
fn a_code_keeps_its_author_s_casing() {
    for code in ["duplicate_name", "Duplicate-Name", "E0304"] {
        let index = format!(
            "import @skate.diagnostics [Diagnostic, Label, SourceLocation, refuse];

constant here = SourceLocation({{ file: 'src/index.sk8', line: 1, column: 1 }});

constant stopped: string = refuse([Diagnostic({{
    code: '{code}',
    message: 'it broke',
    primary: Label({{ location: here, message: 'here' }}),
    help: 'mend it',
}})]);

export constant main = (): string => 'never called';
"
        );
        let (_dir, project) = project(&index, &[]);
        let said = read_refusal(&load(&project));
        assert_eq!(said.len(), 1, "{code}: {said:?}");
        assert_eq!(said[0].0, format!("app/{code}"));
    }
}

/// A call `refuse` can't say: each a plain panic naming the mistake,
/// a bug in the check, with no diagnostics to show. A code built while
/// the program runs is checked here; a literal one when the program is
/// checked (E0778).
// describes: "@skate.diagnostics.sk8"
#[test]
fn a_malformed_refusal_is_a_plain_panic() {
    let cases = [
        ("refuse([])", "`refuse` was given no diagnostics"),
        (
            "refuse([Diagnostic({ ...one, code: ['duplicate', 'name'].join(' ') })])",
            "`duplicate name` can't be a diagnostic's code: write a name that starts with a letter",
        ),
        (
            "refuse([Diagnostic({ ...one, code: ['@acme.table', 'broken'].join('/') })])",
            "`@acme.table/broken` can't be a diagnostic's code",
        ),
        (
            "refuse([Diagnostic({ ...one, message: ' ' })])",
            "the diagnostic `app/broken` has an empty `message`",
        ),
        (
            "refuse([Diagnostic({ ...one, help: '' })])",
            "the diagnostic `app/broken` has an empty `help`",
        ),
        (
            "refuse([Diagnostic({ ...one, related: [Label({ location: here, message: '' })] })])",
            "a label of the diagnostic `app/broken` has an empty `message`",
        ),
    ];
    for (call, said) in cases {
        let index = format!(
            "import @skate.diagnostics [Diagnostic, Label, SourceLocation, refuse];

constant here = SourceLocation({{ file: 'src/index.sk8', line: 1, column: 1 }});
constant one = Diagnostic({{
    code: 'broken',
    message: 'it broke',
    primary: Label({{ location: here, message: 'here' }}),
    help: 'mend it',
}});

constant refused = (): string => {{
    {call};
}};

constant stopped = refused();

export constant main = (): string => 'never called';
"
        );
        let (_dir, project) = project(&index, &[]);
        let error = load(&project);
        let LoadError::Trap(trap) = &error else {
            panic!("{call}: not a plain panic: {error}");
        };
        assert!(trap.diagnostics.is_empty(), "{call}: {error}");
        assert!(trap.message.starts_with(said), "{call}: {}", trap.message);
        assert_eq!(trap.stack[0].function, "refused", "{call}: {error}");
    }
}

/// What a library writes is shown as text, never as terminal control: a
/// line break in a message or a label is a space, so it can't start a
/// headline of its own, and an escape character is spelt out. A label in
/// a file the program doesn't have is said with its line in a note.
// describes: "@skate.diagnostics.sk8"
#[test]
fn a_refusal_s_text_is_cleaned_and_a_missing_file_is_a_note() {
    let index = "import @skate.diagnostics [Diagnostic, Label, SourceLocation, refuse];

constant here = SourceLocation({ file: 'src/index.sk8', line: 4, column: 10 });
constant stopped = refuse([
    Diagnostic({
        code: 'spoofed',
        message: 'one\\nerror[E0304]: two \\u{1b}[2J',
        primary: Label({ location: here, message: 'a\\nb' }),
        related: [
            Label({
                location: SourceLocation({ file: 'config/roles.toml', line: 12, column: 3 }),
                message: 'the roles',
            }),
        ],
        help: 'first line\\nsecond line',
    }),
]);

export constant main = (): string => 'never called';
";
    let (_dir, project) = project(index, &[]);
    let said = read_refusal(&load(&project));
    assert_eq!(
        said,
        [(
            "app/spoofed".to_string(),
            "one error[E0304]: two \\u{1b}[2J".to_string(),
            vec![(
                "stopped".to_string(),
                "4:10".to_string(),
                "a b".to_string(),
                true
            )],
            vec!["the roles (config/roles.toml:12:3)".to_string()],
            "first line\nsecond line".to_string(),
        )]
    );
}

/// `readCaller` in a function Skate itself called, a top-level
/// constant's computation, has no line of the program to give: a panic
/// saying where to call it instead.
// describes: "@skate.diagnostics.sk8"
#[test]
fn read_caller_with_no_caller_is_a_panic() {
    let (_dir, project) = project(
        "import @skate.diagnostics [SourceLocation];

constant here = SourceLocation.readCaller();

export constant main = (): string => 'never called';
",
        &[],
    );
    let error = load(&project);
    let LoadError::Trap(trap) = &error else {
        panic!("not a plain panic: {error}");
    };
    assert!(
        trap.message.starts_with(
            "`SourceLocation.readCaller()` has no caller to read here: the function that calls it was called by Skate itself"
        ),
        "{error}"
    );
}
