//! Analyses each project in `corpus/semantic`: projects in `ok/` must have
//! no errors; projects in `err/` have their diagnostics snapshotted.

use rayon::prelude::*;
use skate_diagnostics::{Level, render_human};
use skate_semantics::{Program, Project, analyze};

/// The case a `src/index.sk8` the corpus globs find belongs to. A case
/// has a `skate.toml` only when it's about the file's settings.
fn locate_case(index: &std::path::Path) -> &std::path::Path {
    index
        .parent()
        .and_then(std::path::Path::parent)
        .expect("a case's src/index.sk8")
}

fn analyse(case: &std::path::Path) -> (Program, skate_semantics::Analysis) {
    let project = Project::load_case(case).unwrap();
    let program = Program::load(&project).unwrap();
    let analysis = analyze(&program);
    (program, analysis)
}

#[test]
fn ok_projects_have_no_errors() {
    insta::glob!("../../../corpus/semantic/ok", "*/src/index.sk8", |index| {
        let (program, analysis) = analyse(locate_case(index));
        let problems: Vec<_> = analysis
            .diagnostics
            .iter()
            .filter(|d| d.level != Level::Notice)
            .cloned()
            .collect();
        assert!(
            problems.is_empty(),
            "{}",
            render_human(&problems, &program.files, false)
        );
    });
}

/// A native type may not have parents yet: the runtime's handles carry no
/// type tag, so a requirement a native type claimed to provide could not
/// be dispatched. The clause is refused rather than ignored — see
/// `docs/planning/io-spec.md` §1.1, which wants `type Stdout extends
/// Writer = native;` to work and lists what that needs first.
///
/// `= native` is legal only in a standard-library file, and the standard
/// library is baked into the binary at build time, so no corpus project
/// can declare one. That is why this case lives here rather than beside
/// its siblings under `corpus/features/`.
#[test]
fn a_native_type_cannot_have_parents() {
    let mut program = Program::new();
    let id = program.add_file(
        "@skate.sink",
        "<@skate.sink>",
        "export type Sink extends Error = native;\n".to_string(),
    );
    program
        .infos
        .iter_mut()
        .find(|info| info.id == id)
        .expect("the file was added")
        .is_std = true;
    let analysis = analyze(&program);
    let problems: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level != Level::Notice)
        .cloned()
        .collect();
    insta::assert_snapshot!(render_human(&problems, &program.files, false));
}

/// The standard library has no errors or warnings of its own. A user's
/// `skate check` only reports the files it was asked about, and every
/// test that skips a project with errors would then skip every project,
/// so a mistake in a standard-library file reached the conformance
/// harness alone (a function using `type` as a local name).
#[test]
fn the_standard_library_checks_clean() {
    let program = Program::new();
    let analysis = analyze(&program);
    let problems: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level != Level::Notice)
        .cloned()
        .collect();
    assert!(
        problems.is_empty(),
        "the standard library has problems of its own:\n{}",
        render_human(&problems, &program.files, false)
    );
    let std_files = program.infos.iter().filter(|info| info.is_std).count();
    assert!(
        std_files > 20,
        "only {std_files} standard-library files were checked"
    );
}

/// The ` ```sk8 ` examples in the standard library's doc comments
/// compile. `skate check` checks a file's examples only when it's asked
/// about that file, and nobody asks about `@skate.toml`'s, so without
/// this a recipe could teach code that doesn't build.
#[test]
fn the_standard_library_examples_check() {
    let mut program = Program::new();
    // A program's check skips the standard library's comments.
    program.std_docs = true;
    let analysis = analyze(&program);
    let std_files: Vec<_> = program
        .infos
        .iter()
        .filter(|info| info.is_std)
        .map(|info| info.id)
        .collect();
    // The comments' own warnings too, such as a `[Name]` link that
    // names nothing.
    let problems: Vec<_> = analysis
        .diagnostics
        .iter()
        .cloned()
        .chain(skate_semantics::examples::check(
            &program, &analysis, &std_files,
        ))
        .filter(|d| d.level != Level::Notice)
        .collect();
    assert!(
        problems.is_empty(),
        "a standard-library example doesn't check:\n{}",
        render_human(&problems, &program.files, false)
    );
    // The check found examples to check: `@skate.toml`'s recipe, at least.
    let toml = program
        .infos
        .iter()
        .find(|info| info.module == "@skate.toml")
        .expect("`@skate.toml` is a standard-library file");
    let docs = analysis
        .docs
        .files
        .iter()
        .find(|docs| docs.file == toml.id)
        .expect("`@skate.toml` has documentation");
    let examples = docs
        .doc
        .iter()
        .flat_map(|doc| doc.examples.iter())
        .filter(|example| example.language == "sk8")
        .count();
    assert_eq!(examples, 1, "`@skate.toml`'s recipe is one `sk8` example");
    // A `[Name]` link in a standard-library file isn't warned about,
    // since no user can fix it, so a broken one is caught here.
    for docs in analysis
        .docs
        .files
        .iter()
        .filter(|docs| std_files.contains(&docs.file))
    {
        let texts = docs
            .doc
            .iter()
            .chain(docs.items.iter().filter_map(|item| item.doc.as_ref()));
        for link in texts.flat_map(|doc| doc.links.iter()) {
            assert!(
                link.target.is_some(),
                "`[{}]` in {} names nothing",
                link.text,
                docs.module
            );
        }
    }
}

/// One name, one member -- E0215 -- holds inside the standard library
/// too. It did not: the pass skipped every std file, so a `self`
/// function could be declared beside a field of its own type and the
/// field would win at the call site, leaving a member no program could
/// call. It nearly shipped that way, and only a hand-written call found
/// it.
///
/// Both halves here need a standard-library file: `= native` bodies and
/// `self: $P extends Parcel` (a `self` function for a type's subtypes)
/// are legal only in one, and the standard library is baked into the
/// binary at build time, so no corpus project can declare either. That
/// is why this case lives here rather than beside its siblings under
/// `corpus/features/self_functions/`.
#[test]
fn the_standard_library_obeys_one_name_one_member() {
    let mut program = Program::new();
    let id = program.add_file(
        "@skate.parcel",
        "<@skate.parcel>",
        concat!(
            "export type Parcel = { weight: integer };\n",
            "export type Crate extends Parcel = { label: string };\n",
            "\n",
            "// Beside `Parcel`'s own field.\n",
            "export constant weight = (self: Parcel): integer => native;\n",
            "\n",
            "// Declared once for every subtype, so `Crate`'s field is taken too.\n",
            "export constant label = (self: $P extends Parcel, text: string): $P => native;\n",
        )
        .to_string(),
    );
    program
        .infos
        .iter_mut()
        .find(|info| info.id == id)
        .expect("the file was added")
        .is_std = true;
    let analysis = analyze(&program);
    let problems: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level != Level::Notice)
        .cloned()
        .collect();
    let codes: Vec<&str> = problems.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(
        codes,
        ["E0215", "E0215"],
        "both collisions are reported:\n{}",
        render_human(&problems, &program.files, false)
    );
    insta::assert_snapshot!(render_human(&problems, &program.files, false));
}

/// `skate check` passing and the program then being refused by the VM is
/// the one outcome the checker must never allow, so the invariant is
/// asserted over every project in the repository, not just the corpus
/// written for the checker.
#[test]
fn a_project_without_errors_lowers_every_function() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // A project's folder holds a `skate.toml`, or, for a corpus case
    // that isn't about the file's settings, only a `src/index.sk8`.
    let mut folders: Vec<std::path::PathBuf> = Vec::new();
    for corpus in ["corpus", "examples"] {
        let mut stack = vec![root.join(corpus)];
        while let Some(dir) = stack.pop() {
            if dir.join("skate.toml").is_file() || dir.join("src/index.sk8").is_file() {
                folders.push(dir.clone());
            }
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() && path.file_name().is_some_and(|name| name != "src") {
                    stack.push(path);
                }
            }
        }
    }
    assert!(folders.len() > 20, "found only {} projects", folders.len());
    // A project with errors is skipped, so count the rest: if every one
    // were skipped (an error in the standard library would do it), the
    // test would pass having checked nothing.
    //
    // Each project is checked on its own core; the first failure in
    // order is the one reported, so it reads the same from run to run.
    let results: Vec<Option<Result<(), String>>> = folders
        .par_iter()
        .map(|folder| {
            let project = Project::load_case(folder).ok()?;
            let program = Program::load(&project).ok()?;
            let analysis = analyze(&program);
            if analysis.diagnostics.iter().any(|d| d.level == Level::Error) {
                return None;
            }
            // A syntax error is reported by the parser, and the gap it
            // leaves is the report, as `analyze` treats it.
            let unparsed = program
                .infos
                .iter()
                .filter(|info| !info.is_std)
                .any(|info| {
                    !skate_syntax::parse(&program.files.get(info.id).text)
                        .errors()
                        .is_empty()
                });
            if unparsed {
                return None;
            }
            let poisoned: Vec<&str> = analysis
                .module
                .functions
                .iter()
                .filter(|f| f.poisoned && !program.info(f.file).is_std)
                .map(|f| f.name.as_str())
                .collect();
            Some(if poisoned.is_empty() {
                Ok(())
            } else {
                Err(format!(
                    "{} passes `skate check` but the VM would refuse {poisoned:?}",
                    folder.display()
                ))
            })
        })
        .collect();
    let mut checked = 0;
    for result in results.into_iter().flatten() {
        checked += 1;
        if let Err(why) = result {
            panic!("{why}");
        }
    }
    assert!(
        checked > 20,
        "only {checked} projects had no errors to check"
    );
}

/// A function that lowered with an error but no diagnostic would only fail
/// when it runs: in a project without errors, none may be poisoned.
#[test]
fn ok_projects_lower_every_function() {
    insta::glob!("../../../corpus/semantic/ok", "*/src/index.sk8", |index| {
        let (program, analysis) = analyse(locate_case(index));
        let poisoned: Vec<&str> = analysis
            .module
            .functions
            .iter()
            .filter(|f| f.poisoned && !program.info(f.file).is_std)
            .map(|f| f.name.as_str())
            .collect();
        assert!(
            poisoned.is_empty(),
            "poisoned without a diagnostic: {poisoned:?}"
        );
    });
}

#[test]
fn ok_projects_lower_to_ir() {
    insta::glob!("../../../corpus/semantic/ok", "*/src/index.sk8", |index| {
        let (program, analysis) = analyse(locate_case(index));
        let ir = skate_semantics::ir::pretty_files(&analysis.module, &analysis.types, &|file| {
            !program.info(file).is_std
        });
        insta::assert_snapshot!(ir);
    });
}

/// Each project reports exactly the codes its `src/index.sk8` declares on
/// its first line, written by hand, `// expect: E0304, E0402`: every code at
/// least once, and none it doesn't name. The snapshot shows how each
/// one reads; the declaration says which mistakes the project is for,
/// which a re-blessed snapshot could otherwise change unnoticed.
#[test]
fn err_projects_report_their_mistakes() {
    insta::glob!("../../../corpus/semantic/err", "*/src/index.sk8", |index| {
        let (program, analysis) = analyse(locate_case(index));
        let reported: std::collections::BTreeSet<&str> = analysis
            .diagnostics
            .iter()
            .map(|d| d.code.as_str())
            .collect();
        let declared = read_declared_codes(index);
        assert_eq!(
            reported,
            declared.iter().map(String::as_str).collect(),
            "{}: the codes reported, against those its `// expect:` line declares",
            index.display()
        );
        insta::assert_snapshot!(render_human(&analysis.diagnostics, &program.files, false));
    });
}

/// The codes a project's `src/index.sk8` declares on its first line,
/// `// expect:`.
fn read_declared_codes(index: &std::path::Path) -> std::collections::BTreeSet<String> {
    let text = std::fs::read_to_string(index).unwrap();
    let line = text
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("// expect:"))
        .unwrap_or_else(|| {
            panic!(
                "{}: no `// expect:` first line naming the codes it reports",
                index.display()
            )
        });
    line.split(',')
        .map(|code| code.trim().to_string())
        .filter(|code| !code.is_empty())
        .collect()
}

/// A handler left without types is reported where it is, once, and the
/// fix says what to write. `respond` only uses the route table, so it can't
/// be compiled either, but that's the handler's error: it used to get an
/// E0800 as well, calling the mistake a bug in the compiler and asking
/// for the program to be reported. A handler declared on its own leaves
/// out four annotations, which are one mistake and one error: it used to
/// be four E0318s, and an E0405 where the table took it, about a `$Params`
/// the reader never wrote.
#[test]
fn a_handler_without_types_is_one_mistake() {
    let case = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/semantic/err/handler_types");
    let (program, analysis) = analyse(&case);
    let poisoned: Vec<&str> = analysis
        .module
        .functions
        .iter()
        .filter(|f| f.poisoned && !program.info(f.file).is_std)
        .map(|f| f.name.as_str())
        .collect();
    for uses_a_table in ["respond", "serveAbout"] {
        assert!(
            poisoned.contains(&uses_a_table),
            "`{uses_a_table}` has to be uncompilable, or no E0800 proves nothing: {poisoned:?}"
        );
    }
    let errors: Vec<(&str, &str)> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level == Level::Error)
        .map(|d| (d.code.as_str(), d.message.as_str()))
        .collect();
    assert_eq!(
        errors,
        [
            ("E0405", "`request` needs a type in this call to `add`"),
            (
                "E0318",
                "`handleAbout` needs types for its parameters `request`, `response` and `context`, and a return type"
            ),
            ("E0405", "`value` needs a type in this call to `apply`"),
        ]
    );

    let text = &program
        .files
        .get(analysis.diagnostics[0].primary_span().unwrap().file)
        .text;
    let fix = |code_and_message: (&str, &str)| {
        let diagnostic = analysis
            .diagnostics
            .iter()
            .find(|d| (d.code.as_str(), d.message.as_str()) == code_and_message)
            .unwrap();
        let help = &diagnostic.help[0];
        let mut fixed = text.clone();
        for edit in help.edits.iter().rev() {
            fixed.replace_range(edit.span.start..edit.span.end, &edit.replacement);
        }
        (help.message.clone(), fixed)
    };
    // The handler's own names, and the annotation that fixes it: a
    // `Request` with no parameters, as the route `/` has none.
    let (message, fixed) = fix(("E0405", "`request` needs a type in this call to `add`"));
    assert_eq!(message, "annotate it: `request: Request`");
    assert!(
        fixed.contains("(request: Request, response, context) => ok("),
        "{fixed}"
    );
    // Every gap in the one fix, the return type after the list.
    let (message, fixed) = fix((
        "E0318",
        "`handleAbout` needs types for its parameters `request`, `response` and `context`, and a return type",
    ));
    assert_eq!(message, "add the types");
    assert!(
        fixed.contains("constant handleAbout = (request: …, response: …, context: …): … => ok("),
        "{fixed}"
    );
    // With no default to offer, there's no one annotation to write.
    let (message, fixed) = fix(("E0405", "`value` needs a type in this call to `apply`"));
    assert_eq!(message, "annotate `value` with the type it takes");
    assert_eq!(&fixed, text);
}

/// A top-level function's missing types are one E0318 for the function,
/// naming it and every parameter left out.
#[test]
fn missing_annotations_are_one_error_per_function() {
    let case =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/semantic/err/types");
    let (_, analysis) = analyse(&case);
    let messages: Vec<&str> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.code == "E0318")
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(
        messages,
        [
            "`unannotated` needs a type for its parameter `a`, and a return type",
            "`oneParameter`'s parameter `b` needs a type",
            "`twoParameters` needs types for its parameters `a` and `b`",
            "`noReturnType` needs a return type",
        ]
    );
}

/// The class an interpolation in CSS should become, as its help writes it,
/// checks clean once it's put in a template: the help once said
/// `{isActive ? 'active' : ''}`, which is E0112. The help is read from
/// the diagnostic, so rewording it can't leave this behind. (The HTML
/// template cases are in `corpus/features/html_templates`; this needs
/// the help's text, which a corpus case doesn't assert.)
#[test]
fn the_class_offered_for_an_interpolation_in_css_compiles() {
    let analyse_text = |text: &str| {
        let mut program = Program::new();
        program.add_file("index", "src/index.sk8", text.to_string());
        let analysis = analyze(&program);
        let problems: Vec<_> = analysis
            .diagnostics
            .into_iter()
            .filter(|d| d.level != Level::Notice)
            .collect();
        (program, problems)
    };
    for (code, template) in [
        ("E0636", "<style>p \\{ color: {colour}; }</style>"),
        ("E0638", "<p style=\"color: {colour}\"></p>"),
    ] {
        let (_, problems) = analyse_text(&format!(
            "import @skate.html [Html, html];\n\nexport constant theme = (colour: string): Html => html`{template}`;\n"
        ));
        let [diagnostic] = &problems[..] else {
            panic!("one diagnostic for {template}: {problems:?}");
        };
        assert_eq!(diagnostic.code, code);
        let help = &diagnostic.help[0].message;
        let offered = help
            .split('`')
            .nth(1)
            .unwrap_or_else(|| panic!("code in {help:?}"));
        assert!(offered.starts_with("class="), "{help}");
        let fixed = format!(
            "import @skate.html [Html, html];\n\nexport constant item = (isActive: boolean): Html => html`<p {offered}>x</p>`;\n"
        );
        let syntax: Vec<String> = skate_syntax::parse(&fixed)
            .errors()
            .iter()
            .map(|error| format!("{}: {}", error.code, error.message))
            .collect();
        assert!(syntax.is_empty(), "{fixed}\n{syntax:?}");
        let (program, problems) = analyse_text(&fixed);
        assert!(
            problems.is_empty(),
            "{fixed}\n{}",
            render_human(&problems, &program.files, false)
        );
    }
}

/// The fixed `ping` offered for an interpolation in one compiles in a link:
/// the help once said to use `src`, which means nothing on a link. (The
/// rendered help is in `corpus/semantic/err/html_templates`.)
#[test]
fn the_ping_offered_for_an_interpolation_in_ping_compiles() {
    let analyse_text = |text: &str| {
        let mut program = Program::new();
        program.add_file("index", "src/index.sk8", text.to_string());
        let analysis = analyze(&program);
        let problems: Vec<_> = analysis
            .diagnostics
            .into_iter()
            .filter(|d| d.level != Level::Notice)
            .collect();
        (program, problems)
    };
    let (_, problems) = analyse_text(
        "import @skate.html [Html, html];\n\nexport constant link = (tracker: string): Html => html`<a href=\"/\" ping=\"{tracker}\">Home</a>`;\n",
    );
    let [diagnostic] = &problems[..] else {
        panic!("one diagnostic: {problems:?}");
    };
    assert_eq!(diagnostic.code, "E0640");
    let help = &diagnostic.help[0].message;
    let offered = help
        .split('`')
        .nth(1)
        .unwrap_or_else(|| panic!("code in {help:?}"));
    assert!(offered.starts_with("ping="), "{help}");
    let fixed = format!(
        "import @skate.html [Html, html];\n\nexport constant link = (): Html => html`<a href=\"/\" {offered}>Home</a>`;\n"
    );
    let (program, problems) = analyse_text(&fixed);
    assert!(
        problems.is_empty(),
        "{fixed}\n{}",
        render_human(&problems, &program.files, false)
    );
}

/// The fixed triggers offered for an interpolation in `hx-trigger` keep the
/// rest of the tag as written, and compile: the help once dropped every
/// other attribute. (The rendered help is in
/// `corpus/semantic/err/html_templates`.)
#[test]
fn the_triggers_offered_for_an_interpolation_in_hx_trigger_keep_the_tag() {
    let analyse_text = |text: &str| {
        let mut program = Program::new();
        program.add_file("index", "src/index.sk8", text.to_string());
        let analysis = analyze(&program);
        let problems: Vec<_> = analysis
            .diagnostics
            .into_iter()
            .filter(|d| d.level != Level::Notice)
            .collect();
        (program, problems)
    };
    let (_, problems) = analyse_text(
        "import @skate.html [Html, html];\n\nexport constant poll = (seconds: string, row: string): Html => html`<div hx-get=\"/clock\" hx-trigger=\"every {seconds}s\" hx-target=\"#row-{row}\"></div>`;\n",
    );
    let [diagnostic] = &problems[..] else {
        panic!("one diagnostic: {problems:?}");
    };
    assert_eq!(diagnostic.code, "E0656");
    let help = &diagnostic.help.last().expect("a help").message;
    let offered = help
        .lines()
        .nth(1)
        .unwrap_or_else(|| panic!("code in {help:?}"));
    assert_eq!(
        offered,
        "(isFast) ? html`<div hx-get=\"/clock\" hx-trigger=\"every 1s\" hx-target=\"#row-{row}\">…</div>` : html`<div hx-get=\"/clock\" hx-trigger=\"every 10s\" hx-target=\"#row-{row}\">…</div>`"
    );
    let fixed = format!(
        "import @skate.html [Html, html];\n\nexport constant poll = (isFast: boolean, row: string): Html => {offered};\n"
    );
    let (program, problems) = analyse_text(&fixed);
    assert!(
        problems.is_empty(),
        "{fixed}\n{}",
        render_human(&problems, &program.files, false)
    );
}

/// CSS written with a bare `{` is one error, the parser's, leading with
/// `\{`: it was also an interpolation in `<style>` (E0636) and an unknown
/// name `margin` (E0206), and those came first. The checker and the
/// resolver leave an interpolation that didn't parse alone, in any
/// template. (The case that runs it end to end is
/// `corpus/features/html_templates/rejects/ unescaped_brace`, which can
/// only say E0154 is among its errors.)
#[test]
fn a_bare_brace_in_css_is_one_error() {
    let text = "import @skate.html [Html, html];\n\n\
        export constant page = (): Html => html`<style>body { margin: 0 }</style>`;\n\n\
        export constant card = (): string => `.card { color: red; }`;\n\n\
        export constant data = (): Html => html`<script>go({ \"a\": 1 });</script>`;\n";
    let syntax: Vec<(&str, String)> = skate_syntax::parse(text)
        .errors()
        .iter()
        .map(|error| (error.code, error.message.clone()))
        .collect();
    let literal = (
        "E0154",
        "a literal `{` in a template is written `\\{`".to_string(),
    );
    assert_eq!(syntax, [literal.clone(), literal.clone(), literal]);
    let mut program = Program::new();
    program.add_file("index", "src/index.sk8", text.to_string());
    let analysis = analyze(&program);
    let problems: Vec<_> = analysis
        .diagnostics
        .iter()
        .filter(|d| d.level != Level::Notice)
        .cloned()
        .collect();
    assert!(
        problems.is_empty(),
        "{}",
        render_human(&problems, &program.files, false)
    );
}

/// A string literal that isn't one of a parameter's few values is named
/// as written, not as `string`: "found `string`" reads as though no text
/// would do, when it's `'robots'` that isn't allowed. A value that isn't
/// a literal is still called by its type, so the two can't be confused.
#[test]
fn a_literal_outside_a_union_is_named_as_written() {
    let case = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/features/page/rejects/other_meta_name");
    let (_, analysis) = analyse(&case);
    let [diagnostic] = &analysis.diagnostics[..] else {
        panic!("one diagnostic: {:?}", analysis.diagnostics);
    };
    assert_eq!(
        diagnostic.message,
        "expected `AllowedMetaName`, found `'robots'`"
    );
    assert_eq!(
        diagnostic.labels[0].message,
        "`'robots'` isn't one of `AllowedMetaName`'s values"
    );
    assert_eq!(
        diagnostic.help[0].message,
        "write one of `'description'`, `'author'`, `'keywords'`"
    );

    let case = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/features/page/rejects/meta_name_from_text");
    let (_, analysis) = analyse(&case);
    let [diagnostic] = &analysis.diagnostics[..] else {
        panic!("one diagnostic: {:?}", analysis.diagnostics);
    };
    assert_eq!(
        diagnostic.message,
        "expected `AllowedMetaName`, found `string`"
    );
    assert_eq!(diagnostic.labels[0].message, "this is `string`");
}

/// `count` with an argument counts the items a test keeps, so its fix
/// is `filter(…).length`, keeping the test: a lambda, a function named,
/// or for a value, a test for the items equal to it. The nearest wrong
/// answer, which it was: "use `length`", whose edit gave
/// `lines.length((line) => line == 'a')`.
#[test]
fn count_with_an_argument_is_filter_then_length() {
    let case = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/features/collections/rejects/count_with_a_test");
    let (_, analysis) = analyse(&case);
    let found: Vec<(&str, &str, &str)> = analysis
        .diagnostics
        .iter()
        .map(|d| {
            let help = &d.help[0];
            (
                d.message.as_str(),
                help.message.as_str(),
                help.edits[0].replacement.as_str(),
            )
        })
        .collect();
    let headline =
        "`string[]` has no function `count`: count the items a test keeps with `filter(…).length`";
    assert_eq!(
        found,
        [
            (
                headline,
                "write `lines.filter((line) => line == 'a').length`",
                "lines.filter((line) => line == 'a').length"
            ),
            (
                headline,
                "write `lines.filter(isLong).length`",
                "lines.filter(isLong).length"
            ),
            (
                headline,
                "to count the items equal to `'bb'`, write `lines.filter((item) => item == 'bb').length`",
                "lines.filter((item) => item == 'bb').length"
            ),
        ]
    );
}

/// `reduce(…, 0)` over decimals or floats is reported at the `0`, which
/// made the total an `integer`, with the start that fits: `0.00` for a
/// decimal, `float(0)` for a float, whichever side of the operator the
/// total is on. The nearest wrong answer, which it was: the operator in
/// the lambda, with "convert one side explicitly". An integer total
/// over integers is right and reported nowhere.
#[test]
fn a_total_started_from_zero_is_fixed_where_it_starts() {
    let case = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/features/collections/rejects/reduce_from_zero");
    let (program, analysis) = analyse(&case);
    let found: Vec<(&str, &str, &str, &str)> = analysis
        .diagnostics
        .iter()
        .map(|d| {
            let at = d.primary_span().unwrap();
            let text = &program.files.get(at.file).text;
            let help = &d.help[0];
            (
                d.message.as_str(),
                &text[at.start..at.end],
                help.message.as_str(),
                help.edits[0].replacement.as_str(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            (
                "`+` can't be used with `integer` and `decimal`: start the total from `0.00`",
                "0",
                "start from `0.00`, so the total is a `decimal`",
                "0.00"
            ),
            (
                "`+` can't be used with `float` and `integer`: start the total from `float(0)`",
                "0",
                "start from `float(0)`, so the total is a `float`",
                "float(0)"
            ),
        ]
    );
}

/// `for (constant [i, line] in lines)` is an index and an item, so its
/// fix is `enumerate()` with each field renamed to the name written, and
/// none renamed when the names are the fields'. Items that are arrays
/// were more likely meant to be taken apart, so they get the `match`,
/// inside the loop. The nearest wrong answer, which it was: a `match`
/// on `items` for every loop, of no use in a header.
#[test]
fn a_loop_destructuring_by_position_is_told_about_enumerate() {
    let case = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/features/array_patterns/rejects/destructured_in_a_loop");
    let (program, analysis) = analyse(&case);
    let text = &program
        .files
        .get(analysis.diagnostics[0].primary_span().unwrap().file)
        .text;
    let found: Vec<(&str, &str, Option<String>)> = analysis
        .diagnostics
        .iter()
        .map(|d| {
            let help = &d.help[0];
            let fixed = (!help.edits.is_empty()).then(|| {
                let mut fixed = text.clone();
                for edit in help.edits.iter().rev() {
                    fixed.replace_range(edit.span.start..edit.span.end, &edit.replacement);
                }
                let line = d.primary_span().unwrap().start;
                let start = fixed[..line].rfind('\n').unwrap() + 1;
                let end = start + fixed[start..].find('\n').unwrap();
                fixed[start..end].trim().to_string()
            });
            (d.message.as_str(), help.message.as_str(), fixed)
        })
        .collect();
    assert_eq!(
        found,
        [
            (
                "a `for` takes its items one at a time: to get each item's index, loop over `lines.enumerate()`",
                "write `for (constant { index as i, item as line } in lines.enumerate())`",
                Some(
                    "for (constant { index as i, item as line } in lines.enumerate()) {"
                        .to_string()
                )
            ),
            (
                "a `for` takes its items one at a time: to get each item's index, loop over `lines.slice(0, 1).enumerate()`",
                "write `for (constant { index, item } in lines.slice(0, 1).enumerate())`",
                Some(
                    "for (constant { index, item } in lines.slice(0, 1).enumerate()) {".to_string()
                )
            ),
            (
                "the length of a `string[]` isn't known until the program runs, so a `for` can't destructure it by position",
                "bind each item whole, `for (constant item in pairs)`, and test its shape inside the loop: `match (item) { [first, second, ...rest] => …, else => … }`",
                None
            ),
        ]
    );
}

/// Other languages' names for an item's index point at `enumerate()`,
/// renamed where the call carries over and explained where it doesn't;
/// `enumerate` on a `Map`, a `Set` or an `Iterator` says what each has
/// instead. The nearest wrong answers: the bare list of what an array
/// has (it was), and "use `length`" for an `Iterator`, which has none
/// (the `count` habit, had `Iterator` joined the table without its own
/// arms).
#[test]
fn index_habits_point_at_enumerate() {
    let case = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/features/array_enumerate/rejects/habit_names");
    let (_, analysis) = analyse(&case);
    let found: Vec<(String, String)> = analysis
        .diagnostics
        .iter()
        .map(|d| {
            let help = &d.help[0];
            let fix = help
                .edits
                .first()
                .map(|edit| edit.replacement.clone())
                .unwrap_or_default();
            (help.message.clone(), fix)
        })
        .collect();
    let expected = [
        ("use `enumerate`", "enumerate"),
        ("use `enumerate`", "enumerate"),
        (
            "loop over it: `for (constant { index, item } in items.enumerate()) { … }`",
            "",
        ),
        (
            "loop over its entries: `for (constant { key, value } in map)`",
            "",
        ),
        (
            "make an array of its items first: `set.values.toArray().enumerate()`",
            "",
        ),
        (
            "make an array of the items first: `items.toArray().enumerate()`",
            "",
        ),
    ];
    let expected: Vec<(String, String)> = expected
        .iter()
        .map(|(help, fix)| (help.to_string(), fix.to_string()))
        .collect();
    assert_eq!(found, expected);
}

/// lz4 is chosen for speed, so its fix keeps that: `'zstd'` alone would
/// compress at the default `'balanced'`. A level the call already
/// writes is the user's choice, and stays.
#[test]
fn the_fix_for_lz4_keeps_it_fast() {
    let case = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/features/compression/rejects/foreign_formats");
    let (program, analysis) = analyse(&case);
    let fixed_line = |line: &str| {
        let diagnostic = analysis
            .diagnostics
            .iter()
            .find(|d| {
                let at = d.primary_span().unwrap();
                let text = &program.files.get(at.file).text;
                text[..at.start]
                    .rsplit('\n')
                    .next()
                    .unwrap()
                    .starts_with(line)
            })
            .unwrap_or_else(|| panic!("a diagnostic on `{line}`"));
        let text = &program
            .files
            .get(diagnostic.primary_span().unwrap().file)
            .text;
        let help = &diagnostic.help[0];
        let mut fixed = text.clone();
        for edit in help.edits.iter().rev() {
            fixed.replace_range(edit.span.start..edit.span.end, &edit.replacement);
        }
        let fixed = fixed
            .lines()
            .find(|l| l.starts_with(line))
            .unwrap()
            .to_string();
        (help.message.clone(), fixed)
    };
    assert_eq!(
        fixed_line("constant quick"),
        (
            "write `'zstd', 'fastest'`".to_string(),
            "constant quick = (body: bytes): bytes => compress(body, 'zstd', 'fastest');"
                .to_string()
        )
    );
    assert_eq!(
        fixed_line("constant small"),
        (
            "write `'zstd'`".to_string(),
            "constant small = (body: bytes): bytes => compress(body, 'zstd', 'smallest');"
                .to_string()
        )
    );
}

/// A format passed to `decompress` names data already in it, which no
/// other format reads, so it gets no fix: only where the data is
/// written can the format change. `compress` with the same format, in
/// the same file, still gets its fix, so the assertion can fail.
#[test]
fn decompress_offers_no_format_in_place_of_a_foreign_one() {
    let case = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/features/compression/rejects/foreign_formats_read");
    let (program, analysis) = analyse(&case);
    let on_line = |line: &str| {
        analysis
            .diagnostics
            .iter()
            .find(|d| {
                let at = d.primary_span().unwrap();
                let text = &program.files.get(at.file).text;
                text[..at.start]
                    .rsplit('\n')
                    .next()
                    .unwrap()
                    .starts_with(line)
            })
            .unwrap_or_else(|| panic!("a diagnostic on `{line}`"))
    };
    for (line, note) in [
        (
            "constant quick",
            "Skate can't read lz4 or snappy data, and neither `'gzip'` nor `'zstd'` reads it.",
        ),
        (
            "constant deflated",
            "Skate doesn't read raw deflate yet. `'gzip'` is deflate with a header and a checksum, so it can't read deflate without them.",
        ),
        (
            "constant brotli",
            "Skate doesn't read brotli yet, and neither `'gzip'` nor `'zstd'` reads brotli data.",
        ),
    ] {
        let diagnostic = on_line(line);
        assert_eq!(diagnostic.notes.last().map(String::as_str), Some(note));
        let [help] = &diagnostic.help[..] else {
            panic!("one help on `{line}`: {:?}", diagnostic.help);
        };
        assert_eq!(
            help.message,
            "where you choose how the data is stored, write it with `compress(data, 'gzip')` or `'zstd'` instead"
        );
        assert!(
            help.edits.is_empty(),
            "no fix on `{line}`: {:?}",
            help.edits
        );
    }
    let written = on_line("constant written");
    assert_eq!(written.help[0].message, "write `'zstd', 'fastest'`");
    assert_eq!(written.help[0].edits.len(), 1);
}

#[test]
fn go_to_definition_and_references() {
    let case =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/semantic/ok/app");
    let (program, analysis) = analyse(&case);
    let index = program
        .infos
        .iter()
        .find(|info| info.module == "index")
        .unwrap()
        .id;
    let text = &program.files.get(index).text;
    // `findUser(` in `respond` resolves to its declaration in lib/users.sk8.
    let use_at = text.find("lookUp(request").unwrap();
    let (file, range) = analysis.definition_at(index, use_at).unwrap();
    assert_eq!(program.info(file).module, "lib.users");
    assert_eq!(&program.files.get(file).text[range], "findUser");
    // `greeting` is used once and declared once.
    let greeting = text.find("greeting}").unwrap();
    assert_eq!(analysis.references(index, greeting).len(), 2);
    // The outline lists the file's top-level names in order.
    let names: Vec<&str> = analysis
        .symbols(index)
        .iter()
        .map(|d| d.name.as_str())
        .collect();
    assert_eq!(names[..3], ["routes", "respond", "home"]);
}

/// A file whose own code hasn't changed renders the same IR after the
/// standard library gains a function. That is what a symbol buys over a
/// `FunctionId`: an id is an index into one program's function table and
/// the standard library comes first, so one addition renumbered every
/// function after it and rewrote the id in every call in every
/// snapshot -- 107 files for one, 99% of the moved lines pure
/// renumbering.
///
/// Both halves are asserted, because the first alone would pass if the
/// addition changed nothing: the addition really does renumber (the ids
/// move), and the rendering doesn't follow it (the text is identical).
///
/// The standard library is baked into the binary, so the added file is
/// built here rather than in a corpus project; its sibling for the
/// bytecode rendering is `a_standard_library_addition_leaves_the_disassembly_alone`
/// in `crates/skate-compile/tests/compile.rs`.
#[test]
fn a_standard_library_addition_leaves_the_ir_alone() {
    // Reads a std function (`length`) and declares functions of its own,
    // so the rendering holds both a std callee's symbol and its own; and
    // makes and passes on a failure, so it holds trace sites too.
    const SOURCE: &str = "import @skate.errors [SimpleError];\n\
                          export constant counted = (items: integer[]): integer => items.length;\n\
                          export constant checked = (n: integer): Result<integer, SimpleError> => {\n    \
                              fail SimpleError({ reason: 'negative' }) if (n < 0);\n    \
                              return ok(n);\n\
                          };\n\
                          export constant passed = (n: integer): Result<integer, SimpleError> => {\n    \
                              constant value = try checked(n);\n    \
                              return ok(value);\n\
                          };\n\
                          export constant main = (): integer => counted([1, 2]);\n";
    // Ahead of the project's file, so every function after it moves; and
    // with a failure of its own, so every trace site after it moves too.
    const ADDED: &str = "import @skate.errors [SimpleError];\n\
                         export constant doubled = (self: integer): integer => native;\n\
                         export constant refused = (): Result<integer, SimpleError> => {\n    \
                             fail SimpleError({ reason: 'no' });\n\
                         };\n";

    let lowered = |extra: Option<&str>| {
        let mut program = Program::new();
        if let Some(text) = extra {
            let id = program.add_file("@skate.extra", "<@skate.extra>", text.to_string());
            program
                .infos
                .iter_mut()
                .find(|info| info.id == id)
                .expect("the file was added")
                .is_std = true;
        }
        let index = program.add_file("index", "src/index.sk8", SOURCE.to_string());
        let analysis = analyze(&program);
        let problems: Vec<_> = analysis
            .diagnostics
            .iter()
            .filter(|d| d.level == Level::Error)
            .cloned()
            .collect();
        assert!(
            problems.is_empty(),
            "{}",
            render_human(&problems, &program.files, false)
        );
        let ir = skate_semantics::ir::pretty_files(&analysis.module, &analysis.types, &|file| {
            file == index
        });
        let ids: Vec<u32> = analysis
            .module
            .functions
            .iter()
            .enumerate()
            .filter(|(_, f)| f.file == index)
            .map(|(i, _)| i as u32)
            .collect();
        // Where the project's own spans start in the program-wide table.
        let first_span = analysis
            .module
            .spans
            .iter()
            .position(|(file, _)| *file == index);
        (ir, ids, first_span)
    };

    let (before, ids_before, spans_before) = lowered(None);
    let (after, ids_after, spans_after) = lowered(Some(ADDED));
    assert_ne!(
        ids_before, ids_after,
        "the added standard-library function has to renumber the project's \
         functions, or this proves nothing: ids {ids_before:?}"
    );
    assert_ne!(
        spans_before, spans_after,
        "the added standard-library failure has to renumber the project's \
         spans, or this proves nothing about trace sites"
    );
    assert_eq!(
        before, after,
        "the project's IR moved when the standard library gained a function"
    );
    assert!(
        before.contains("fn index.counted") && before.contains("call index.counted("),
        "a function is named by its file and name, in its header and at its \
         call:\n{before}"
    );
    assert!(
        before.contains("call @skate.array.$Item[].length("),
        "a standard-library callee is named by the symbol its native is \
         found under:\n{before}"
    );
    // A trace site is where its `fail` or `try` is in the file: the byte
    // offset, which no other file can move.
    let fail_at = SOURCE.find("fail SimpleError").expect("the source fails");
    let try_at = SOURCE.find("try checked").expect("the source passes it on");
    assert!(
        before.contains(&format!(") @{fail_at}")) && before.contains(&format!(") @{try_at}")),
        "a trace site is written as its offset in the file ({fail_at}, {try_at}):\n{before}"
    );
}

/// Every standard-library function's name starts with a verb, and a
/// program written with a name from before that rule is one mechanical
/// fix from working. Each old name in `renamed_std_names` is fixed, and
/// what the fix changes is written out here by hand: the lines that
/// read differently once it's applied, an import it adds included.
#[test]
fn an_old_standard_library_name_is_fixed_to_its_new_one() {
    let case = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/semantic/err/renamed_std_names");
    let (program, analysis) = analyse(&case);
    let fixed = |file: &str, old: &str| {
        let diagnostic = analysis
            .diagnostics
            .iter()
            .find(|d| {
                let at = d.primary_span().unwrap();
                let source = program.files.get(at.file);
                // `Environment.all`: the name, and what's written before it.
                let (before, name) = match old.rsplit_once('.') {
                    Some((before, name)) => (format!("{before}."), name),
                    None => (String::new(), old),
                };
                source.name.ends_with(file)
                    && &source.text[at.start..at.end] == name
                    && source.text[..at.start].ends_with(&before)
            })
            .unwrap_or_else(|| panic!("a diagnostic on `{old}` in `{file}`"));
        let text = &program
            .files
            .get(diagnostic.primary_span().unwrap().file)
            .text;
        let [help] = &diagnostic.help[..] else {
            panic!("one fix for `{old}`: {:?}", diagnostic.help);
        };
        assert_eq!(
            help.applicability,
            skate_diagnostics::Applicability::Mechanical,
            "the fix for `{old}` is mechanical"
        );
        let mut result = text.clone();
        for edit in help.edits.iter().rev() {
            result.replace_range(edit.span.start..edit.span.end, &edit.replacement);
        }
        result
            .lines()
            .filter(|l| !text.lines().any(|before| before == *l))
            .map(|l| l.trim().to_string())
            .collect::<Vec<_>>()
    };
    for (file, old, expected) in [
        (
            "imports.test.sk8",
            "it",
            &["import @skate.test [describe, test, requested];"][..],
        ),
        (
            "imports.test.sk8",
            "requested",
            &["import @skate.test [describe, it, readRequests];"],
        ),
        (
            "calls.test.sk8",
            "it",
            &["test('keeps the name', () => {});"],
        ),
        (
            "calls.test.sk8",
            "logged",
            &[
                "import @skate.test [readLog];",
                "constant entries = readLog();",
            ],
        ),
        (
            "members.sk8",
            "db.all",
            &[
                "constant everyone = (db: Database): string[] => db.fetchAll(string, sql`SELECT name FROM users`) ?? [];",
            ],
        ),
        (
            "members.sk8",
            "db.one",
            &[
                "constant first = (db: Database): string => db.fetchOne(string, sql`SELECT name FROM users`) ?? '';",
            ],
        ),
        (
            "members.sk8",
            "db.oneOrNull",
            &[
                "constant maybe = (db: Database): string | null => db.fetchOneOrNull(string, sql`SELECT name`) ?? null;",
            ],
        ),
        (
            "members.sk8",
            "as",
            &["constant name = (json: Json): string => json['name']?.readAs(string) ?? '';"],
        ),
        (
            "members.sk8",
            "Json.from",
            &["constant wrapped = (count: integer): Json => Json.fromData(count);"],
        ),
        (
            "members.sk8",
            "Secret.of",
            &["constant hidden = (password: string): Secret<string> => Secret.create(password);"],
        ),
        (
            "members.sk8",
            "bytes.random",
            &["constant salt = (): bytes => bytes.generateRandom(16);"],
        ),
        (
            "members.sk8",
            "totp.code",
            &["constant code = (totp: Totp): string => totp.generateCode();"],
        ),
        (
            "members.sk8",
            "totp.setupLink",
            &["constant link = (totp: Totp): string => totp.createSetupLink('Shop', 'ann');"],
        ),
        (
            "crypto.sk8",
            "hmac",
            &["import @skate.crypto [computeHmac, equalInConstantTime];"],
        ),
        (
            "crypto.sk8",
            "equalInConstantTime",
            &["import @skate.crypto [hmac, isEqualInConstantTime];"],
        ),
        (
            "members.sk8",
            "profileName",
            &[
                "import @skate.process [readProfileName];",
                "constant profile = (): string => readProfileName();",
            ],
        ),
        (
            "members.sk8",
            "Environment.all",
            &["constant variables = (): Environment => Environment.read();"],
        ),
        (
            "members.sk8",
            "ProfileParameters.all",
            &["constant parameters = (): ProfileParameters => ProfileParameters.read();"],
        ),
        (
            "members.sk8",
            "count.quotient",
            &["constant half = (count: integer): integer => count.divideWhole(2);"],
        ),
        (
            "members.sk8",
            "headers.all",
            &[
                "constant cookies = (request: Request): string[] => request.headers.getAll('cookie');",
            ],
        ),
        (
            "members.sk8",
            "query.all",
            &["constant tags = (request: Request): string[] => request.url.query.getAll('tag');"],
        ),
        (
            "members.sk8",
            "prices.keys()",
            &[
                "constant names = (prices: Map<string, decimal>): string[] => prices.keys.toArray();",
            ],
        ),
        (
            "members.sk8",
            "wholeMatch",
            &[
                "constant whole = (text: string): boolean => regex`[a-z]+`.matchWhole(text) != null;",
            ],
        ),
        (
            "members.sk8",
            "firstMatch",
            &["constant digit = (text: string): boolean => regex`[0-9]`.matchFirst(text) != null;"],
        ),
        (
            "members.sk8",
            "allMatches",
            &["constant digits = (text: string): integer => regex`[0-9]`.matchAll(text).length;"],
        ),
        (
            "members.sk8",
            "cache.pipeline",
            &["cache.sendPipeline(integer[], [redis`INCR a`]);"],
        ),
    ] {
        assert_eq!(
            fixed(file, old),
            expected,
            "the fix for `{old}` in `{file}`"
        );
    }
}

/// Two diagnostics write a renamed function into their help, and the
/// rename moved them with it: `/=` on an `integer` divides with
/// `divideWhole`, and `==` on a `Secret` compares with
/// `isEqualInConstantTime`.
#[test]
fn a_help_that_names_a_function_names_it_as_it_is_now() {
    let help_for = |case: &str, code: &str| {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/features")
            .join(case);
        let (_, analysis) = analyse(&folder);
        let diagnostic = analysis
            .diagnostics
            .iter()
            .find(|d| d.code == code)
            .unwrap_or_else(|| panic!("{code} in {case}"));
        diagnostic.help[0].message.clone()
    };
    assert_eq!(
        help_for("arithmetic/rejects/divide_and_assign", "E0347"),
        "divide and assign: `count = count.divideWhole(2)`"
    );
    assert_eq!(
        help_for("secrets/rejects/equality", "E0357"),
        "compare in constant time, after `import @skate.crypto [isEqualInConstantTime];`: \
         `isEqualInConstantTime(bytes(given.reveal()), bytes(stored.reveal()))`"
    );
}

/// `embedFiles`' refusals that need a folder git can't hold: an empty
/// one, and files too large for the repository. Each file a pattern
/// matches is read by `embedFile`'s rules, so one over 4 MB is embedded
/// with a warning naming it (L0013) and one over 64 MB is refused
/// (E0654); a folder holding only empty folders holds no file for
/// `**` to match (E0766). The other refusals are cases in
/// `corpus/features/embedded_file_sets`.
#[test]
fn embedded_files_are_checked_file_by_file() {
    let codes_for = |files: &[(&str, Option<u64>)]| -> (Vec<String>, Vec<String>) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("skate-embed-folder-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (path, size) in files {
            let at = root.join(path);
            match size {
                None => std::fs::create_dir_all(&at).unwrap(),
                Some(size) => {
                    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                    std::fs::File::create(&at).unwrap().set_len(*size).unwrap();
                }
            }
        }
        let mut program = Program::new();
        program.root = Some(root.clone());
        let id = program.add_file(
            "index",
            "src/index.sk8",
            "import @skate.embed [embedFiles];\n\nconstant pages = embedFiles('pages/**');\n"
                .to_string(),
        );
        program.entrypoint = Some(id);
        let analysis = analyze(&program);
        let _ = std::fs::remove_dir_all(&root);
        let show = |diagnostics: &[skate_diagnostics::Diagnostic]| -> Vec<String> {
            diagnostics
                .iter()
                .map(|d| format!("{} {}", d.code, d.message))
                .collect()
        };
        (show(&analysis.diagnostics), show(&analysis.lints))
    };
    assert_eq!(
        codes_for(&[
            ("pages/a.txt", Some(3)),
            ("pages/b/video.mp4", Some(5 << 20))
        ]),
        (
            Vec::new(),
            vec![
                "L0013 `pages/b/video.mp4` is 5.0 MB, and it will be inside the built program"
                    .to_string()
            ]
        )
    );
    assert_eq!(
        codes_for(&[
            ("pages/a.txt", Some(3)),
            ("pages/b/video.mp4", Some(65 << 20))
        ])
        .0,
        ["E0654 `pages/b/video.mp4` is 65 MB, and an embedded file can be at most 64 MB"]
    );
    assert_eq!(
        codes_for(&[("pages/drafts/old", None)]).0,
        ["E0766 no file in `pages/` matches `pages/**`"]
    );
}
