//! The set of files analysed together: a project's source files plus the
//! standard library's declarations.

use std::path::{Path, PathBuf};

use skate_diagnostics::{FileId, Files};

include!(concat!(env!("OUT_DIR"), "/std_files.rs"));

/// One file in the program.
#[derive(Debug, Clone)]
pub struct FileInfo {
    pub id: FileId,
    /// The dotted path other files import it by: `lib.users`, `@skate.http`.
    pub module: String,
    pub is_std: bool,
    /// A `*.test.sk8` file: may contain top-level calls; can't be imported.
    pub is_test: bool,
}

/// The files analysed together.
#[derive(Debug, Clone)]
pub struct Program {
    pub files: Files,
    pub infos: Vec<FileInfo>,
    /// The entrypoint's file, when the project has one.
    pub entrypoint: Option<FileId>,
}

impl Default for Program {
    fn default() -> Self {
        Program::new()
    }
}

impl Program {
    /// A program containing only the standard library.
    pub fn new() -> Self {
        let mut program = Program {
            files: Files::new(),
            infos: Vec::new(),
            entrypoint: None,
        };
        for (module, text) in STD_FILES {
            let display = format!("<{module}>");
            let id = program.files.add(display, *text);
            program.infos.push(FileInfo {
                id,
                module: module.to_string(),
                is_std: true,
                is_test: false,
            });
        }
        program
    }

    /// Adds a source file. `module` is its dotted import path; `display`
    /// is the name used in messages (normally the path on disk).
    pub fn add_file(&mut self, module: &str, display: &str, text: String) -> FileId {
        let id = self.files.add(display, text);
        self.infos.push(FileInfo {
            id,
            module: module.to_string(),
            is_std: false,
            is_test: display.ends_with(".test.sk8"),
        });
        id
    }

    pub fn info(&self, id: FileId) -> &FileInfo {
        self.infos
            .iter()
            .find(|info| info.id == id)
            .expect("file is in the program")
    }

    /// The same program without its test files: what a server runs and
    /// `skate build` ships. Nothing can import a test file, so nothing
    /// else depends on one.
    pub fn without_tests(&self) -> Program {
        let mut program = Program::new();
        for info in &self.infos {
            if info.is_std || info.is_test {
                continue;
            }
            let file = self.files.get(info.id);
            let id = program.add_file(&info.module, &file.name, file.text.clone());
            if self.entrypoint == Some(info.id) {
                program.entrypoint = Some(id);
            }
        }
        program
    }

    /// Whether the program has a test file.
    pub fn has_tests(&self) -> bool {
        self.infos.iter().any(|info| info.is_test)
    }

    /// Loads every `.sk8` file under a project's source root.
    pub fn load(project: &Project) -> Result<Program, String> {
        Program::load_with_overlays(project, &std::collections::HashMap::new())
    }

    /// Like [`Program::load`], but files in `overlays` (keyed by
    /// canonical path) use the given text instead of what's on disk: an
    /// editor's unsaved buffers.
    pub fn load_with_overlays(
        project: &Project,
        overlays: &std::collections::HashMap<PathBuf, String>,
    ) -> Result<Program, String> {
        let mut program = Program::new();
        let mut paths = Vec::new();
        collect(&project.source_root, &mut paths)?;
        paths.sort();
        for path in paths {
            let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
            let text = match overlays.get(&canonical) {
                Some(text) => text.clone(),
                None => std::fs::read_to_string(&path)
                    .map_err(|error| format!("couldn't read {}: {error}", path.display()))?,
            };
            let module = module_path(&project.source_root, &path);
            let display = path.strip_prefix(&project.root).unwrap_or(&path);
            let id = program.add_file(&module, &display.display().to_string(), text);
            if path == project.entrypoint {
                program.entrypoint = Some(id);
            }
        }
        Ok(program)
    }
}

fn collect(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|error| format!("couldn't read {}: {error}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if !entry.file_name().to_string_lossy().starts_with('.') {
                collect(&path, found)?;
            }
        } else if path.extension().is_some_and(|extension| extension == "sk8") {
            found.push(path);
        }
    }
    Ok(())
}

/// `src/lib/users.sk8` under `src` is `lib.users`.
fn module_path(source_root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(source_root).unwrap_or(path);
    let text = relative.to_string_lossy();
    let text = text.strip_suffix(".sk8").unwrap_or(&text);
    text.replace(['/', '\\'], ".")
}

/// A Skate project: a directory with a `skate.toml`.
#[derive(Debug, Clone)]
pub struct Project {
    /// The directory holding `skate.toml`.
    pub root: PathBuf,
    /// Where imports resolve from (default `src/`).
    pub source_root: PathBuf,
    /// The file the server starts from (default `index.sk8` in the source
    /// root).
    pub entrypoint: PathBuf,
}

impl Project {
    /// Finds the project containing `start` by looking for `skate.toml` in
    /// it and its parents. `Ok(None)` when there's none.
    pub fn discover(start: &Path) -> Result<Option<Project>, String> {
        let start = start
            .canonicalize()
            .map_err(|error| format!("couldn't read {}: {error}", start.display()))?;
        let mut dir = if start.is_dir() {
            Some(start.as_path())
        } else {
            start.parent()
        };
        while let Some(current) = dir {
            let config = current.join("skate.toml");
            if config.is_file() {
                return Project::from_config(&config).map(Some);
            }
            dir = current.parent();
        }
        Ok(None)
    }

    /// Reads a `skate.toml` for where the code is (`[project] source` and
    /// `entrypoint`). Mistakes in the file are `skate_config::read`'s to
    /// report; a setting with one keeps its default here.
    pub fn from_config(config: &Path) -> Result<Project, String> {
        let settings = skate_config::read(config)?.config.project;
        let root = config
            .parent()
            .expect("config has a directory")
            .to_path_buf();
        let source_root = root.join(&settings.source);
        let entrypoint = source_root.join(&settings.entrypoint);
        Ok(Project {
            root,
            source_root,
            entrypoint,
        })
    }
}
