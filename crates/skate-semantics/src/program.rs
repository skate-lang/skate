//! The set of files analysed together: a project's source files plus the
//! standard library's declarations.

use std::path::{Path, PathBuf};

use skate_diagnostics::{FileId, Files};

include!(concat!(env!("OUT_DIR"), "/std_files.rs"));

/// Where the standard-library file imported as `module` is under
/// `packages/skate/`, without its `.sk8`: `http` for `@skate.http`,
/// `http/status` for `@skate.http.status`. `None` for a name that isn't
/// under `@skate`.
pub fn locate_std_file(module: &str) -> Option<String> {
    module
        .strip_prefix("@skate.")
        .map(|path| path.replace('.', "/"))
}

/// One file in the program.
#[derive(Debug, Clone)]
pub struct FileInfo {
    pub id: FileId,
    /// The dotted path other files import it by: `lib.users`, `@skate.http`.
    pub module: String,
    pub is_std: bool,
    /// A `*.test.sk8` file: may contain top-level calls; can't be imported.
    pub is_test: bool,
    /// The dependency it belongs to (`@acme.billing`), or `None` for the
    /// project's own files and the standard library's. A package file's
    /// `module` is qualified by it: `@acme.billing.lib.money`.
    pub package: Option<String>,
}

/// A dependency in the program: a library's identity and what it may
/// import and export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageInfo {
    /// `@acme.billing`.
    pub name: String,
    pub version: String,
    /// The files dependents may import, local dotted paths (`index`).
    pub exports: Vec<String>,
    /// The packages its own files may import.
    pub dependencies: Vec<String>,
    /// What its manifest declares it needs.
    pub capabilities: Vec<String>,
}

/// A message file `addMessages` reads: `i18n/pages.fr.mf2` for the
/// prefix `i18n/pages`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageFile {
    pub id: FileId,
    /// The folder the prefix starts from: the project's, or the package's
    /// whose file names it.
    pub root: PathBuf,
    /// The prefix as written: `i18n/pages`.
    pub prefix: String,
    /// The locale its name ends with: `fr` for `pages.fr.mf2`.
    pub locale: String,
}

/// The files analysed together.
#[derive(Debug, Clone)]
pub struct Program {
    pub files: Files,
    pub infos: Vec<FileInfo>,
    /// The entrypoint's file, when the project has one.
    pub entrypoint: Option<FileId>,
    /// The scripts `skate.toml` declares whose files the program has, by
    /// name: with the entrypoint, the roots of a build.
    pub scripts: Vec<(String, FileId)>,
    /// The packages the program includes, from the project's dependencies
    /// down.
    pub packages: Vec<PackageInfo>,
    /// The packages the project's own files may import: its direct
    /// dependencies.
    pub dependencies: Vec<String>,
    /// The folder holding the project's `skate.toml`, which `embedFile`
    /// paths in its own files start from; `None` for files analysed
    /// without a project (an editor's loose file, a test's program).
    pub root: Option<PathBuf>,
    /// Each package's own folder, by name: where its files' `embedFile`
    /// paths start from.
    pub package_roots: Vec<(String, PathBuf)>,
    /// The packages read in place, through path dependencies, by name:
    /// edited beside the project, so the development server watches
    /// the files theirs embed. A package from the cache never changes.
    pub packages_in_place: Vec<String>,
    /// Whether to collect the standard library's doc comments too (its
    /// items are always collected, for links to resolve against). Off
    /// by default: checking a program never reads them, and collecting
    /// them cost about a sixth of every check. A tool that renders the
    /// standard library's documentation turns it on.
    pub std_docs: bool,
    /// The message files the files' `addMessages` calls name, read
    /// with them so a diagnostic can point into one: see
    /// [`Program::add_message_files`].
    pub message_files: Vec<MessageFile>,
    /// The files its calls embed, for a program read from a `.sk8r`,
    /// which holds them; `None` for one read from a project, whose calls
    /// read the disk. See [`Program::embed_source`].
    pub recorded: Option<std::sync::Arc<Vec<crate::embed::Embedded>>>,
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
            scripts: Vec::new(),
            packages: Vec::new(),
            dependencies: Vec::new(),
            root: None,
            package_roots: Vec::new(),
            packages_in_place: Vec::new(),
            std_docs: false,
            message_files: Vec::new(),
            recorded: None,
        };
        for (module, text) in STD_FILES {
            let display = format!("<{module}>");
            let id = program.files.add(display, *text);
            program.infos.push(FileInfo {
                id,
                module: module.to_string(),
                is_std: true,
                is_test: false,
                package: None,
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
            package: None,
        });
        id
    }

    /// Adds a file of a dependency: `local` is its dotted path inside the
    /// package (`lib.money`). Its module is qualified by the package's
    /// name. A package's test files aren't part of a dependent's program.
    pub fn add_package_file(
        &mut self,
        package: &str,
        local: &str,
        display: &str,
        text: String,
    ) -> FileId {
        let id = self.files.add(display, text);
        self.infos.push(FileInfo {
            id,
            module: format!("{package}.{local}"),
            is_std: false,
            is_test: false,
            package: Some(package.to_string()),
        });
        id
    }

    /// The package `name`, if the program includes it.
    pub fn package(&self, name: &str) -> Option<&PackageInfo> {
        self.packages.iter().find(|p| p.name == name)
    }

    /// The folder `embedFile` paths in `id` start from: its package's own
    /// folder, or the project's. `None` for the standard library's files
    /// and for a program analysed without a project.
    pub fn embed_root(&self, id: FileId) -> Option<&Path> {
        let info = self.info(id);
        if info.is_std {
            return None;
        }
        match &info.package {
            Some(package) => self
                .package_roots
                .iter()
                .find(|(name, _)| name == package)
                .map(|(_, root)| root.as_path()),
            None => self.root.as_deref(),
        }
    }

    /// Where the files that calls in `id` embed are found: in its
    /// [`embed_root`](Self::embed_root), or, in a built program, among
    /// the files it holds.
    pub fn embed_source(&self, id: FileId) -> crate::embed::Source<'_> {
        match &self.recorded {
            Some(files) => crate::embed::Source::Recorded(files, self.info(id).package.as_deref()),
            None => crate::embed::Source::Folder(self.embed_root(id)),
        }
    }

    pub fn info(&self, id: FileId) -> &FileInfo {
        self.infos
            .iter()
            .find(|info| info.id == id)
            .expect("file is in the program")
    }

    /// The files a build starts from: the entrypoint, every declared
    /// script, and every test file when `tests` (as `skate test` loads
    /// them). Whatever these import, directly or not, is the program a
    /// command runs.
    pub fn roots(&self, tests: bool) -> Vec<FileId> {
        let mut roots: Vec<FileId> = self.entrypoint.into_iter().collect();
        roots.extend(self.scripts.iter().map(|(_, file)| *file));
        if tests {
            roots.extend(
                self.infos
                    .iter()
                    .filter(|info| info.is_test)
                    .map(|info| info.id),
            );
        }
        roots
    }

    /// The same program holding only the files `roots` reach by their
    /// imports, followed file by file, into packages too: what `skate
    /// serve` compiles and `skate build` ships. A file nothing reaches
    /// is left out, whatever it holds, so its errors are `skate check`'s
    /// to report. The standard library stays whole.
    pub fn reachable_from(&self, roots: &[FileId]) -> Program {
        let reached = self.reached(roots);
        self.retain(|info| reached.contains(&info.id))
    }

    /// The files `roots` reach, themselves included.
    pub fn reached(&self, roots: &[FileId]) -> std::collections::HashSet<FileId> {
        use skate_syntax::SyntaxKind::{IMPORT_DECL, IMPORT_PATH, NAME};
        let by_module: std::collections::HashMap<&str, FileId> = self
            .infos
            .iter()
            .filter(|info| !info.is_std)
            .map(|info| (info.module.as_str(), info.id))
            .collect();
        let mut reached = std::collections::HashSet::new();
        let mut queue = roots.to_vec();
        while let Some(file) = queue.pop() {
            if !reached.insert(file) {
                continue;
            }
            let parse = skate_syntax::parse(&self.files.get(file).text);
            for import in parse
                .syntax_node()
                .children()
                .filter(|c| c.kind() == IMPORT_DECL)
            {
                let Some(path) = import.children().find(|c| c.kind() == IMPORT_PATH) else {
                    continue;
                };
                let path: Vec<String> = path
                    .children()
                    .filter(|c| c.kind() == NAME)
                    .map(|name| crate::collect::name_text(&name))
                    .collect();
                if let Some(&target) = by_module.get(self.imported_module(file, &path).as_str()) {
                    queue.push(target);
                }
            }
        }
        reached
    }

    /// The import path of the file that an import in `importer` names, as
    /// the checker reads it (`collect::package_module`) less its refusals:
    /// a refused import is reported when the file is checked, so the file
    /// it names is loaded and the report is the refusal, not a missing
    /// file.
    fn imported_module(&self, importer: FileId, path: &[String]) -> String {
        let written = path.join(".");
        let Some(first) = path.first() else {
            return written;
        };
        if !first.starts_with('@') {
            return match &self.info(importer).package {
                Some(package) => format!("{package}.{written}"),
                None => written,
            };
        }
        if first == "@skate" || path.len() < 2 {
            return written;
        }
        let local = if path.len() == 2 {
            "index".to_string()
        } else {
            path[2..].join(".")
        };
        format!("{}.{}.{local}", path[0], path[1])
    }

    /// The same program with only the files `keep` accepts, besides the
    /// standard library's, which a new program has already.
    fn retain(&self, keep: impl Fn(&FileInfo) -> bool) -> Program {
        let mut program = Program::new();
        program.packages = self.packages.clone();
        program.dependencies = self.dependencies.clone();
        program.root = self.root.clone();
        program.package_roots = self.package_roots.clone();
        program.packages_in_place = self.packages_in_place.clone();
        program.std_docs = self.std_docs;
        program.recorded = self.recorded.clone();
        for info in &self.infos {
            if info.is_std || !keep(info) {
                continue;
            }
            let file = self.files.get(info.id);
            let id = match &info.package {
                Some(package) => {
                    let local = info.module[package.len() + 1..].to_string();
                    program.add_package_file(package, &local, &file.name, file.text.clone())
                }
                None => program.add_file(&info.module, &file.name, file.text.clone()),
            };
            if self.entrypoint == Some(info.id) {
                program.entrypoint = Some(id);
            }
            for (name, file) in &self.scripts {
                if *file == info.id {
                    program.scripts.push((name.clone(), id));
                }
            }
        }
        for message_file in &self.message_files {
            let file = self.files.get(message_file.id);
            let id = program.files.add(file.name.clone(), file.text.clone());
            program.message_files.push(MessageFile {
                id,
                ..message_file.clone()
            });
        }
        program
    }

    /// Reads the message files each `addMessages('i18n/pages')` names:
    /// every `i18n/pages.<locale>.mf2` beside the prefix, from the folder
    /// holding `skate.toml` (a package's own, for a package's file), as
    /// `embedFile` reads a path. Found by reading the calls before the
    /// program is checked, so the checker's diagnostics can point into
    /// the files; the checker reports a prefix that isn't written out or
    /// finds nothing. A file that can't be read is left out, and so
    /// reported as missing.
    pub fn add_message_files(&mut self) {
        let mut wanted: Vec<(PathBuf, String)> = Vec::new();
        for info in &self.infos {
            if info.is_std {
                continue;
            }
            let text = &self.files.get(info.id).text;
            if !text.contains("addMessages") {
                continue;
            }
            let Some(root) = self.embed_root(info.id) else {
                continue;
            };
            for prefix in find_message_prefixes(text) {
                let entry = (root.to_path_buf(), prefix);
                if !wanted.contains(&entry) {
                    wanted.push(entry);
                }
            }
        }
        for (root, prefix) in wanted {
            if self
                .message_files
                .iter()
                .any(|c| c.root == root && c.prefix == prefix)
            {
                continue;
            }
            for (locale, path) in list_message_files(&root, &prefix) {
                let Ok(text) = std::fs::read_to_string(root.join(&path)) else {
                    continue;
                };
                let id = self.files.add(path, text);
                self.message_files.push(MessageFile {
                    id,
                    root: root.clone(),
                    prefix: prefix.clone(),
                    locale,
                });
            }
        }
    }

    /// The message files a file's `addMessages` calls read: where a problem
    /// in one is reported when that file is checked.
    pub fn message_files_read_by(&self, file: FileId) -> Vec<FileId> {
        let Some(root) = self.embed_root(file) else {
            return Vec::new();
        };
        let text = &self.files.get(file).text;
        if !text.contains("addMessages") {
            return Vec::new();
        }
        find_message_prefixes(text)
            .iter()
            .flat_map(|prefix| self.find_message_files(root, prefix))
            .map(|message_file| message_file.id)
            .collect()
    }

    /// The message files `prefix` reads from `root`, by locale.
    pub fn find_message_files(&self, root: &Path, prefix: &str) -> Vec<&MessageFile> {
        self.message_files
            .iter()
            .filter(|c| c.root == root && c.prefix == prefix)
            .collect()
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
        program.dependencies = project.dependencies.clone();
        program.root = Some(project.root.clone());
        for package in &project.packages {
            program.packages.push(package.info.clone());
            program
                .package_roots
                .push((package.info.name.clone(), package.root.clone()));
            if package.path.is_some() {
                program.packages_in_place.push(package.info.name.clone());
            }
            let mut paths = Vec::new();
            collect(&package.source_root, &mut paths)?;
            paths.sort();
            let locals = module_paths(&package.source_root, &paths)?;
            for (path, local) in paths.into_iter().zip(locals) {
                // A package's tests are its own: a dependent never runs them.
                if path.to_string_lossy().ends_with(".test.sk8") {
                    continue;
                }
                let text = std::fs::read_to_string(&path)
                    .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
                let relative = path.strip_prefix(&package.source_root).unwrap_or(&path);
                // Not `<@…>`: that marks the standard library's files,
                // which a log entry skips to find the app's line.
                let display = match &package.path {
                    Some(folder) => path
                        .strip_prefix(&package.root)
                        .map(|inside| {
                            skate_config::normalize_path(
                                folder,
                                &inside.to_string_lossy().replace('\\', "/"),
                            )
                        })
                        .unwrap_or_else(|_| path.display().to_string()),
                    None => format!(
                        "{} {}/{}",
                        package.info.name,
                        package.info.version,
                        relative.display()
                    ),
                };
                program.add_package_file(&package.info.name, &local, &display, text);
            }
        }
        let paths = project.source_files()?;
        let modules = module_paths(&project.source_root, &paths)?;
        for (path, module) in paths.into_iter().zip(modules) {
            let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
            let text = match overlays.get(&canonical) {
                Some(text) => text.clone(),
                None => std::fs::read_to_string(&path)
                    .map_err(|error| format!("couldn't read {}: {error}", path.display()))?,
            };
            // Shown composed in every message, as the module is.
            let display = path.strip_prefix(&project.root).unwrap_or(&path);
            let display =
                skate_syntax::names::normalized(&display.display().to_string()).into_owned();
            let id = program.add_file(&module, &display, text);
            if path == project.entrypoint {
                program.entrypoint = Some(id);
            }
            for script in &project.scripts {
                if path == script.path {
                    program.scripts.push((script.settings.name.clone(), id));
                }
            }
        }
        // In `skate.toml`'s order, whatever order the files load in.
        program.scripts.sort_by_key(|(name, _)| {
            project
                .scripts
                .iter()
                .position(|script| &script.settings.name == name)
        });
        program.add_message_files();
        Ok(program)
    }
}

/// The prefixes `addMessages` is called with, written out, in a file's
/// text: `i18n/pages` for `.addMessages('i18n/pages')`.
fn find_message_prefixes(text: &str) -> Vec<String> {
    use skate_syntax::SyntaxKind::{ARG_LIST, CALL_EXPR, FIELD_EXPR, LITERAL, NAME_REF};
    let parse = skate_syntax::parse(text);
    let mut found = Vec::new();
    for call in parse
        .syntax_node()
        .descendants()
        .filter(|n| n.kind() == CALL_EXPR)
    {
        let Some(callee) = call.children().find(|c| c.kind() == FIELD_EXPR) else {
            continue;
        };
        let named = callee
            .children()
            .filter(|c| c.kind() == NAME_REF)
            .last()
            .is_some_and(|name| crate::collect::name_text(&name) == "addMessages");
        if !named {
            continue;
        }
        let literal = call
            .children()
            .find(|c| c.kind() == ARG_LIST)
            .and_then(|list| list.children().find(|c| c.kind() == LITERAL));
        if let Some(prefix) =
            literal.and_then(|l| crate::check::string_value(l.text().to_string().trim()))
        {
            found.push(prefix);
        }
    }
    found
}

/// The files a prefix reads under `root`, `<prefix>.<locale>.mf2`, as
/// (locale, path from `root`), in the order of their locales. A prefix
/// that isn't a plain relative path reads nothing.
pub fn list_message_files(root: &Path, prefix: &str) -> Vec<(String, String)> {
    let plain = !prefix.is_empty()
        && !prefix.starts_with('/')
        && !prefix.contains('\\')
        && prefix
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'));
    if !plain {
        return Vec::new();
    }
    let (folder, base) = match prefix.rsplit_once('/') {
        Some((folder, base)) => (folder, base),
        None => ("", prefix),
    };
    let Ok(entries) = std::fs::read_dir(root.join(folder)) else {
        return Vec::new();
    };
    let mut found: Vec<(String, String)> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let locale = name
                .strip_prefix(base)?
                .strip_prefix('.')?
                .strip_suffix(".mf2")?
                .to_string();
            if locale.is_empty() || locale.contains('.') {
                return None;
            }
            let path = if folder.is_empty() {
                name
            } else {
                format!("{folder}/{name}")
            };
            Some((locale, path))
        })
        .collect();
    found.sort();
    found
}

fn collect(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|error| format!("couldn't read {}: {error}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // A folder with a `skate.toml` of its own is another project,
            // which claims what's under its own `source` (`find_config`).
            if !entry.file_name().to_string_lossy().starts_with('.')
                && !path.join("skate.toml").is_file()
            {
                collect(&path, found)?;
            }
        } else if path.extension().is_some_and(|extension| extension == "sk8") {
            found.push(path);
        }
    }
    Ok(())
}

/// `src/lib/users.sk8` under `src` is `lib.users`. A file or folder
/// name is a name in an import path, so it's composed (NFC) like any
/// other: a name a file system or git stored decomposed still matches
/// `import lib.café`.
fn module_path(source_root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(source_root).unwrap_or(path);
    let text = relative.to_string_lossy();
    let text = text.strip_suffix(".sk8").unwrap_or(&text);
    skate_syntax::names::normalized(&text.replace(['/', '\\'], ".")).into_owned()
}

/// Each file's import path, refusing two files whose names compose to one:
/// `café.sk8` written once with `é` and once with `e` and an accent would
/// be two files `import lib.café` could mean.
fn module_paths(source_root: &Path, paths: &[PathBuf]) -> Result<Vec<String>, String> {
    let mut seen: std::collections::HashMap<String, &PathBuf> = std::collections::HashMap::new();
    let mut modules = Vec::with_capacity(paths.len());
    for path in paths {
        let module = module_path(source_root, path);
        if let Some(other) = seen.insert(module.clone(), path) {
            let shown = |p: &Path| {
                let relative = p.strip_prefix(source_root).unwrap_or(p).to_string_lossy();
                format!(
                    "`{}` ({})",
                    relative,
                    relative
                        .chars()
                        .filter(|c| !c.is_ascii())
                        .map(|c| format!("U+{:04X}", c as u32))
                        .collect::<Vec<_>>()
                        .join(" ")
                )
            };
            return Err(format!(
                "{} and {} are both the file `{module}`: their names differ only in how their letters are composed, so an import can't tell them apart. Rename or remove one of them.",
                shown(other),
                shown(path)
            ));
        }
        modules.push(module);
    }
    Ok(modules)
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
    /// The project's direct dependencies, by name.
    pub dependencies: Vec<String>,
    /// Every package in the program, from the lock and the package cache,
    /// each checked against its hash.
    pub packages: Vec<PackageSource>,
    /// The scripts `skate.toml` declares, `[scripts.<name>]`.
    pub scripts: Vec<ScriptSource>,
    /// Its settings, as read when it was found: what a run under a
    /// profile is allowed, without reading the file again.
    pub settings: Box<skate_config::Config>,
    /// The text of a `skate.toml` that isn't on disk, which a build
    /// keeps in place of the file's: a test corpus case without one
    /// (see [`load_case`](Project::load_case)). `None` for every
    /// project a command finds, whose file is read when it's built.
    pub settings_text: Option<String>,
}

/// A script `skate.toml` declares, and where its file is.
#[derive(Debug, Clone)]
pub struct ScriptSource {
    pub settings: skate_config::Script,
    /// Its `entrypoint`, from the source root. The file may not exist:
    /// `skate check` says so.
    pub path: PathBuf,
}

/// A dependency to load: its identity, and where its files are.
#[derive(Debug, Clone)]
pub struct PackageSource {
    pub info: PackageInfo,
    /// Its own folder, holding its `skate.toml`: what its tree hash
    /// covers, and where its `embedFile` paths start from.
    pub root: PathBuf,
    /// Its `source` directory in the package cache.
    pub source_root: PathBuf,
    /// Its tree hash and inferred capabilities, from `skate.lock`; empty
    /// for a library read in place, whose files change with every edit.
    pub hash: String,
    pub locked_capabilities: Vec<String>,
    /// For a library read through a path dependency, its folder relative
    /// to the project's (`../shared`): its files are named from it in
    /// messages, so an editor can open them.
    pub path: Option<String>,
}

impl Project {
    /// Every `.sk8` file under the source root, sorted: the project's own
    /// files a program loads (its packages' come from the package cache).
    /// A folder whose name starts with `.` is skipped.
    pub fn source_files(&self) -> Result<Vec<PathBuf>, String> {
        let mut paths = Vec::new();
        collect(&self.source_root, &mut paths)?;
        paths.sort();
        Ok(paths)
    }

    /// The project's own files a build holds, and those of the libraries
    /// it reads in place, read from disk now: what the entrypoint and the
    /// declared scripts reach by import. Watching rebuilds when one of
    /// these changes, and never for a file nothing imports.
    pub fn reachable_files(&self) -> Result<Vec<PathBuf>, String> {
        let program = Program::load(self)?;
        let reached = program.reached(&program.roots(false));
        // A library read in place is edited beside the project, so its
        // files are watched too; they're named from the project's folder
        // (`../shared/index.sk8`). A package from the cache never changes.
        let in_place = |name: &String| {
            self.packages
                .iter()
                .any(|p| &p.info.name == name && p.path.is_some())
        };
        Ok(program
            .infos
            .iter()
            .filter(|info| {
                !info.is_std
                    && info.package.as_ref().is_none_or(in_place)
                    && reached.contains(&info.id)
            })
            .map(|info| self.root.join(&program.files.get(info.id).name))
            .collect())
    }

    /// Finds the project containing `start` by looking for `skate.toml` in
    /// it and its parents. `Ok(None)` when there's none.
    pub fn discover(start: &Path) -> Result<Option<Project>, String> {
        match Project::find_config(start)? {
            Some(config) => Project::from_config(&config).map(Some),
            None => Ok(None),
        }
    }

    /// The `skate.toml` of the project `start` belongs to, a file or a
    /// folder: the one that [claims](skate_config::find_claiming_config)
    /// it, except that a folder holding a `skate.toml`, or that
    /// `skate.toml` itself, is that project's, whatever its `source`,
    /// since that's how a command names a project. `Ok(None)` when no
    /// project claims it.
    pub fn find_config(start: &Path) -> Result<Option<PathBuf>, String> {
        let start = canonical(start)?;
        if start.is_file()
            && start
                .file_name()
                .is_some_and(|name| name == skate_config::FILE_NAME)
        {
            return Ok(Some(start));
        }
        let named = start.join(skate_config::FILE_NAME);
        if start.is_dir() && named.is_file() {
            return Ok(Some(named));
        }
        skate_config::find_claiming_config(&start)
    }

    /// The nearest `skate.toml` in `start` or a folder above it, whatever
    /// its `source` holds: the project a command means when it's run in
    /// a folder and names none (`skate run <name>`, `skate package`), as
    /// git and cargo find theirs.
    pub fn find_nearest_config(start: &Path) -> Result<Option<PathBuf>, String> {
        let start = canonical(start)?;
        // A file's own path is no folder to look in.
        let folders = start.ancestors().skip(usize::from(!start.is_dir()));
        Ok(folders
            .map(|folder| folder.join(skate_config::FILE_NAME))
            .find(|config| config.is_file()))
    }

    /// Reads a `skate.toml` for where the code is (`[project] source` and
    /// `entrypoint`). Mistakes in the file are `skate_config::read`'s to
    /// report, and a setting with one keeps its default here, except a
    /// `skate` this Skate can't run (or none): every command that loads a
    /// project comes through here, so none reads code it may not
    /// understand.
    pub fn from_config(config: &Path) -> Result<Project, String> {
        let read = skate_config::read(config)?;
        if let Some(refusal) = read.refusal() {
            return Err(refused(config, refusal));
        }
        Project::from_settings(config, &read.config)
    }

    /// [`from_config`](Project::from_config) for settings already read:
    /// `skate check --write` reads the file as it stands in memory.
    pub fn from_settings(config: &Path, read: &skate_config::Config) -> Result<Project, String> {
        let settings = &read.project;
        // A bare `skate.toml`'s parent is the empty path, which names
        // no folder: it's the current one, as `skate serve` reads it.
        let root = match config.parent() {
            Some(folder) if !folder.as_os_str().is_empty() => folder.to_path_buf(),
            _ => PathBuf::from("."),
        };
        let source_root = root.join(&settings.source);
        let entrypoint = source_root.join(&settings.entrypoint);
        let packages = skate_lock::installed(&root, read)?
            .into_iter()
            .map(|installed| {
                let manifest = installed.config.package.as_ref();
                let (hash, locked_capabilities, path) = match &installed.origin {
                    skate_lock::Origin::Locked(locked) => {
                        (locked.hash.clone(), locked.capabilities.clone(), None)
                    }
                    skate_lock::Origin::Path(path) => {
                        (String::new(), Vec::new(), Some(path.clone()))
                    }
                };
                PackageSource {
                    info: PackageInfo {
                        name: installed.name.clone(),
                        version: installed.version.to_string(),
                        exports: manifest.map(|p| p.exports.clone()).unwrap_or_default(),
                        dependencies: installed
                            .config
                            .dependencies
                            .iter()
                            .map(|d| d.name.clone())
                            .collect(),
                        capabilities: manifest.map(|p| p.capabilities.clone()).unwrap_or_default(),
                    },
                    source_root: installed.root.join(&installed.config.project.source),
                    root: installed.root,
                    hash,
                    locked_capabilities,
                    path,
                }
            })
            .collect();
        let scripts = read
            .scripts
            .iter()
            .map(|script| ScriptSource {
                path: source_root.join(&script.entrypoint),
                settings: script.clone(),
            })
            .collect();
        Ok(Project {
            root,
            source_root,
            entrypoint,
            dependencies: read.dependencies.iter().map(|d| d.name.clone()).collect(),
            packages,
            scripts,
            settings: Box::new(read.clone()),
            settings_text: None,
        })
    }

    /// The project of a case in a test corpus, in `folder`: as
    /// [`from_config`](Project::from_config) reads its `skate.toml`, or,
    /// when it has none, as if it had one setting only `skate` to this
    /// Skate's version. The corpora leave the file out unless the case
    /// is about what it says, so `make release` doesn't move hundreds of
    /// them. Only test harnesses call this: a command needs the file,
    /// and a folder without one is no project.
    pub fn load_case(folder: &Path) -> Result<Project, String> {
        let config = folder.join(skate_config::FILE_NAME);
        if config.is_file() {
            return Project::from_config(&config);
        }
        let text = format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        );
        let read = skate_config::read_text(&text);
        let mut project = Project::from_settings(&config, &read.config)?;
        project.settings_text = Some(text);
        Ok(project)
    }
}

/// `path` followed through any symbolic links, so a project is found
/// wherever it really is.
fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|error| format!("couldn't read {}: {error}", path.display()))
}

/// A refusal as one line, for a command that has no file to show it in:
/// what's wrong, and what to do.
fn refused(config: &Path, refusal: &skate_diagnostics::Diagnostic) -> String {
    let mut line = format!("{}: {}", config.display(), refusal.message);
    if let Some(help) = refusal.help.first() {
        line.push_str(&format!("; {}", help.message));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file name is composed like any name, so one stored decomposed
    /// still matches its import. The case that runs is
    /// `corpus/features/unicode_names`, which `skate-conformance`'s
    /// `normalization` test also loads with its file names decomposed.
    #[test]
    fn a_file_name_is_composed() {
        let root = Path::new("src");
        let decomposed = root.join("lib/e\u{301}cole.sk8");
        assert_eq!(module_path(root, &decomposed), "lib.\u{e9}cole");
        // A folder too.
        let folder = root.join("cafe\u{301}/menu.sk8");
        assert_eq!(module_path(root, &folder), "caf\u{e9}.menu");
    }

    /// Two files whose names compose to one are an error naming both.
    /// This can't be a project on disk here: APFS, like most macOS file
    /// systems, treats the two spellings as one name, so it can't hold
    /// both, while Linux file systems and git can.
    #[test]
    fn two_files_composing_to_one_name_are_refused() {
        let root = Path::new("src");
        let paths = [
            root.join("lib/caf\u{e9}.sk8"),
            root.join("lib/cafe\u{301}.sk8"),
        ];
        let error = module_paths(root, &paths).expect_err("two files, one module");
        assert_eq!(
            error,
            "`lib/caf\u{e9}.sk8` (U+00E9) and `lib/cafe\u{301}.sk8` (U+0301) are both the file \
             `lib.caf\u{e9}`: their names differ only in how their letters are composed, so an \
             import can't tell them apart. Rename or remove one of them."
        );
        // Merely similar names are two files.
        let paths = [root.join("lib/caf\u{e9}.sk8"), root.join("lib/cafe.sk8")];
        assert_eq!(
            module_paths(root, &paths).unwrap(),
            ["lib.caf\u{e9}", "lib.cafe"]
        );
    }

    /// A folder of `skate.toml`s and `.sk8` files, each written as
    /// `path` and its text.
    fn layout(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let at = dir.path().join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        dir
    }

    /// A corpus case without a `skate.toml` loads as if it had one naming
    /// only this Skate's version; one with a file is read from it, so a
    /// case about the file's settings is still refused when they're
    /// wrong. A command never gets here: a folder without the file is no
    /// project to it (`Project::find_config`).
    #[test]
    fn a_case_without_a_skate_toml_runs_on_this_version() {
        let dir = layout(&[(
            "src/index.sk8",
            "export constant main = (): integer => 1;\n",
        )]);
        let project = Project::load_case(dir.path()).unwrap();
        assert_eq!(
            project.settings.project.skate,
            skate_config::read_current_minor()
        );
        assert_eq!(project.root, dir.path());
        assert_eq!(project.entrypoint, dir.path().join("src/index.sk8"));
        // What a build of it keeps, in place of the file.
        assert_eq!(
            project.settings_text,
            Some(format!(
                "[project]\nskate = '{}'\n",
                skate_config::read_current_minor()
            ))
        );
        assert!(project.settings.profile("development").is_some());
        assert_eq!(Project::find_config(dir.path()).unwrap(), None);

        std::fs::write(dir.path().join("skate.toml"), "[project]\nskate = '0.1'\n").unwrap();
        let refused = Project::load_case(dir.path()).unwrap_err();
        assert!(refused.contains("0.1"), "{refused}");
    }

    /// A `skate.toml` whose `source` is `folder`.
    fn manifest(folder: &str) -> String {
        format!(
            "[project]\nskate = '{}'\nsource = '{folder}'\n",
            skate_config::read_current_minor()
        )
    }

    /// The `skate.toml` claiming `path`, as a path under `dir`.
    fn claimed(dir: &tempfile::TempDir, path: &str) -> Option<String> {
        let root = dir.path().canonicalize().unwrap();
        Project::find_config(&dir.path().join(path))
            .unwrap()
            .map(|config| {
                config
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
    }

    /// A project claims only the files under its `source` folder: a file
    /// just outside it, beside one inside, belongs to no project, though
    /// the `skate.toml` is the nearest above both.
    // describes: "tools/skate-toml#which-project"
    #[test]
    fn a_project_claims_only_its_source_folder() {
        let dir = layout(&[
            ("skate.toml", &manifest("tools")),
            ("tools/index.sk8", ""),
            ("tools/lib/names.sk8", ""),
            ("corpus/case.sk8", ""),
            ("top.sk8", ""),
        ]);
        assert_eq!(
            claimed(&dir, "tools/index.sk8").as_deref(),
            Some("skate.toml")
        );
        assert_eq!(
            claimed(&dir, "tools/lib/names.sk8").as_deref(),
            Some("skate.toml")
        );
        assert_eq!(claimed(&dir, "corpus/case.sk8"), None);
        assert_eq!(claimed(&dir, "top.sk8"), None);
        // A folder is claimed as a file in it would be, except that a
        // folder holding a `skate.toml` names that project.
        assert_eq!(claimed(&dir, "tools/lib").as_deref(), Some("skate.toml"));
        assert_eq!(claimed(&dir, "corpus"), None);
        assert_eq!(claimed(&dir, ".").as_deref(), Some("skate.toml"));
        // So does the `skate.toml` itself (`skate check app/skate.toml`),
        // though its `source` doesn't hold it.
        assert_eq!(claimed(&dir, "skate.toml").as_deref(), Some("skate.toml"));
        // Which project a command run there means is another question:
        // the nearest `skate.toml`, whatever its `source`.
        let nearest = Project::find_nearest_config(&dir.path().join("corpus")).unwrap();
        let root = dir.path().canonicalize().unwrap();
        assert_eq!(nearest, Some(root.join("skate.toml")));
    }

    /// A folder holding a `skate.toml` inside another project's `source`
    /// is another project: a file under it that its own `source` doesn't
    /// hold belongs to neither, rather than to the outer one.
    // describes: "tools/skate-toml#which-project"
    #[test]
    fn a_nested_project_s_folder_is_left_out() {
        let dir = layout(&[
            ("skate.toml", &manifest(".")),
            ("index.sk8", ""),
            ("app/skate.toml", &manifest("src")),
            ("app/src/index.sk8", ""),
            ("app/notes/draft.sk8", ""),
        ]);
        assert_eq!(claimed(&dir, "index.sk8").as_deref(), Some("skate.toml"));
        assert_eq!(
            claimed(&dir, "app/src/index.sk8").as_deref(),
            Some("app/skate.toml")
        );
        assert_eq!(claimed(&dir, "app/notes/draft.sk8"), None);
        assert_eq!(claimed(&dir, "app/notes"), None);
        assert_eq!(claimed(&dir, "app").as_deref(), Some("app/skate.toml"));
        assert_eq!(
            claimed(&dir, "app/skate.toml").as_deref(),
            Some("app/skate.toml")
        );
    }

    /// A `skate.toml` at another project's source folder itself: the inner
    /// project claims what its own `source` holds, and the rest goes to
    /// the outer one, whose `skate.toml` then refuses to load (E0777),
    /// so no file is listed by one project and claimed by another. The
    /// witness for the refusal is the inner project's own file, which
    /// has no mistake.
    // describes: "tools/skate-toml#which-project"
    #[test]
    fn a_project_at_a_source_folder_is_refused() {
        let dir = layout(&[
            ("skate.toml", &manifest("tools")),
            ("tools/skate.toml", &manifest("src")),
            ("tools/src/index.sk8", ""),
            ("tools/notes.sk8", ""),
        ]);
        assert_eq!(
            claimed(&dir, "tools/src/index.sk8").as_deref(),
            Some("tools/skate.toml")
        );
        assert_eq!(
            claimed(&dir, "tools/notes.sk8").as_deref(),
            Some("skate.toml")
        );
        let codes = |path: &str| -> Vec<String> {
            skate_config::read(&dir.path().join(path))
                .unwrap()
                .diagnostics
                .into_iter()
                .map(|d| d.code)
                .collect()
        };
        assert_eq!(codes("skate.toml"), ["E0777"]);
        assert!(codes("tools/skate.toml").is_empty());
    }

    /// The search goes on past a `skate.toml` whose `source` doesn't hold
    /// the file, to one further up whose `source` does.
    // describes: "tools/skate-toml#which-project"
    #[test]
    fn the_search_carries_on_past_a_project_that_doesn_t_claim_the_file() {
        let dir = layout(&[
            ("skate.toml", &manifest("site/pages")),
            ("site/skate.toml", &manifest("src")),
            ("site/src/index.sk8", ""),
            ("site/pages/home.sk8", ""),
        ]);
        assert_eq!(
            claimed(&dir, "site/pages/home.sk8").as_deref(),
            Some("skate.toml")
        );
        assert_eq!(
            claimed(&dir, "site/src/index.sk8").as_deref(),
            Some("site/skate.toml")
        );
    }

    /// A `skate.toml` with an error claims every file under it, as the
    /// nearest did, so the command that loads it says what's wrong
    /// instead of treating its files as no project's.
    #[test]
    fn a_broken_skate_toml_claims_what_s_under_it() {
        let broken = format!(
            "[project]\nskate = '{}'\nsource = 7\n",
            skate_config::read_current_minor()
        );
        let dir = layout(&[
            ("skate.toml", &broken),
            ("src/index.sk8", ""),
            ("elsewhere/other.sk8", ""),
        ]);
        assert_eq!(
            claimed(&dir, "elsewhere/other.sk8").as_deref(),
            Some("skate.toml")
        );
        // Mended, it claims only its `source`.
        std::fs::write(dir.path().join("skate.toml"), manifest("src")).unwrap();
        assert_eq!(claimed(&dir, "elsewhere/other.sk8"), None);
    }
}
