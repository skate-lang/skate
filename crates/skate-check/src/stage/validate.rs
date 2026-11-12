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
    /// Whether this Skate refused the project, so only its settings were
    /// checked.
    pub refused: bool,
}

pub fn run(sources: &Sources) -> Result<Validated, String> {
    match sources.project()? {
        Found::Project(project) => in_project(sources, &project),
        Found::Refused => Ok(refused(sources)),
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
        refused: true,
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
    let wanted = |d: &Diagnostic| {
        d.primary_span()
            .is_some_and(|span| ids.values().any(|id| *id == span.file))
    };
    diagnostics.extend(analysis.diagnostics.iter().filter(|d| wanted(d)).cloned());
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
    }
    Ok(Validated {
        files,
        ids,
        diagnostics,
        program: Some((program, analysis)),
        valid,
        config,
        refused: false,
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
        refused: false,
    }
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
