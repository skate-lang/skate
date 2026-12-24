//! Validate: is this valid Skate? Syntax, names and types (from
//! `skate-syntax` and `skate-semantics`), and the project's settings
//! (`skate-config`). Its errors are always reported: there is no
//! `--no-validate`, and lint needs what it produces.

use std::collections::BTreeMap;
use std::path::PathBuf;

use skate_diagnostics::{Diagnostic, FileId, Files, Level};
use skate_semantics::{Analysis, Program};

use crate::sources::{Found, Sources};

pub struct Validated {
    pub files: Files,
    /// Each requested file's id in `files`.
    pub ids: BTreeMap<PathBuf, FileId>,
    /// Problems in the requested files.
    pub diagnostics: Vec<Diagnostic>,
    /// The whole program and its analysis, inside a project.
    pub program: Option<(Program, Analysis)>,
    /// Whether the whole program has no errors, which lints need.
    pub valid: bool,
    /// The project's `skate.toml` in `files`, for fixes to reach it.
    pub config: Option<FileId>,
    /// Why only the project's settings were checked, when they were:
    /// this Skate can't run it, or a path dependency can't be read.
    pub refused: Option<&'static str>,
}

pub fn run(sources: &Sources) -> Result<Validated, String> {
    match sources.project()? {
        Found::Project(project) => in_project(sources, &project),
        Found::Refused => Ok(refused(sources)),
        Found::Unreadable {
            files,
            config,
            diagnostics,
        } => Ok(Validated {
            files,
            ids: BTreeMap::new(),
            diagnostics,
            program: None,
            valid: false,
            config: Some(config),
            refused: Some("a path dependency can't be read"),
        }),
        Found::None => Ok(syntax_only(sources)),
    }
}

/// A project this Skate can't run: its settings say so, and the code
/// isn't read, since it may use what this Skate doesn't understand.
fn refused(sources: &Sources) -> Validated {
    let mut files = Files::new();
    let config = sources
        .config
        .as_ref()
        .expect("refused only with a skate.toml");
    let file = files.add(skate_config::FILE_NAME, config.text.clone());
    let (_, diagnostics) = skate_config::parse(&config.text, file);
    Validated {
        files,
        ids: BTreeMap::new(),
        diagnostics,
        program: None,
        valid: false,
        config: Some(file),
        refused: Some("this Skate can't run the project"),
    }
}

/// Analyses the whole project, reporting problems in the requested files.
fn in_project(sources: &Sources, project: &skate_semantics::Project) -> Result<Validated, String> {
    let program = Program::load_with_overlays(project, &sources.overlays())?;
    let analysis = skate_semantics::analyze(&program);
    let mut ids = BTreeMap::new();
    let mut diagnostics = Vec::new();
    let mut syntax_errors = false;
    for info in program.infos.iter().filter(|info| !info.is_std) {
        let parse = skate_syntax::parse(&program.files.get(info.id).text);
        syntax_errors |= !parse.errors().is_empty();
        let path = project.root.join(&program.files.get(info.id).name);
        let path = path.canonicalize().unwrap_or(path);
        if sources.texts.contains_key(&path) {
            ids.insert(path, info.id);
            diagnostics.extend(parse.to_diagnostics(info.id));
        }
    }
    // A message file's problems are reported with the files that
    // read it.
    let message_files: Vec<FileId> = ids
        .values()
        .flat_map(|id| program.message_files_read_by(*id))
        .collect();
    let wanted = |d: &Diagnostic| {
        d.primary_span().is_some_and(|span| {
            ids.values().any(|id| *id == span.file) || message_files.contains(&span.file)
        })
    };
    diagnostics.extend(analysis.diagnostics.iter().filter(|d| wanted(d)).cloned());
    // A library read in place through a path dependency is edited beside
    // this project, and its errors stop this one from running, so they're
    // reported here as well as by its own `skate check`.
    let local: Vec<FileId> = program
        .infos
        .iter()
        .filter(|info| {
            info.package.as_ref().is_some_and(|name| {
                project
                    .packages
                    .iter()
                    .any(|p| &p.info.name == name && p.path.is_some())
            })
        })
        .map(|info| info.id)
        .collect();
    diagnostics.extend(
        analysis
            .diagnostics
            .iter()
            .filter(|d| {
                d.level == Level::Error
                    && !wanted(d)
                    && d.primary_span()
                        .is_some_and(|span| local.contains(&span.file))
            })
            .cloned(),
    );
    diagnostics.extend(standard_library_errors(&program, &analysis.diagnostics));
    let valid = !syntax_errors && !analysis.diagnostics.iter().any(|d| d.level == Level::Error);
    // The ```sk8 examples in the requested files' doc comments, once the
    // code they're checked against has no errors of its own.
    if valid {
        let requested: Vec<FileId> = ids.values().copied().collect();
        diagnostics.extend(skate_semantics::examples::check(
            &program, &analysis, &requested,
        ));
    }
    // The project's settings are checked with its code.
    let mut files = program.files.clone();
    let mut config = None;
    if let Some(text) = sources.config.as_ref().map(|c| c.text.clone()) {
        let file = files.add(skate_config::FILE_NAME, text.clone());
        config = Some(file);
        let (settings, problems) = skate_config::parse(&text, file);
        diagnostics.extend(problems);
        // What `skate.toml` says of the folders beside it, as it stands
        // on disk.
        diagnostics.extend(skate_config::check_source_folder(
            &project.root,
            &settings.project,
        ));
        // Every profile's parameters, against the types the code reads
        // them into.
        diagnostics.extend(skate_semantics::parameters::check(
            &analysis,
            &settings,
            file,
            skate_std::is_wire_timestamp,
        ));
        // What the project's code and its packages can do, against what
        // it declares and what it allows.
        if valid {
            diagnostics.extend(skate_semantics::capabilities::check(
                &program, &analysis, &settings,
            ));
        }
        // Every client written with its destination, against the list.
        diagnostics.extend(skate_semantics::destinations::check(
            &analysis, &settings, file, &text,
        ));
        // Every program written in a `Command`, against `[commands]`.
        diagnostics.extend(skate_semantics::commands::check(
            &analysis, &settings, file, &text,
        ));
        // Every database written with its file, against `[files]`.
        diagnostics.extend(skate_semantics::file_grants::check(
            &analysis, &settings, file, &text,
        ));
        // Every script `[scripts]` declares, against its file.
        diagnostics.extend(skate_semantics::scripts::check_declared(
            &program, &analysis, &settings, file,
        ));
    }
    Ok(Validated {
        files,
        ids,
        diagnostics,
        program: Some((program, analysis)),
        valid,
        config,
        refused: None,
    })
}

/// Files outside any project: syntax only, since names need a project.
fn syntax_only(sources: &Sources) -> Validated {
    let mut files = Files::new();
    let mut ids = BTreeMap::new();
    let mut diagnostics = Vec::new();
    for (path, text) in &sources.texts {
        let parse = skate_syntax::parse(text);
        let file = files.add(shown(path), text.clone());
        diagnostics.extend(parse.to_diagnostics(file));
        ids.insert(path.clone(), file);
    }
    Validated {
        files,
        ids,
        diagnostics,
        program: None,
        valid: false,
        config: None,
        refused: None,
    }
}

/// Errors in the standard library's own files, which no requested file
/// holds but which make the program invalid all the same: without them
/// a run would say "no problems found" and then skip the lints, or the
/// server would refuse what `skate check` passed.
fn standard_library_errors(program: &Program, found: &[Diagnostic]) -> Vec<Diagnostic> {
    found
        .iter()
        .filter(|d| d.level == Level::Error)
        .filter(|d| {
            d.primary_span().is_some_and(|span| {
                program
                    .infos
                    .iter()
                    .any(|info| info.id == span.file && info.is_std)
            })
        })
        .map(|d| {
            d.clone().note(
                "This is in Skate's standard library, not in your code: it's a bug in Skate. Please report it, with this message.",
            )
        })
        .collect()
}

/// A path as messages show it: relative to where the command runs, when
/// it's under there.
fn shown(path: &std::path::Path) -> String {
    std::env::current_dir()
        .ok()
        .and_then(|dir| dir.canonicalize().ok())
        .and_then(|dir| path.strip_prefix(dir).ok().map(|p| p.display().to_string()))
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mistake in a standard-library file is reported as Skate's own,
    /// and only that one: a user's error is reported where it is already.
    /// The standard library is built into the binary, so no project on
    /// disk can carry a broken one; the program is put together here.
    #[test]
    fn reports_errors_in_the_standard_library_as_skates() {
        let mut program = Program::new();
        let broken = program.add_file(
            "@skate.broken",
            "<@skate.broken>",
            "export constant count = (): integer => 'one';\n".to_string(),
        );
        program
            .infos
            .iter_mut()
            .find(|info| info.id == broken)
            .expect("the file was added")
            .is_std = true;
        let user = program.add_file(
            "index",
            "src/index.sk8",
            "constant two: integer = 'two';\n".to_string(),
        );
        let analysis = skate_semantics::analyze(&program);
        assert!(
            analysis
                .diagnostics
                .iter()
                .any(|d| d.level == Level::Error && d.primary_span().map(|s| s.file) == Some(user)),
            "the user's own error is there, to be left out"
        );
        let reported = standard_library_errors(&program, &analysis.diagnostics);
        assert_eq!(reported.len(), 1, "{reported:#?}");
        let only = &reported[0];
        assert_eq!(only.primary_span().map(|s| s.file), Some(broken));
        assert!(
            only.notes
                .iter()
                .any(|note| note.contains("a bug in Skate")),
            "{:?}",
            only.notes
        );
    }
}
