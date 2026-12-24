//! Path dependencies: libraries read in place from a folder beside the
//! project, never through the package cache. Each is a library project
//! of its own, whose name and Skate version have to match what its
//! dependent says; what's wrong is a diagnostic on the dependent's line.

use std::path::{Path, PathBuf};

use skate_config::{Config, Dependency, normalize_path};
use skate_diagnostics::{Diagnostic, Files, Level, Span};

/// A library read through a path dependency.
#[derive(Debug, Clone)]
pub struct PathLibrary {
    /// Its `[package] name`, which its dependent's key equals.
    pub name: String,
    /// Its folder relative to the project's, tidied
    /// ([`normalize_path`]): what the lock records, and how its files are
    /// named in messages.
    pub path: String,
    /// Its folder on this machine.
    pub root: PathBuf,
    pub config: Config,
}

/// Every library `config`'s path dependencies reach, theirs included,
/// read from the folders under `root`, the project's own. `config` was
/// read from a file in `files`; each library's `skate.toml` is added to
/// `files` too, so a diagnostic can show both. A library with a problem
/// is left out, and the problem returned.
pub fn read_path_libraries(
    root: &Path,
    config: &Config,
    files: &mut Files,
) -> (Vec<PathLibrary>, Vec<Diagnostic>) {
    let mut found: Vec<PathLibrary> = Vec::new();
    let mut diagnostics = Vec::new();
    // Each dependent still to read: its folder relative to the
    // project's, and its settings.
    let mut pending: Vec<(String, Config)> = vec![(".".to_string(), config.clone())];
    while let Some((base, dependent)) = pending.pop() {
        for dependency in &dependent.dependencies {
            let Some(path) = dependency.path() else {
                continue;
            };
            let relative = normalize_path(&base, path);
            if found
                .iter()
                .any(|l| l.name == dependency.name && l.path == relative)
            {
                continue;
            }
            match read_one(root, &relative, dependency, &dependent, files) {
                Ok(library) => {
                    pending.push((relative, library.config.clone()));
                    found.push(library);
                }
                Err(mut problems) => diagnostics.append(&mut problems),
            }
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name).then(a.path.cmp(&b.path)));
    (found, diagnostics)
}

/// [`read_path_libraries`] for a project's `skate.toml` given as text,
/// with every problem written out as `skate check` would show it: for a
/// command that reports one message.
pub fn read_path_libraries_text(root: &Path, text: &str) -> Result<Vec<PathLibrary>, String> {
    let mut files = Files::new();
    let file = files.add(skate_config::FILE_NAME, text.to_string());
    let (config, _) = skate_config::parse(text, file);
    let (libraries, diagnostics) = read_path_libraries(root, &config, &mut files);
    if diagnostics.iter().any(|d| d.level == Level::Error) {
        return Err(format!(
            "a path dependency can't be read:\n{}",
            skate_diagnostics::render_human(&diagnostics, &files, false).trim_end()
        ));
    }
    Ok(libraries)
}

fn read_one(
    root: &Path,
    relative: &str,
    dependency: &Dependency,
    dependent: &Config,
    files: &mut Files,
) -> Result<PathLibrary, Vec<Diagnostic>> {
    let folder = root.join(relative);
    let manifest = folder.join(skate_config::FILE_NAME);
    let shown = normalize_path(relative, skate_config::FILE_NAME);
    let name = &dependency.name;
    let text = match std::fs::read_to_string(&manifest) {
        Ok(text) => text,
        Err(_) => {
            let what = if folder.is_dir() {
                format!("`{relative}` holds no skate.toml, so it isn't a library project")
            } else {
                format!("there's no folder `{relative}` for `{name}`")
            };
            return Err(vec![
                Diagnostic::error("E0775", what)
                    .primary(dependency.source_span, "the library's folder")
                    .note("A path dependency is a library project: a folder whose `skate.toml` has a `[package]` section. Its `path` starts from the folder that holds this `skate.toml`.")
                    .help(format!(
                        "correct `path` to the library's folder, or make `{relative}` a library: a `skate.toml` there with `[package]`, `name = '{name}'`, `version = '0.0.0'`, and `exports = ['index']`"
                    )),
            ]);
        }
    };
    let file = files.add(&shown, text.clone());
    let (config, problems) = skate_config::parse(&text, file);
    let wanted = dependent.project.skate;
    let skate_differs = config.project.skate_at.is_none() || config.project.skate != wanted;
    let mut errors: Vec<Diagnostic> = problems
        .into_iter()
        .filter(|d| d.level == Level::Error)
        // Its Skate version is checked against the dependent's below.
        .filter(|d| !(skate_differs && (d.code == "E0717" || d.code == "E0718")))
        .collect();
    if !errors.is_empty() {
        return Err(errors);
    }
    if skate_differs {
        let theirs = match config.project.skate_at {
            Some(_) => format!("Skate {}", config.project.skate),
            None => "no Skate version".to_string(),
        };
        let mut diagnostic = Diagnostic::error(
            "E0774",
            format!("`{name}` is written for {theirs}, and this project for Skate {wanted}"),
        )
        .primary(dependency.span, "a path dependency")
        .note("A library read from its folder is compiled as part of this project, so both have to name the same Skate.");
        if let Some(at) = dependent.project.skate_at {
            diagnostic = diagnostic.secondary(at, format!("this project: Skate {wanted}"));
        }
        let at = config.project.skate_at.unwrap_or(Span {
            file,
            start: 0,
            end: 0,
        });
        errors.push(
            diagnostic
                .secondary(at, format!("`{name}`: {theirs}"))
                .help(format!(
                    "write the same version in both: `skate = '{wanted}'` under `[project]` in `{shown}`"
                )),
        );
        return Err(errors);
    }
    let Some(package) = &config.package else {
        return Err(vec![
            Diagnostic::error(
                "E0775",
                format!("`{relative}` is an app, not a library: its skate.toml has no `[package]`"),
            )
            .primary(dependency.source_span, "the library's folder")
            .note("A path dependency is a library project: its `[package]` gives the library's name, and the files that other projects may import.")
            .help(format!(
                "add `[package]` to `{shown}`, with `name = '{name}'`, `version = '0.0.0'`, and `exports = ['index']`"
            )),
        ]);
    };
    if &package.name != name {
        return Err(vec![
            Diagnostic::error(
                "E0773",
                format!(
                    "the library in `{relative}` is `{}`, not `{name}`",
                    package.name
                ),
            )
            .primary(dependency.span, "the name this project imports it by")
            .secondary(package.name_at, "the library's own name")
            .note("A library has one name, its `[package] name`. Every import of the library, and every `[dependencies]` key for it, must use that name.")
            .help(format!(
                "copy the library's name: `'{}' = {{ path = '{}'{} }}`",
                package.name,
                dependency.path().unwrap_or(relative),
                if dependency.allow.is_empty() {
                    String::new()
                } else {
                    format!(
                        ", allow = [{}]",
                        dependency
                            .allow
                            .iter()
                            .map(|a| format!("'{a}'"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            )),
        ]);
    }
    Ok(PathLibrary {
        name: name.clone(),
        path: relative.to_string(),
        root: folder,
        config,
    })
}
