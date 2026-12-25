//! Checks the error index against the compiler: every code
//! the compiler can emit is documented, and every documented example does
//! what its entry says.

use std::path::Path;
use std::process::Command;

use rayon::prelude::*;
use skate_diagnostics::error_index::{self, ERROR_INDEX};

/// Diagnostic codes written in the compiler's source (not its tests).
fn codes_in_source() -> Vec<(String, String)> {
    fn walk(dir: &Path, found: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "tests" && name != "snapshots" {
                    walk(&path, found);
                }
            } else if name.ends_with(".rs") && name != "tests.rs" {
                let text = std::fs::read_to_string(&path).unwrap();
                let bytes = text.as_bytes();
                for (i, _) in text.match_indices('"') {
                    let candidate = &bytes[i + 1..(i + 7).min(bytes.len())];
                    let is_code = candidate.len() == 6
                        && matches!(candidate[0], b'E' | b'L' | b'N')
                        && candidate[1..5].iter().all(u8::is_ascii_digit)
                        && candidate[5] == b'"';
                    if is_code {
                        let code = String::from_utf8_lossy(&candidate[..5]).into_owned();
                        found.push((code, path.display().to_string()));
                    }
                }
            }
        }
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(crates).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            walk(&src, &mut found);
        }
    }
    found
}

#[test]
fn every_emitted_code_is_documented() {
    let missing: Vec<String> = codes_in_source()
        .into_iter()
        .filter(|(code, _)| error_index::explain(code).is_none())
        .map(|(code, file)| format!("{code} (used in {file})"))
        .collect();
    assert!(
        missing.is_empty(),
        "add an entry in crates/skate-diagnostics/codes/ for each of:\n{}",
        missing.join("\n")
    );
}

/// The standard library refuses with Skate's own codes (`refuse` in
/// `@skate.diagnostics`), unprefixed where a package's is prefixed with
/// its name, so each must be one the error index explains: every
/// `code: '…'` written in `packages/skate/`, outside comments, where a
/// `Diagnostic` is built. E0692, the route table's conflicts, is one.
// describes: "@skate.diagnostics.sk8"
#[test]
fn every_code_the_standard_library_refuses_with_is_documented() {
    let std = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/skate");
    let mut found = Vec::new();
    let mut stack = vec![std];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "sk8") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for line in text
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"))
            {
                for (at, _) in line.match_indices("code: '") {
                    let rest = &line[at + "code: '".len()..];
                    let code = rest.split('\'').next().unwrap_or_default();
                    found.push((code.to_string(), path.display().to_string()));
                }
            }
        }
    }
    assert!(
        found.iter().any(|(code, _)| code == "E0692"),
        "E0692 wasn't found in packages/skate: {found:?}"
    );
    let missing: Vec<String> = found
        .iter()
        .filter(|(code, _)| error_index::explain(code).is_none())
        .map(|(code, file)| format!("{code} (in {file})"))
        .collect();
    assert!(
        missing.is_empty(),
        "the standard library refuses with Skate's own codes, so each needs a page in crates/skate-diagnostics/codes/:\n{}",
        missing.join("\n")
    );
}

/// The codes once given and no longer, from `codes/retired.toml`, each
/// with the date it was retired and why.
fn retired() -> Vec<(String, String, String)> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../skate-diagnostics/codes/retired.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    let table: toml::Table = text.parse().unwrap();
    table
        .into_iter()
        .map(|(code, entry)| {
            let field = |name: &str| {
                entry
                    .get(name)
                    .and_then(toml::Value::as_str)
                    .unwrap_or_else(|| panic!("{code} in retired.toml has no `{name}`"))
                    .to_string()
            };
            let (retired, reason) = (field("retired"), field("reason"));
            (code, retired, reason)
        })
        .collect()
}

/// The next number in `code`'s series (its letter and first two digits,
/// `E07`) that no page and no retired code has: `E0777` for `E0732`
/// while `E0776` is the highest.
fn next_free(code: &str, retired: &[(String, String, String)]) -> String {
    let series = &code[..3];
    let taken = ERROR_INDEX
        .iter()
        .map(|(code, _)| *code)
        .chain(retired.iter().map(|(code, _, _)| code.as_str()))
        .filter(|taken| taken.starts_with(series))
        .filter_map(|taken| taken[1..].parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    format!("{}{:04}", &code[..1], taken + 1)
}

/// A retired code is never given again: one with a page, or written in
/// the compiler's source, is refused, naming the next free number. The
/// list is the record, so this needs no git history.
#[test]
fn no_retired_code_is_given_again() {
    let retired = retired();
    let in_source = codes_in_source();
    let mut reused = Vec::new();
    for (code, _, _) in &retired {
        let used = in_source
            .iter()
            .find(|(used, _)| used == code)
            .map(|(_, file)| format!(" (used in {file})"));
        if error_index::explain(code).is_some() || used.is_some() {
            reused.push(format!(
                "{code}{}: it's retired, so give the next free code, {}, instead",
                used.unwrap_or_default(),
                next_free(code, &retired)
            ));
        }
    }
    assert!(
        reused.is_empty(),
        "crates/skate-diagnostics/codes/retired.toml lists codes that are in use again:\n{}",
        reused.join("\n")
    );
}

/// Each retired code is a code, with the date it went as `YYYY-MM-DD`
/// and a reason, so the list stays a record a person can read.
#[test]
fn every_retired_code_says_when_and_why() {
    let retired = retired();
    assert!(!retired.is_empty());
    for (code, date, reason) in &retired {
        let bytes = code.as_bytes();
        assert!(
            bytes.len() == 5
                && matches!(bytes[0], b'E' | b'L' | b'N')
                && bytes[1..].iter().all(u8::is_ascii_digit),
            "`{code}` in retired.toml isn't a code"
        );
        let parts: Vec<&str> = date.split('-').collect();
        assert!(
            matches!(parts.as_slice(), [y, m, d] if y.len() == 4 && m.len() == 2 && d.len() == 2
                && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()))),
            "{code}'s `retired` is `{date}`, not a date such as '2026-11-26'"
        );
        assert!(!reason.trim().is_empty(), "{code} has an empty `reason`");
    }
    // The witness for `next_free`: past the series' highest number,
    // whether a page or a retired code holds it.
    let highest = ERROR_INDEX
        .iter()
        .map(|(code, _)| *code)
        .filter(|code| code.starts_with("E07"))
        .max()
        .unwrap();
    let expected = format!("E{:04}", highest[1..].parse::<u32>().unwrap() + 1);
    assert_eq!(next_free("E0732", &retired), expected);
    let with_one_more = [(
        format!("E{:04}", highest[1..].parse::<u32>().unwrap() + 5),
        String::new(),
        String::new(),
    )];
    assert_eq!(
        next_free("E0732", &with_one_more),
        format!("E{:04}", highest[1..].parse::<u32>().unwrap() + 6)
    );
}

#[test]
fn every_entry_is_complete() {
    for (code, explanation) in ERROR_INDEX {
        assert!(
            explanation.starts_with(&format!("# {code}: ")),
            "{code}: the first line must be `# {code}: title`"
        );
        for section in ["## Why", "## Wrong", "## Right", "## How to fix it"] {
            assert!(
                explanation.contains(section),
                "{code} is missing `{section}`"
            );
        }
    }
}

/// Skate has no tuple type, so nothing comes as a pair: a `Map`'s
/// entries are `{ key, value }` records, and `[key, value]` in a `for`
/// is E0345. E0327's page said a `Map` iterates "as `[key, value]`
/// pairs" long after the diagnostic itself said records.
#[test]
fn no_entry_writes_a_map_entry_as_a_pair() {
    for (code, explanation) in ERROR_INDEX {
        assert!(
            !explanation.contains("[key, value]"),
            "{code} writes a map's entries as `[key, value]`: they're `{{ key, value }}` records"
        );
    }
}

/// The diagnostic codes an example produces: syntax errors, plus (when
/// `semantic`) the analysis of a small project. An example may hold several files,
/// each starting with a `// file: src/path.sk8` line; otherwise it's one
/// file, `src/index.sk8` (the entrypoint).
fn codes_for(example: &str, semantic: bool, lints: bool) -> Vec<String> {
    let mut files: Vec<(String, String)> = Vec::new();
    for line in example.lines() {
        if let Some(path) = line.strip_prefix("// file: ") {
            files.push((path.to_string(), String::new()));
            continue;
        }
        if files.is_empty() {
            files.push(("src/index.sk8".to_string(), String::new()));
        }
        let text = &mut files.last_mut().unwrap().1;
        text.push_str(line);
        text.push('\n');
    }
    let mut codes: Vec<String> = Vec::new();
    let mut program = skate_semantics::Program::new();
    // A file that isn't Skate (`// file: assets/site.css`) is written to
    // a project folder of its own, for `embedFile` to find; one named
    // `(… MB)` is made that size, empty, as a stand-in for a large file.
    // So does a message file, for `addMessages`.
    if example.contains("embedFile") || example.contains("addMessages") {
        program.root = Some(project_folder(&files));
    }
    let files: Vec<(String, String)> = files
        .into_iter()
        .filter(|(path, _)| path.ends_with(".sk8"))
        .collect();
    for (path, text) in &files {
        codes.extend(
            skate_syntax::parse(text)
                .errors()
                .iter()
                .map(|error| error.code.to_string()),
        );
        // `// file: @acme.billing/index.sk8`: a dependency's file. The
        // package exports only its `index`, and the project lists it.
        if let Some((package, local)) = path.split_once('/').filter(|(p, _)| p.starts_with('@')) {
            let local = local.trim_end_matches(".sk8").replace('/', ".");
            if program.package(package).is_none() {
                program.packages.push(skate_semantics::PackageInfo {
                    name: package.to_string(),
                    version: "1.0.0".to_string(),
                    exports: vec!["index".to_string()],
                    dependencies: Vec::new(),
                    capabilities: Vec::new(),
                });
                program.dependencies.push(package.to_string());
            }
            program.add_package_file(package, &local, path, text.clone());
            continue;
        }
        let module = path
            .trim_start_matches("src/")
            .trim_end_matches(".sk8")
            .replace('/', ".");
        let id = program.add_file(&module, path, text.clone());
        if module == "index" {
            program.entrypoint = Some(id);
        }
    }
    if !semantic {
        return codes;
    }
    program.add_message_files();
    let analysis = skate_semantics::analyze(&program);
    codes.extend(
        analysis
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.clone()),
    );
    // Lints and notices read a valid program, as `skate check` does.
    if lints && codes.is_empty() {
        codes.extend(
            skate_lint::lint(&program, &analysis)
                .into_iter()
                .map(|d| d.code),
        );
    }
    if let Some(root) = &program.root {
        let _ = std::fs::remove_dir_all(root);
    }
    codes
}

/// A new folder holding the example's files that aren't Skate, for a
/// project's root.
fn project_folder(files: &[(String, String)]) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("skate-error-index-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    for (path, text) in files.iter().filter(|(path, _)| !path.ends_with(".sk8")) {
        let (path, size) = match path.split_once(" (") {
            Some((path, size)) => {
                let megabytes: u64 = size.trim_end_matches(" MB)").parse().unwrap();
                (path, Some(megabytes << 20))
            }
            None => (path.as_str(), None),
        };
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        let file = std::fs::File::create(&at).unwrap();
        match size {
            Some(size) => file.set_len(size).unwrap(),
            None => std::fs::write(&at, text).unwrap(),
        }
    }
    root
}

/// The diagnostic codes a project made of these files (`skate.toml`
/// among them) produces when `skate serve` loads it under `production`:
/// its settings, its code, and what its constants take.
fn load_codes(example: &str) -> Vec<String> {
    let mut files: Vec<(String, String)> = Vec::new();
    for line in example.lines() {
        if let Some(path) = line.strip_prefix("// file: ") {
            files.push((path.to_string(), String::new()));
        } else if let Some((_, text)) = files.last_mut() {
            text.push_str(line);
            text.push('\n');
        }
    }
    let root = project_folder(&files);
    for (path, text) in files.iter().filter(|(path, _)| path.ends_with(".sk8")) {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    let read = skate_config::read(&root.join("skate.toml")).unwrap();
    let mut codes: Vec<String> = read.diagnostics.iter().map(|d| d.code.clone()).collect();
    let profile = read.config.profile("production").unwrap();
    let project = skate_semantics::Project::from_config(&root.join("skate.toml")).unwrap();
    match skate_program::load_with(
        &project,
        skate_std::natives(),
        skate_vm::Limits::default().enable_checks(),
        &profile.parameters,
        skate_program::Tests::LeaveOut,
    ) {
        Ok(loaded) => codes.extend(loaded.check_shared(profile).err().map(|d| d.code)),
        Err(skate_program::LoadError::Diagnostics { diagnostics, .. }) => {
            codes.extend(diagnostics.into_iter().map(|d| d.code));
        }
        Err(error) => panic!("{error}"),
    }
    let _ = std::fs::remove_dir_all(&root);
    codes
}

/// The diagnostic codes `skate serve` and `skate build` refuse a project
/// with, when its only file, `src/index.sk8`, has this text: its errors,
/// or E0727 when it exports no `app`.
fn served_codes(example: &str) -> Vec<String> {
    let root = project_folder(&[("skate.toml".to_string(), write_project_table())]);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/index.sk8"), example).unwrap();
    let project = skate_semantics::Project::from_config(&root.join("skate.toml")).unwrap();
    let codes = match skate_program::compile_to_run(&project) {
        Ok((compiled, _)) => compiled
            .app
            .err()
            .map(|nothing| nothing.diagnostic().code)
            .into_iter()
            .collect(),
        Err(skate_program::LoadError::Diagnostics { diagnostics, .. }) => {
            diagnostics.into_iter().map(|d| d.code).collect()
        }
        Err(error) => panic!("{error}"),
    };
    let _ = std::fs::remove_dir_all(&root);
    codes
}

/// The diagnostic codes a program whose only file, `src/index.sk8`, has
/// this text is refused with: its errors, or those a check that runs as
/// it loads gives (`finish`'s E0692), as every tool that loads it says
/// them. An example in `// file:` parts gives the project's files
/// instead, for one that embeds some.
fn refused_codes(example: &str) -> Vec<String> {
    let mut files = vec![("skate.toml".to_string(), write_project_table())];
    for line in example.lines() {
        if let Some(path) = line.strip_prefix("// file: ") {
            files.push((path.to_string(), String::new()));
        } else if files.len() > 1 {
            let text = &mut files.last_mut().unwrap().1;
            text.push_str(line);
            text.push('\n');
        }
    }
    if files.len() == 1 {
        files.push(("src/index.sk8".to_string(), example.to_string()));
    }
    let root = project_folder(&files);
    for (path, text) in files.iter().filter(|(path, _)| path.ends_with(".sk8")) {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    let project = skate_semantics::Project::from_config(&root.join("skate.toml")).unwrap();
    let codes = match skate_program::load_with(
        &project,
        skate_std::natives(),
        skate_vm::Limits::default().enable_checks(),
        &Default::default(),
        skate_program::Tests::LeaveOut,
    ) {
        Ok(_) => Vec::new(),
        Err(
            skate_program::LoadError::Diagnostics { diagnostics, .. }
            | skate_program::LoadError::Refused { diagnostics, .. },
        ) => diagnostics.into_iter().map(|d| d.code).collect(),
        Err(error) => panic!("{error}"),
    };
    let _ = std::fs::remove_dir_all(&root);
    codes
}

/// The diagnostic codes `skate doc` reports for a standard-library file
/// with this text, read in place of `@skate.qr`, which no other file of
/// the standard library imports.
fn doc_codes(example: &str) -> Vec<String> {
    let text = format!("{}\n", example.trim_end());
    match skate_doc::render_std_page("@skate.qr", "packages/skate/qr.sk8", &text, 1) {
        Ok(_) => Vec::new(),
        Err(skate_doc::Refusal::Problems { diagnostics, .. }) => {
            diagnostics.into_iter().map(|d| d.code).collect()
        }
        Err(other) => panic!("{other:?}"),
    }
}

/// The diagnostic codes a `.mf2` message file with this text produces.
fn message_file_codes(example: &str) -> Vec<String> {
    let text = format!("{}\n", example.trim_end());
    let file = skate_diagnostics::Files::new().add("i18n/pages.en.mf2", text.as_str());
    skate_mf2::parse_resource(&text, file)
        .1
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

/// The diagnostic codes a project's path dependencies produce when
/// they're read: the example's files, `// file: skate.toml` the
/// project's and `// file: ../shared/skate.toml` a library's beside it,
/// are written to a folder of their own first.
fn path_codes(example: &str) -> Vec<String> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let base = std::env::temp_dir().join(format!("skate-paths-{}-{n}", std::process::id()));
    let project = base.join("app");
    let _ = std::fs::remove_dir_all(&base);
    let mut files: Vec<(String, String)> = Vec::new();
    for line in example.lines() {
        if let Some(path) = line.strip_prefix("// file: ") {
            files.push((path.to_string(), String::new()));
        } else if let Some((_, text)) = files.last_mut() {
            text.push_str(line);
            text.push('\n');
        }
    }
    for (path, text) in &files {
        let at = project.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, text).unwrap();
    }
    let toml = &files.iter().find(|(p, _)| p == "skate.toml").unwrap().1;
    let mut sources = skate_diagnostics::Files::new();
    let file = sources.add("skate.toml", toml.as_str());
    let (settings, mut problems) = skate_config::parse(toml, file);
    let (_, unread) = skate_lock::read_path_libraries(&project, &settings, &mut sources);
    problems.extend(unread);
    let _ = std::fs::remove_dir_all(&base);
    problems.into_iter().map(|d| d.code).collect()
}

/// The `[project]` table every real `skate.toml` has, naming this Skate.
/// The only place these tests write the version.
fn write_project_table() -> String {
    format!(
        "[project]\nskate = '{}'\n",
        skate_config::read_current_minor()
    )
}

/// `example` with the `[project]` table its `skate.toml` leaves out
/// supplied: a page shows only the tables that matter to its code, and
/// a real file always has `[project] skate`, so the example is checked
/// as that file. `whole` says the example is one `skate.toml`;
/// otherwise each `// file: …skate.toml` part of it is one. A part that
/// writes `[project]` itself (the pages about the version) is left as
/// it is. The table goes at the end, so a line the example's own first
/// line names (`# Started under …`) stays first.
fn supply_project_table(example: &str, whole: bool) -> String {
    let has_project = |part: &str| part.lines().any(|line| line.trim() == "[project]");
    if whole {
        return if has_project(example) {
            example.to_string()
        } else {
            format!("{example}\n\n{}", write_project_table())
        };
    }
    // The parts in order, each with the path its `// file:` line names.
    let mut parts: Vec<(Option<&str>, String)> = vec![(None, String::new())];
    for line in example.lines() {
        if let Some(path) = line.strip_prefix("// file: ") {
            parts.push((Some(path), format!("{line}\n")));
        } else {
            let text = &mut parts.last_mut().unwrap().1;
            text.push_str(line);
            text.push('\n');
        }
    }
    let lacking = |(path, text): &(Option<&str>, String)| {
        path.is_some_and(|path| path.ends_with("skate.toml")) && !has_project(text)
    };
    if !parts.iter().any(lacking) {
        return example.to_string();
    }
    let mut supplied = String::new();
    for part in &parts {
        supplied.push_str(&part.1);
        if lacking(part) {
            supplied.push('\n');
            supplied.push_str(&write_project_table());
        }
    }
    supplied.trim_end_matches('\n').to_string()
}

/// An example that leaves `[project]` out is checked as the file it
/// stands for, not as one naming no Skate: unsupplied, E0704's right
/// example would be refused with E0718.
#[test]
fn an_example_without_a_project_table_is_checked_with_one() {
    let page = error_index::explain("E0704").unwrap();
    let right = error_index::examples(&page).1.unwrap();
    assert!(!right.contains("[project]"), "{right}");
    assert_eq!(config_codes(right), ["E0718"]);
    assert!(config_codes(&supply_project_table(right, true)).is_empty());
    // A multi-file example gets it in each `skate.toml`, and only there.
    let supplied = supply_project_table(
        "// file: skate.toml\n[files]\nread = ['a.txt']\n// file: src/index.sk8\nexport constant x = 1;",
        false,
    );
    assert_eq!(
        supplied,
        format!(
            "// file: skate.toml\n[files]\nread = ['a.txt']\n\n{}// file: src/index.sk8\nexport constant x = 1;",
            write_project_table()
        )
    );
}

/// The diagnostic codes `skate.toml` with this text produces.
fn config_codes(example: &str) -> Vec<String> {
    let file = skate_diagnostics::Files::new().add("skate.toml", example);
    skate_config::parse(example, file)
        .1
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

/// The diagnostic codes `skate.toml` with this text produces, and then
/// `skate serve`'s check of the open files `production` needs against
/// the limit the example's first line names: ``# Started under `ulimit
/// -n 1024` ``.
fn open_file_codes(example: &str) -> Vec<String> {
    let limit: u64 = example
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("# Started under `ulimit -n "))
        .and_then(|rest| rest.split('`').next())
        .and_then(|number| number.parse().ok())
        .expect("an open-files example starts with ``# Started under `ulimit -n N` ``");
    let file = skate_diagnostics::Files::new().add("skate.toml", example);
    let (config, diagnostics) = skate_config::parse(example, file);
    let production = config.profile("production").expect("production");
    let files = skate_runtime::open_files(
        &production.server,
        &production.websockets,
        &production.event_streams,
    );
    diagnostics
        .into_iter()
        .chain(files.refusal(limit, "production"))
        .map(|diagnostic| diagnostic.code)
        .collect()
}

/// The diagnostic codes `skate.toml` with this text produces, and then
/// `skate serve` under `production`, which refuses settings it can't
/// serve under.
fn serving_codes(example: &str) -> Vec<String> {
    let file = skate_diagnostics::Files::new().add("skate.toml", example);
    let (config, diagnostics) = skate_config::parse(example, file);
    let production = config.profile("production").expect("production");
    diagnostics
        .into_iter()
        .chain(production.check_serving())
        .map(|diagnostic| diagnostic.code)
        .collect()
}

/// The diagnostic codes `skate.toml` with this text produces, and then
/// `skate serve -d` under `production`, which needs `[daemon]` files.
fn daemon_codes(example: &str) -> Vec<String> {
    let file = skate_diagnostics::Files::new().add("skate.toml", example);
    let (config, diagnostics) = skate_config::parse(example, file);
    let production = config.profile("production").expect("production");
    diagnostics
        .into_iter()
        .chain(production.daemon_refusal(
            skate_config::DaemonNeed::Background,
            "app",
            std::path::Path::new("/srv/app"),
        ))
        .map(|diagnostic| diagnostic.code)
        .collect()
}

/// The diagnostic codes a project made of this `skate.toml` and these
/// files produces when every profile's parameters are read against the
/// program: the example's `// file: skate.toml` part is the settings.
fn parameter_codes(example: &str) -> Vec<String> {
    let (toml, code) = example
        .strip_prefix("// file: skate.toml\n")
        .and_then(|rest| rest.split_once("// file: "))
        .map(|(toml, code)| (toml, format!("// file: {code}")))
        .expect("a parameters example starts with `// file: skate.toml`");
    let mut codes = config_codes(toml);
    let mut program = skate_semantics::Program::new();
    let mut files: Vec<(String, String)> = Vec::new();
    for line in code.lines() {
        if let Some(path) = line.strip_prefix("// file: ") {
            files.push((path.to_string(), String::new()));
        } else if let Some((_, text)) = files.last_mut() {
            text.push_str(line);
            text.push('\n');
        }
    }
    let settings = skate_config::parse(
        toml,
        skate_diagnostics::Files::new().add("skate.toml", toml),
    )
    .0;
    program.dependencies = settings
        .dependencies
        .iter()
        .map(|d| d.name.clone())
        .collect();
    for (path, text) in &files {
        // `// file: @acme.store/index.sk8`: a dependency's file, exporting
        // only its `index`.
        if let Some((package, local)) = path.split_once('/').filter(|(p, _)| p.starts_with('@')) {
            if program.package(package).is_none() {
                program.packages.push(skate_semantics::PackageInfo {
                    name: package.to_string(),
                    version: "1.0.0".to_string(),
                    exports: vec!["index".to_string()],
                    dependencies: Vec::new(),
                    capabilities: Vec::new(),
                });
            }
            let local = local.trim_end_matches(".sk8").replace('/', ".");
            program.add_package_file(package, &local, path, text.clone());
            continue;
        }
        let module = path
            .trim_start_matches("src/")
            .trim_end_matches(".sk8")
            .replace('/', ".");
        let id = program.add_file(&module, path, text.clone());
        if module == "index" {
            program.entrypoint = Some(id);
        }
    }
    let analysis = skate_semantics::analyze(&program);
    codes.extend(analysis.diagnostics.iter().map(|d| d.code.clone()));
    let mut files = program.files.clone();
    let file = files.add("skate.toml", toml);
    let config = skate_config::parse(toml, file).0;
    codes.extend(
        skate_semantics::parameters::check(&analysis, &config, file, |_| true)
            .into_iter()
            .map(|d| d.code),
    );
    // What the code needs, against what the project declares and allows.
    if !codes
        .iter()
        .any(|c| c.starts_with('E') && !["E0714", "E0715", "E0776"].contains(&c.as_str()))
    {
        codes.extend(
            skate_semantics::capabilities::check(&program, &analysis, &config)
                .into_iter()
                .map(|d| d.code),
        );
    }
    codes.extend(
        skate_semantics::destinations::check(&analysis, &config, file, toml)
            .into_iter()
            .map(|d| d.code),
    );
    codes.extend(
        skate_semantics::file_grants::check(&analysis, &config, file, toml)
            .into_iter()
            .map(|d| d.code),
    );
    codes.extend(
        skate_semantics::commands::check(&analysis, &config, file, toml)
            .into_iter()
            .map(|d| d.code),
    );
    codes
}

/// The diagnostic codes a project made of this `skate.toml` and these
/// files produces when its declared scripts are read against the code,
/// as `skate check` reads them: the example's `// file: skate.toml` part
/// is the settings, and a script's `entrypoint` names one of the files
/// from `src/`.
fn script_codes(example: &str) -> Vec<String> {
    let (toml, code) = example
        .strip_prefix("// file: skate.toml\n")
        .and_then(|rest| rest.split_once("// file: "))
        .map(|(toml, code)| (toml, format!("// file: {code}")))
        .expect("a scripts example starts with `// file: skate.toml`");
    let mut codes = config_codes(toml);
    let mut files = skate_diagnostics::Files::new();
    let config_file = files.add("skate.toml", toml);
    let config = skate_config::parse(toml, config_file).0;
    let mut program = skate_semantics::Program::new();
    let mut texts: Vec<(String, String)> = Vec::new();
    for line in code.lines() {
        if let Some(path) = line.strip_prefix("// file: ") {
            texts.push((path.to_string(), String::new()));
        } else if let Some((_, text)) = texts.last_mut() {
            text.push_str(line);
            text.push('\n');
        }
    }
    for (path, text) in &texts {
        let module = path
            .trim_start_matches("src/")
            .trim_end_matches(".sk8")
            .replace('/', ".");
        let id = program.add_file(&module, path, text.clone());
        for script in &config.scripts {
            if format!("src/{}", script.entrypoint) == *path {
                program.scripts.push((script.name.clone(), id));
            }
        }
    }
    let analysis = skate_semantics::analyze(&program);
    codes.extend(analysis.diagnostics.iter().map(|d| d.code.clone()));
    codes.extend(
        skate_semantics::scripts::check_declared(&program, &analysis, &config, config_file)
            .into_iter()
            .map(|d| d.code),
    );
    codes
}

/// The diagnostic codes a shell example produces, for `skate init`'s
/// codes: run in a new, empty directory, its `mkdir`, `touch`, `mv` and
/// `echo "…" >` (or `>>`) lines make what's there, and its `skate init`
/// line is checked against it, as `skate init` checks before it writes
/// anything.
fn init_codes(example: &str) -> Vec<String> {
    let root = tempfile::tempdir().unwrap();
    let at = |path: &str| root.path().join(path);
    let mut codes = Vec::new();
    for line in example.lines() {
        if let Some(rest) = line.strip_prefix("echo \"") {
            let (text, append, path) = match rest.split_once("\" >> ") {
                Some((text, path)) => (text, true, path),
                None => {
                    let (text, path) = rest
                        .split_once("\" > ")
                        .unwrap_or_else(|| panic!("an `echo` writes to a file: {line}"));
                    (text, false, path)
                }
            };
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(append)
                .truncate(!append)
                .open(at(path))
                .unwrap();
            std::io::Write::write_all(&mut file, format!("{text}\n").as_bytes()).unwrap();
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["mkdir", "-p", path] | ["mkdir", path] => std::fs::create_dir_all(at(path)).unwrap(),
            ["touch", path] => std::fs::write(at(path), "").unwrap(),
            ["mv", from, to] => std::fs::rename(at(from), at(to)).unwrap(),
            ["skate", "init", directory, flags @ ..] => {
                let kind = match flags {
                    [] => skate_init::Kind::Web,
                    ["--kind", "library", "--name", name] => {
                        skate_init::Kind::Library(name.to_string())
                    }
                    _ => panic!("an example's flags are `--kind library --name …`: {line}"),
                };
                let request = skate_init::Request {
                    directory: Path::new(directory),
                    kind: &kind,
                    cwd: root.path(),
                };
                codes.extend(skate_init::plan(request).err().map(|d| d.code));
            }
            _ => panic!("an example runs `mkdir`, `touch`, `mv`, `echo` and `skate init`: {line}"),
        }
    }
    codes
}

/// The diagnostic codes a program gives when it's compiled from a `.sk8r`
/// that another patch of this Skate built.
fn built_codes(example: &str) -> Vec<String> {
    use skate_program::bundle::{Bundle, BundledFile, Contents};
    let minor = skate_config::read_current_minor();
    let bundle = Bundle {
        built_by: format!("{minor}.999"),
        contents: Contents {
            config: skate_program::CompiledConfig::new(format!("[project]\nskate = '{minor}'\n")),
            dependencies: Vec::new(),
            packages: Vec::new(),
            files: vec![BundledFile {
                package: None,
                module: "index".to_string(),
                name: "src/index.sk8".to_string(),
                text: format!("{example}\n"),
            }],
            entrypoint: Some(0),
            scripts: Vec::new(),
            embedded: Vec::new(),
            messages: Vec::new(),
        },
    };
    match bundle.compile() {
        Ok(_) => Vec::new(),
        Err(skate_program::LoadError::Diagnostics { diagnostics, .. }) => {
            diagnostics.into_iter().map(|d| d.code).collect()
        }
        Err(error) => panic!("{error}"),
    }
}

/// Each entry is independent -- its own `Program`, its own analysis --
/// so they are checked in parallel. Serially this was the slowest test
/// in the workspace by a factor of two, because every one of the 248
/// entries analyses the whole standard library.
#[test]
fn wrong_examples_produce_their_code_and_right_examples_nothing() {
    ERROR_INDEX.par_iter().for_each(|(code, _)| {
        // As `skate explain` shows it, the running version filled in.
        let explanation = error_index::explain(code).unwrap();
        let (wrong, right) = error_index::examples(&explanation);
        let wrong = wrong.unwrap_or_else(|| panic!("{code} has no wrong example"));
        let right = right.unwrap_or_else(|| panic!("{code} has no right example"));
        // Syntax codes (E00xx, E01xx) only need the parser; their examples
        // needn't declare every name they use.
        // E0024 is the checker's, though numbered with the parser's: it
        // needs to know whether the file exports `main`.
        let semantic = (!code.starts_with("E00") && !code.starts_with("E01")) || *code == "E0024";
        // `skate.toml`'s codes have TOML examples: E0700 to E0707, E0712,
        // E0713, E0717, E0718, E0722 to E0724 and E0768. The rest of E07xx is
        // the project's own, such as the shape of its `app` and the
        // parameters it reads, and those examples are Skate.
        let config = matches!(&code[..4], "E070")
            || matches!(
                &code[..],
                "E0712" | "E0713" | "E0717" | "E0718" | "E0723" | "E0724" | "E0768"
            );
        // Refused by `skate serve -d` from the settings alone.
        let daemon = *code == "E0722";
        // Refused by `skate serve` from the settings and the process's
        // limit on open files.
        let open_files = *code == "E0735";
        // Refused by `skate serve` from the profile's settings alone.
        let serving = matches!(&code[..], "E0779" | "E0780");
        // A profile's parameters read against the program: both files.
        let parameters = matches!(
            &code[..],
            "E0708" | "E0709" | "E0711" | "E0714" | "E0715" | "E0716" | "E0719" | "E0769" | "E0776"
        );
        // A path dependency's, from the library's folder beside the
        // project.
        let paths = matches!(&code[..], "E0773" | "E0774" | "E0775");
        // Found only when the server loads the program, from what its
        // constants hold.
        let loaded = *code == "E0720";
        // Found by `skate serve` and `skate build`, which serve the
        // entrypoint's `app`.
        let served = *code == "E0727";
        // Found as a `.sk8r` from another patch of Skate is compiled.
        let built = *code == "E0786";
        // Found as the program loads, by a check of the standard
        // library's that can only run then: `finish`'s, and `addFiles`'
        // of the files it's given.
        let refused = matches!(&code[..], "E0692" | "E0782");
        // A declared script, against its file.
        let scripts = matches!(&code[..], "E0737" | "E0738" | "E0783");
        // `skate init`'s, from what's on disk and what was typed.
        let init = matches!(&code[..], "E0730" | "E0731" | "E0733" | "E0734" | "E0777");
        // A message file's own, from its text alone.
        let message_file = matches!(&code[..], "E0740" | "E0741" | "E0742" | "E0743" | "E0744");
        // `skate doc`'s, from a standard-library file's doc comments.
        let doc = matches!(&code[..], "E0770" | "E0771");
        let codes_for = |example: &str, semantic: bool| {
            if doc {
                doc_codes(example)
            } else if paths {
                path_codes(example)
            } else if message_file {
                message_file_codes(example)
            } else if init {
                init_codes(example)
            } else if scripts {
                script_codes(example)
            } else if built {
                built_codes(example)
            } else if served {
                served_codes(example)
            } else if refused {
                refused_codes(example)
            } else if loaded {
                load_codes(example)
            } else if daemon {
                daemon_codes(example)
            } else if open_files {
                open_file_codes(example)
            } else if serving {
                serving_codes(example)
            } else if parameters {
                parameter_codes(example)
            } else if config {
                config_codes(example)
            } else if code.starts_with('F') {
                // The format stage's codes: the layout, as `skate check`
                // reports it.
                // A file ends with a line break; the example as extracted
                // doesn't.
                let text = format!("{}\n", example.trim_end());
                let file = skate_diagnostics::Files::new().add("index.sk8", text.as_str());
                skate_format::unformatted(file, "index.sk8", &text)
                    .into_iter()
                    .map(|d| d.code)
                    .collect()
            } else {
                codes_for(
                    example,
                    semantic,
                    code.starts_with('L') || code.starts_with("N00"),
                )
            }
        };
        // Each `skate.toml` with the `[project]` table its page leaves out.
        // `config` covers E0708 and E0709 too, whose examples are files.
        let whole = |example: &str| {
            (config || daemon || open_files || serving) && !example.starts_with("// file: ")
        };
        let wrong = &supply_project_table(wrong, whole(wrong));
        let right = &supply_project_table(right, whole(right));
        let wrong_codes = codes_for(wrong, semantic);
        assert!(
            wrong_codes.iter().any(|c| c == code),
            "{code}'s wrong example should produce {code}, got {wrong_codes:?}:\n{wrong}"
        );
        let right_codes = codes_for(right, semantic);
        assert!(
            right_codes.is_empty(),
            "{code}'s right example should produce nothing, got {right_codes:?}:\n{right}"
        );
    });
}

/// E0693 lists the extensions `addFile` knows, for a reader; the table
/// `addFile` reads is `skate_route::content_type::CONTENT_TYPES`. The two
/// can't drift apart.
#[test]
fn e0693_lists_the_content_types_add_file_knows() {
    let entry = error_index::explain("E0693").unwrap();
    let listed: Vec<(String, String)> = entry
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            match cells.as_slice() {
                ["", extension, content_type, ""] if extension.starts_with('`') => Some((
                    extension.trim_matches('`').to_string(),
                    content_type.trim_matches('`').to_string(),
                )),
                _ => None,
            }
        })
        .collect();
    let known: Vec<(String, String)> = skate_route::content_type::CONTENT_TYPES
        .iter()
        .map(|(e, t)| (e.to_string(), t.to_string()))
        .collect();
    assert_eq!(listed, known);
}

fn explain(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_skate-explain"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn explains_a_code() {
    let output = explain(&["e101"]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.starts_with("# E0101: missing `;`"), "{text}");
}

#[test]
fn config_prints_every_setting() {
    let output = explain(&["config"]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text, skate_config::example());
    assert!(text.contains("[profiles.production.server]"), "{text}");
}

#[test]
fn unknown_codes_suggest_close_ones() {
    let output = explain(&["E0109"]);
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(text.contains("isn't a documented"), "{text}");
    assert!(text.contains("E0100"), "{text}");
}

#[test]
fn lists_every_code() {
    let output = explain(&["--list"]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text.lines().count(), ERROR_INDEX.len());
}

#[test]
fn json_output() {
    let output = explain(&["--format=json", "E0101"]);
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["code"], "E0101");
    assert_eq!(json["title"], "missing `;` at the end of a statement");
}

/// A package's code is the package's to explain: `skate explain` says
/// whose it is and where it's documented, keeping the code as written
/// (not upper-cased into `@ACME.TABLE/DUPLICATEROUTE`), and succeeds.
// describes: "@skate.diagnostics.sk8"
#[test]
fn a_package_s_code_is_said_to_be_the_package_s() {
    let output = explain(&["@acme.table/duplicateRoute"]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        text,
        "`@acme.table/duplicateRoute` is a code of the package `@acme.table`, not Skate's: one of the package's checks refused the program with it. The package explains it in its own documentation, in the doc comment of the function that raises `duplicateRoute`. Its message and help say what's wrong and what to do.\n"
    );
    let output = explain(&["--format=json", "@acme.table/duplicateRoute"]);
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["code"], "@acme.table/duplicateRoute");
    assert_eq!(json["title"], "a code of the package `@acme.table`");
}

/// The app's own code is the app's: `skate explain` says so, and where
/// to look.
// describes: "@skate.diagnostics.sk8"
#[test]
fn the_app_s_own_code_is_said_to_be_the_app_s() {
    let output = explain(&["app/unknownRole"]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        text,
        "`app/unknownRole` is a code of the app's own, not Skate's: a check in the app's source refused the program with it, calling `refuse` from `@skate.diagnostics`. Its message and help say what's wrong and what to do; search the app's source for `unknownRole` to read the check.\n"
    );
}

/// A code with a `/` that isn't a library's is refused with the three
/// forms a code takes, not offered an error index code like it.
#[test]
fn a_malformed_library_code_is_refused_with_the_forms_codes_take() {
    for code in ["acme/duplicateRoute", "@acme.table/duplicate route", "app/"] {
        let output = explain(&[code]);
        assert_eq!(output.status.code(), Some(1), "{code}");
        let text = String::from_utf8(output.stderr).unwrap();
        assert!(
            text.starts_with(&format!(
                "error: `{code}` isn't a diagnostic code: Skate's are"
            )),
            "{text}"
        );
        assert!(!text.contains("Did you mean"), "{text}");
    }
}
