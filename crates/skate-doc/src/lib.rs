//! One file's documentation as one Markdown page: what `skate doc`
//! prints for a file of a project, named by its path, and for a
//! standard-library file, which `make docs` writes to
//! `docs/<minor>/std/<file>.md` (`std/http/status.md` for a nested file,
//! `packages/skate/http/status.sk8`).
//!
//! A project's file is found in the project that claims it, the nearest
//! `skate.toml` above it whose source folder holds it, and analysed as
//! part of it, as `skate check` analyses it. Its
//! name is its import path from the project's source folder
//! (`src/lib/users.sk8` is `lib.users`), and a library's is what a
//! dependent imports it by (`@acme.billing`, `@acme.billing.money`). A
//! file no project claims is the standard library's when it is one of
//! `packages/skate/`'s, read in place of the copy built in.
//!
//! Every file's page has the same shape:
//!
//! - its title, the file's import path, and the line that imports it
//!   ("Built in: never imported." for a file whose names are built in);
//! - the grants it needs: its `//!`'s second paragraph, when that begins
//!   `Needs ` (a standard-library file's says so even when it needs none);
//! - the first paragraph of its `//!`, then what's on the page and every
//!   name on it, alphabetically, then the rest of the `//!` up to its
//!   first heading;
//! - **Recipes**: the `//!` from its first heading on, each heading one
//!   recipe;
//! - **Types**, in source order, each with its signature and `///`, its
//!   members, and beneath it the associated functions that make one and
//!   then its `self` functions and hooks, each in source order;
//! - **Functions and constants**: everything else the file exports;
//! - **Errors**: the types that extend `Error`, and unions of them, laid
//!   out as types are;
//! - where its source is.
//!
//! A file with no doc comments has the same page, of its signatures.
//!
//! Every heading has a written id, `{#Redis.call}`: an item's is its path
//! in the file, the tail of its stable id (`@skate.redis.Redis.call`), and
//! a heading in a doc comment has to be written with one. A field, getter,
//! setter or union alternative is shown in its type's signature, so a
//! link to one goes to its type. A `[Name]` link is written as a link to
//! the page and heading that name has: `#Redis.call` on the same page,
//! `http.md#Message.setHeader` on another file's (relative to this
//! page, so `../http.md#…` from `std/http/status.md`), or `http.md`
//! while that file has no `//!` and its page is written by hand. A link
//! to a whole file (`[@skate.http.sk8]`) goes to its page.
//!
//! A project's pages sit as the standard library's do, each where its
//! import path says (`lib/users.md`), so a link to another of the
//! project's files is relative in the same way. A link from one to the
//! standard library, or to a package, is written as code naming the
//! item in full (`` `@skate.timestamp.Duration` ``): those pages aren't
//! among the project's, and the published documentation has no address
//! to link to yet.

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;

use pulldown_cmark::{Event, Options, Parser, Tag};
use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId, Files, Level, Span};
use skate_semantics::docs::file_id;
use skate_semantics::docs::{DocText, FileDocs, Item, ItemKind, Link};
use skate_semantics::{Analysis, NEVER_IMPORTED, Program, Project, STD_FILES, locate_std_file};

/// The deepest heading Markdown has: `######`.
const DEEPEST: usize = 6;

/// The page's own sections, by heading and id.
const RECIPES: (&str, &str) = ("Recipes", "recipes");
const TYPES: (&str, &str) = ("Types", "types");
const FUNCTIONS: (&str, &str) = ("Functions and constants", "functions-and-constants");
const ERRORS: (&str, &str) = ("Errors", "errors");

/// Why `skate doc` wrote no page.
#[derive(Debug)]
pub enum Refusal {
    /// The path given isn't one a page can be written for: the message,
    /// with what to give instead. A mistake in the command line.
    Path(String),
    /// The file or its project couldn't be read: the message.
    Unreadable(String),
    /// The file, its project, or its documentation has problems, each
    /// said where.
    Problems {
        files: Files,
        diagnostics: Vec<Diagnostic>,
    },
}

/// The page of the file at `path`: a project's, the one that claims it,
/// or the standard library's, under
/// `packages/skate/`. Its title is a heading of level `top_heading` (1
/// to 6), and every heading below it is shifted by as much, stopping at
/// `######`.
pub fn render_page(path: &Path, top_heading: usize) -> Result<String, Refusal> {
    let shown = path.display().to_string();
    if path.as_os_str() == "-" {
        return Err(Refusal::Path(
            "`skate doc` can't read a file from standard input: a page is named by where its \
             file is (`src/lib/users.sk8` is `lib.users`), and standard input has no path. Give \
             the file's path instead of `-`."
                .to_string(),
        ));
    }
    if path.is_dir() {
        return Err(Refusal::Path(describe_folder(path)));
    }
    if path.extension().is_none_or(|extension| extension != "sk8") {
        return Err(Refusal::Path(format!(
            "`{shown}` isn't a Skate file: `skate doc` writes the page of a `.sk8` file, such as \
             `src/index.sk8`"
        )));
    }
    match Project::find_config(path).map_err(Refusal::Unreadable)? {
        Some(config) => render_project_page(&config, path, top_heading),
        None => match find_std_module(path) {
            Some(module) if STD_FILES.iter().any(|(m, _)| *m == module) => {
                let source = std::fs::read_to_string(path).map_err(|error| {
                    Refusal::Unreadable(format!("couldn't read {shown}: {error}"))
                })?;
                render_std_page(&module, &shown, &source, top_heading)
            }
            Some(module) => Err(Refusal::Path(format!(
                "`{shown}` is in the standard library's folder, but this Skate wasn't built with \
                 `{module}`: build Skate again (`cargo build`) and run `skate doc` with the new \
                 one"
            ))),
            None => Err(Refusal::Path(describe_unclaimed(&shown, path)?)),
        },
    }
}

/// The page of the standard-library file imported as `name`, from
/// `source`, its text, read from `path` in place of the copy built in.
/// Its headings are as [`render_page`]'s.
///
/// # Panics
///
/// When `name` isn't a standard-library file's.
pub fn render_std_page(
    name: &str,
    path: &str,
    source: &str,
    top_heading: usize,
) -> Result<String, Refusal> {
    let (program, files) = build_program(&[(name, path, source)]);
    let file = files[0];
    let parse = skate_syntax::parse(source);
    if !parse.errors().is_empty() {
        return Err(Refusal::Problems {
            diagnostics: parse.to_diagnostics(file),
            files: program.files,
        });
    }
    let analysis = skate_semantics::analyze(&program);
    let errors = find_errors(&analysis);
    write_checked(
        &program,
        &analysis,
        file,
        errors,
        &describe_std_site(name),
        top_heading,
    )
}

/// The pages of several standard-library files, each `(name, path,
/// source)` as [`render_std_page`] takes them, in their order, from one
/// analysis of the standard library with every one of them read in
/// place of the copy built in. While the copies built in are what
/// `sources` hold, as they are for the files Skate was built from,
/// each page is what [`render_std_page`] writes for its file, and the
/// standard library is checked once instead of once a page. A file
/// that doesn't parse has each page written on its own, since that's
/// where its errors would show.
///
/// # Panics
///
/// When a name isn't a standard-library file's.
pub fn render_std_pages(
    sources: &[(&str, &str, &str)],
    top_heading: usize,
) -> Vec<Result<String, Refusal>> {
    let parses = sources
        .iter()
        .all(|(_, _, source)| skate_syntax::parse(source).errors().is_empty());
    if !parses {
        return sources
            .iter()
            .map(|(name, path, source)| render_std_page(name, path, source, top_heading))
            .collect();
    }
    let (program, files) = build_program(sources);
    let analysis = skate_semantics::analyze(&program);
    let errors = find_errors(&analysis);
    sources
        .iter()
        .zip(files)
        .map(|((name, _, _), file)| {
            write_checked(
                &program,
                &analysis,
                file,
                errors.clone(),
                &describe_std_site(name),
                top_heading,
            )
        })
        .collect()
}

/// The errors checking found.
fn find_errors(analysis: &Analysis) -> Vec<Diagnostic> {
    analysis
        .diagnostics
        .iter()
        .filter(|d| d.level == Level::Error)
        .cloned()
        .collect()
}

/// Where the standard-library file imported as `name` has its page,
/// among the others'.
fn describe_std_site(name: &str) -> Site {
    let pages = STD_FILES
        .iter()
        .map(|(module, _)| {
            let page = locate_std_file(module).unwrap_or_default();
            (module.to_string(), page)
        })
        .collect();
    Site {
        title: name.to_string(),
        import: if NEVER_IMPORTED.contains(&name) {
            Import::Never("Built in: never imported.")
        } else {
            Import::By {
                path: name.to_string(),
                lead: None,
            }
        },
        source: format!(
            "packages/skate/{}.sk8",
            locate_std_file(name).unwrap_or_default()
        ),
        pages,
        import_paths: HashMap::new(),
        std: true,
    }
}

/// The page of `path`, a file of the project whose `skate.toml` is
/// `config`.
fn render_project_page(config: &Path, path: &Path, top_heading: usize) -> Result<String, Refusal> {
    let shown = path.display().to_string();
    let project = Project::from_config(config).map_err(Refusal::Unreadable)?;
    let read = skate_config::read(config).map_err(Refusal::Unreadable)?;
    let mut program = Program::load(&project).map_err(Refusal::Unreadable)?;
    let wanted = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let file = program
        .infos
        .iter()
        .filter(|info| !info.is_std && info.package.is_none())
        .find(|info| {
            let at = project.root.join(&program.files.get(info.id).name);
            at.canonicalize().unwrap_or(at) == wanted
        })
        .map(|info| info.id);
    let Some(file) = file else {
        return Err(Refusal::Path(describe_stray(&shown, &project)));
    };
    // Every problem in the project's code stops the page, as it stops
    // `skate check`: a page describes code that checks.
    let mut errors = Vec::new();
    for info in program.infos.iter().filter(|info| !info.is_std) {
        let parse = skate_syntax::parse(&program.files.get(info.id).text);
        errors.extend(parse.to_diagnostics(info.id));
    }
    let analysis = skate_semantics::analyze(&program);
    errors.extend(
        analysis
            .diagnostics
            .iter()
            .filter(|d| d.level == Level::Error)
            .cloned(),
    );
    // And the project's settings, shown as `skate check` shows them.
    if read.diagnostics.iter().any(|d| d.level == Level::Error) {
        let text = read.files.get(read.file).text.clone();
        let settings = program.files.add(skate_config::FILE_NAME, text.clone());
        let (_, problems) = skate_config::parse(&text, settings);
        errors.extend(problems.into_iter().filter(|d| d.level == Level::Error));
    }
    let (title, import) = name_project_file(program.info(file), read.config.package.as_ref());
    // A problem in another file stops this page too: say so beside it.
    let errors = errors
        .into_iter()
        .map(|error| {
            if error.primary_span().is_some_and(|span| span.file != file) {
                error.note(format!(
                    "A page is written only when its whole project has no errors, so this \
                     stops `{title}`'s page too."
                ))
            } else {
                error
            }
        })
        .collect();
    // The project's own files have pages beside this one.
    let pages = program
        .infos
        .iter()
        .filter(|info| !info.is_std && info.package.is_none())
        .map(|info| (info.module.clone(), info.module.replace('.', "/")))
        .collect();
    // A package's `index` is imported by the package's name alone.
    let import_paths = program
        .infos
        .iter()
        .filter_map(|info| {
            let package = info.package.as_ref()?;
            (info.module == format!("{package}.index"))
                .then(|| (info.module.clone(), package.clone()))
        })
        .collect();
    let site = Site {
        title,
        import,
        source: program.files.get(file).name.clone(),
        pages,
        import_paths,
        std: false,
    };
    write_checked(&program, &analysis, file, errors, &site, top_heading)
}

/// The page of `file`, once neither the program (`errors`) nor the
/// file's examples have errors.
fn write_checked(
    program: &Program,
    analysis: &Analysis,
    file: FileId,
    mut errors: Vec<Diagnostic>,
    site: &Site,
    top_heading: usize,
) -> Result<String, Refusal> {
    // The examples are checked against the file, so only once it has no
    // errors of its own, as `skate check` does.
    if errors.is_empty() {
        errors = skate_semantics::examples::check(program, analysis, &[file]);
    }
    if !errors.is_empty() {
        return Err(Refusal::Problems {
            files: program.files.clone(),
            diagnostics: errors,
        });
    }
    let docs = analysis
        .docs
        .file(file)
        .expect("every file of the program has its documentation");
    let mut writer = PageWriter::new(analysis, docs, site, top_heading.clamp(1, DEEPEST));
    let page = writer.write_page();
    if !writer.problems.is_empty() {
        return Err(Refusal::Problems {
            files: program.files.clone(),
            diagnostics: writer.problems,
        });
    }
    Ok(page)
}

/// A project file's title, and the line that imports it: its import
/// path, or for a library's, the path a dependent imports it by
/// (`@acme.billing` for its `index`, `@acme.billing.money`).
fn name_project_file(
    info: &skate_semantics::FileInfo,
    package: Option<&skate_config::PackageSettings>,
) -> (String, Import) {
    let module = &info.module;
    if info.is_test {
        return (
            module.clone(),
            Import::Never("A test file: never imported."),
        );
    }
    let Some(package) = package else {
        return (
            module.clone(),
            Import::By {
                path: module.clone(),
                lead: None,
            },
        );
    };
    let name = &package.name;
    let qualified = if module == "index" {
        name.clone()
    } else {
        format!("{name}.{module}")
    };
    if package.exports.contains(module) {
        let import = Import::By {
            path: qualified.clone(),
            lead: None,
        };
        return (qualified, import);
    }
    let import = Import::By {
        path: module.clone(),
        lead: Some(format!(
            "Not exported: only `{name}`'s own files import it, by its path inside the package."
        )),
    };
    (qualified, import)
}

/// What to say about a folder given in place of a file: the project's
/// entrypoint, when it's a project's folder.
fn describe_folder(path: &Path) -> String {
    let shown = path.display();
    let entrypoint = Project::discover(path)
        .ok()
        .flatten()
        .filter(|project| project.entrypoint.is_file())
        .map(|project| {
            // As the folder was given, not from the root of the disk.
            let inside = project.entrypoint.strip_prefix(&project.root).ok();
            inside.map_or(project.entrypoint.clone(), |inside| path.join(inside))
        });
    match entrypoint {
        Some(entrypoint) => format!(
            "`{shown}` is a folder, and `skate doc` writes one file's page: name the file, such \
             as its project's entrypoint, `skate doc {}`",
            entrypoint.display()
        ),
        None => format!(
            "`{shown}` is a folder, and `skate doc` writes one file's page: name a `.sk8` file \
             in it"
        ),
    }
}

/// What to say about a file no project claims: there's no `skate.toml`
/// above it, or the nearest one's source folder doesn't hold it.
fn describe_unclaimed(shown: &str, path: &Path) -> Result<String, Refusal> {
    let Some(config) = Project::find_nearest_config(path).map_err(Refusal::Unreadable)? else {
        return Ok(format!(
            "`{shown}` isn't in a project: no folder above it has a `skate.toml`, and a page is \
             named by its file's import path, which starts at a project's source folder. \
             Document a file inside a project, or start one around this file with `skate init \
             <folder>`."
        ));
    };
    let read = skate_config::read(&config).map_err(Refusal::Unreadable)?;
    let folder = config.parent().unwrap_or(Path::new("."));
    Ok(format!(
        "`{shown}` isn't in a project: the `skate.toml` above it, in `{}`, claims only the \
         `.sk8` files under its source folder, `{}/`, and a page is named by its file's import \
         path, which starts there. Move the file into that folder, or document a file that's in it.",
        folder.display(),
        read.config.project.source.trim_end_matches('/'),
    ))
}

/// What to say about a file under a project's source folder that isn't
/// one of the files it loads: in a folder starting with `.`.
fn describe_stray(shown: &str, project: &Project) -> String {
    let source = project
        .source_root
        .strip_prefix(&project.root)
        .unwrap_or(&project.source_root)
        .display()
        .to_string();
    let source = if source.is_empty() {
        ".".to_string()
    } else {
        source
    };
    format!(
        "`{shown}` isn't one of its project's files, so it has no import path to name its page \
         by: a project's files are the `.sk8` files under its source folder, `{source}/`, \
         leaving out folders whose names start with `.`. Move the file into that folder, \
         or document a file that's in it."
    )
}

/// The standard-library file `path` would be, by where it is under a
/// `packages/skate/` folder: `@skate.http.status` for
/// `packages/skate/http/status.sk8`.
fn find_std_module(path: &Path) -> Option<String> {
    let path = path.canonicalize().ok()?;
    let folder = path.ancestors().skip(1).find(|folder| {
        folder.file_name().is_some_and(|name| name == "skate")
            && folder
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name == "packages")
    })?;
    let relative = path.strip_prefix(folder).ok()?.to_string_lossy();
    let relative = relative.strip_suffix(".sk8")?;
    Some(format!("@skate.{}", relative.replace(['/', '\\'], ".")))
}

/// Whether `source` has a `//!` comment, which is what makes `make docs`
/// write its page: a file without one keeps its hand-written page.
pub fn has_file_doc(source: &str) -> bool {
    let parse = skate_syntax::parse(source);
    skate_syntax::docs::doc_comments(&parse.syntax_node())
        .iter()
        .any(|comment| matches!(comment.target, skate_syntax::docs::DocTarget::File))
}

/// The standard library with each `(name, path, source)` of `sources`
/// read from `path` instead of the copy built in, its doc comments
/// collected: the program the pages are written from, and those files'
/// ids, in their order.
///
/// # Panics
///
/// When a name isn't a standard-library file's.
fn build_program(sources: &[(&str, &str, &str)]) -> (Program, Vec<FileId>) {
    let mut program = Program::new();
    let mut files = Files::new();
    let mut targets = vec![None; sources.len()];
    for info in &program.infos {
        let given = sources.iter().position(|(name, _, _)| info.module == *name);
        let id = match given {
            Some(at) => {
                let (_, path, source) = sources[at];
                let id = files.add(path, source);
                targets[at] = Some(id);
                id
            }
            None => {
                let file = program.files.get(info.id);
                files.add(file.name.clone(), file.text.clone())
            }
        };
        debug_assert_eq!(id, info.id, "files are added back in their order");
    }
    program.files = files;
    program.std_docs = true;
    let targets = sources
        .iter()
        .zip(targets)
        .map(|((name, _, _), id)| {
            id.unwrap_or_else(|| panic!("`{name}` is a standard-library file"))
        })
        .collect();
    (program, targets)
}

/// What a page is called and where it sits among the pages it links to.
struct Site {
    /// The title: the file's import path.
    title: String,
    import: Import,
    /// Where the file is, as the page's last line says.
    source: String,
    /// The pages beside this one, this one's too, by the import path the
    /// program knows each file by: where each is, without its `.md`
    /// (`http/status`). A link to a file without one is written as code.
    pages: HashMap<String, String>,
    /// The import path code writes for a file the program knows by
    /// another (a package's `index`), by the program's.
    import_paths: HashMap<String, String>,
    /// Whether these are the standard library's pages, some of which are
    /// written by hand.
    std: bool,
}

/// The line below a page's title.
enum Import {
    /// The file can't be imported, and this says why.
    Never(&'static str),
    /// `import <path> [...]`, after `lead` when there's one.
    By { path: String, lead: Option<String> },
}

/// Where a `[Name]` link goes.
enum Target {
    /// A page and heading: `#Redis.call`, `../http.md#Message`.
    Page(String),
    /// Off the site: written as code, the name in full.
    Elsewhere(String),
}

/// Whose heading an id is.
enum Claim {
    /// One of the page's own sections, by its heading.
    Section(&'static str),
    /// An item's, by where its name is.
    Item(Range<usize>),
    /// A heading in a doc comment, by where it is.
    Heading(Range<usize>),
}

/// An item with a heading of its own.
struct Entry<'a> {
    item: &'a Item,
    /// The heading's text: `call` for a `self` function beneath its type,
    /// `Redis.configure` for an associated one, the name otherwise.
    heading: String,
}

impl Entry<'_> {
    /// The heading's id: the item's path in its file.
    fn id(&self) -> String {
        self.item.path.join(".")
    }
}

/// A type, with what's shown beneath it.
struct TypeEntry<'a> {
    item: &'a Item,
    /// Its fields, getters and setters, or its alternatives, exported or
    /// not, in source order.
    members: Vec<&'a Item>,
    /// The associated functions, then the `self` functions.
    functions: Vec<Entry<'a>>,
}

/// Writes one file's page, collecting the problems that stop it.
struct PageWriter<'a> {
    analysis: &'a Analysis,
    docs: &'a FileDocs,
    site: &'a Site,
    /// The title's level.
    top: usize,
    /// Every heading id on the page, with whose heading has it.
    ids: HashMap<String, Claim>,
    problems: Vec<Diagnostic>,
}

impl<'a> PageWriter<'a> {
    fn new(analysis: &'a Analysis, docs: &'a FileDocs, site: &'a Site, top: usize) -> Self {
        PageWriter {
            analysis,
            docs,
            site,
            top,
            ids: HashMap::new(),
            problems: Vec::new(),
        }
    }

    fn write_page(&mut self) -> String {
        let (types, functions) = self.sort_items();
        let (errors, types): (Vec<_>, Vec<_>) =
            types.into_iter().partition(|entry| self.is_error(entry));
        let doc = self.docs.doc.as_ref();
        let parts = doc.map(|doc| split_file_doc(&doc.markdown));
        let has_recipes = parts.as_ref().is_some_and(|p| p.recipes.is_some());
        let mut sections = Vec::new();
        if has_recipes {
            sections.push(RECIPES);
        }
        if !types.is_empty() {
            sections.push(TYPES);
        }
        if !functions.is_empty() {
            sections.push(FUNCTIONS);
        }
        if !errors.is_empty() {
            sections.push(ERRORS);
        }
        for (heading, id) in &sections {
            self.ids.insert(id.to_string(), Claim::Section(heading));
        }
        let mut names: Vec<(String, String)> = Vec::new();
        for entry in types.iter().chain(&errors) {
            self.claim_id(
                &entry.item.path[0],
                Claim::Item(entry.item.name_range.clone()),
            );
            names.push((entry.item.path[0].clone(), entry.item.path[0].clone()));
            for function in &entry.functions {
                self.claim_id(
                    &function.id(),
                    Claim::Item(function.item.name_range.clone()),
                );
                names.push((function.heading.clone(), function.id()));
            }
        }
        for entry in &functions {
            self.claim_id(&entry.id(), Claim::Item(entry.item.name_range.clone()));
            names.push((entry.heading.clone(), entry.id()));
        }

        let mut blocks = vec![format!("{} {}", self.hashes(0), self.site.title)];
        blocks.push(self.write_import());
        if let (Some(doc), Some(parts)) = (doc, &parts)
            && let Some(needs) = &parts.needs
        {
            blocks.push(self.rewrite(doc, needs.clone(), self.top + 2));
        }
        if let (Some(doc), Some(parts)) = (doc, &parts)
            && let Some(first) = &parts.first
        {
            blocks.push(self.rewrite(doc, first.clone(), self.top + 2));
        }
        if !sections.is_empty() {
            let listed: Vec<String> = sections
                .iter()
                .map(|(heading, id)| format!("[{heading}](#{id})"))
                .collect();
            blocks.push(format!("**On this page:** {}", listed.join(" · ")));
        }
        if !names.is_empty() {
            blocks.push(format!("**All names:** {}", list_names(names).join(" · ")));
        }
        if let (Some(doc), Some(parts)) = (doc, &parts) {
            blocks.push(self.rewrite(doc, parts.rest.clone(), self.top + 2));
            if let Some(recipes) = &parts.recipes {
                blocks.push(self.write_section_heading(RECIPES));
                blocks.push(self.rewrite(doc, recipes.clone(), self.top + 2));
            }
        }
        if !types.is_empty() {
            blocks.push(self.write_section_heading(TYPES));
            for entry in &types {
                self.write_type(entry, &mut blocks);
            }
        }
        if !functions.is_empty() {
            blocks.push(self.write_section_heading(FUNCTIONS));
            for entry in &functions {
                self.write_entry(entry, self.top + 2, &mut blocks);
            }
        }
        if !errors.is_empty() {
            blocks.push(self.write_section_heading(ERRORS));
            for entry in &errors {
                self.write_type(entry, &mut blocks);
            }
        }
        blocks.push(format!("Source: `{}`", self.site.source));
        let blocks: Vec<String> = blocks.into_iter().filter(|b| !b.is_empty()).collect();
        format!("{}\n", blocks.join("\n\n"))
    }

    /// The exported items, as types with what goes beneath each, and the
    /// rest.
    fn sort_items(&self) -> (Vec<TypeEntry<'a>>, Vec<Entry<'a>>) {
        let items: Vec<&'a Item> = self.docs.items.iter().collect();
        let mut types: Vec<TypeEntry<'a>> = items
            .iter()
            .filter(|item| item.kind == ItemKind::Type && item.exported)
            .map(|item| TypeEntry {
                item,
                members: Vec::new(),
                functions: Vec::new(),
            })
            .collect();
        let position = |types: &[TypeEntry], name: &str| {
            types.iter().position(|entry| entry.item.path[0] == name)
        };
        let mut selfs: Vec<(usize, Entry<'a>)> = Vec::new();
        let mut functions = Vec::new();
        for item in items {
            let owner = position(&types, &item.path[0]).filter(|_| item.path.len() >= 2);
            match (item.kind, owner) {
                (ItemKind::Type, _) => {}
                (
                    ItemKind::Field | ItemKind::Getter | ItemKind::Setter | ItemKind::Alternative,
                    Some(at),
                ) => types[at].members.push(item),
                _ if !item.exported => {}
                (ItemKind::Associated, Some(at)) if item.path.len() == 2 => {
                    types[at].functions.push(Entry {
                        item,
                        heading: item.path.join("."),
                    });
                }
                // A hook goes beneath the type of its first operand:
                // `@toString(RedisCommand)` beneath `RedisCommand`.
                (ItemKind::Hook, _) => {
                    let operand = item.path[0]
                        .split_once('(')
                        .map(|(_, operands)| operands.split([',', ')']).next().unwrap_or(""))
                        .unwrap_or("");
                    let entry = Entry {
                        item,
                        heading: item.path[0].clone(),
                    };
                    match position(&types, operand) {
                        Some(at) => selfs.push((at, entry)),
                        None => functions.push(entry),
                    }
                }
                (ItemKind::SelfFunction | ItemKind::Property, Some(at)) if item.path.len() == 2 => {
                    selfs.push((
                        at,
                        Entry {
                            item,
                            heading: item.path[1].clone(),
                        },
                    ));
                }
                _ => functions.push(Entry {
                    item,
                    heading: item.path.join("."),
                }),
            }
        }
        for (at, entry) in selfs {
            types[at].functions.push(entry);
        }
        (types, functions)
    }

    /// Whether a type is an error: a record type that extends `Error`, or
    /// a union of them (`RedisError = ConnectError | CommandError`).
    fn is_error(&self, entry: &TypeEntry) -> bool {
        let types = &self.analysis.types;
        let extends_error = |decl: &skate_semantics::types::TypeDecl| {
            decl.ancestors.iter().any(|ancestor| {
                let ancestor = types.decl(*ancestor);
                // `Error` is built in, declared by `@skate.result`.
                ancestor.name == "Error"
                    && self
                        .analysis
                        .docs
                        .files
                        .iter()
                        .any(|f| f.file == ancestor.file && f.module == "@skate.result")
            })
        };
        let name = &entry.item.path[0];
        if let Some((_, decl)) = types
            .decls()
            .find(|(_, decl)| decl.file == self.docs.file && &decl.name == name && !decl.local)
        {
            return extends_error(decl);
        }
        // An alternative is written as a name, which the file declares or
        // imports: a standard-library type's, so every type of that name
        // is looked at.
        let alternatives: Vec<&&Item> = entry
            .members
            .iter()
            .filter(|member| member.kind == ItemKind::Alternative)
            .collect();
        !alternatives.is_empty()
            && alternatives.iter().all(|alternative| {
                let mut named = types
                    .decls()
                    .filter(|(_, decl)| decl.name == alternative.signature && !decl.local)
                    .peekable();
                named.peek().is_some() && named.all(|(_, decl)| extends_error(decl))
            })
    }

    /// Notes that a heading has this id, reporting a second heading that
    /// has it too. The page's sections and its items claim theirs first,
    /// so a second is always a heading in a doc comment.
    fn claim_id(&mut self, id: &str, claim: Claim) {
        let Some(first) = self.ids.get(id) else {
            self.ids.insert(id.to_string(), claim);
            return;
        };
        let (Claim::Heading(range) | Claim::Item(range)) = &claim else {
            unreachable!("a section's id is claimed once");
        };
        let diagnostic = Diagnostic::error(
            "E0771",
            format!(
                "`{id}` is the id of two headings on `{}`'s page",
                self.site.title
            ),
        )
        .primary(self.span(range.clone()), "a second heading with this id");
        let diagnostic = match first {
            Claim::Heading(first) => diagnostic
                .secondary(self.span(first.clone()), "the first")
                .help("give one of them another id"),
            Claim::Item(first) => diagnostic
                .secondary(self.span(first.clone()), "this item's heading has it")
                .help(
                    "give the heading in the doc comment another id: an item's heading has \
                     the item's name as its id",
                ),
            Claim::Section(heading) => diagnostic
                .note(format!("`{id}` is the id of the page's {heading} section."))
                .help("give the heading in the doc comment another id"),
        };
        self.problems.push(diagnostic);
    }

    fn span(&self, range: Range<usize>) -> Span {
        Span {
            file: self.docs.file,
            start: range.start,
            end: range.end,
        }
    }

    /// `#` for the title, shifted by `depth`, stopping at `######`.
    fn hashes(&self, depth: usize) -> String {
        "#".repeat((self.top + depth).min(DEEPEST))
    }

    fn write_section_heading(&self, (heading, id): (&str, &str)) -> String {
        format!("{} {heading} {{#{id}}}", self.hashes(1))
    }

    /// The line that imports the file's names, as the formatter lays it
    /// out, or why there's none.
    fn write_import(&self) -> String {
        let (path, lead) = match &self.site.import {
            Import::Never(why) => return why.to_string(),
            Import::By { path, lead } => (path, lead),
        };
        let names: Vec<&str> = self
            .docs
            .items
            .iter()
            .filter(|item| item.exported && item.path.len() == 1)
            .filter(|item| {
                matches!(
                    item.kind,
                    ItemKind::Type | ItemKind::Function | ItemKind::Constant
                )
            })
            .map(|item| item.path[0].as_str())
            .collect();
        if names.is_empty() {
            return if self.site.std {
                String::new()
            } else {
                "It exports nothing, so no other file can import from it.".to_string()
            };
        }
        let line = format!("import {path} [{}];\n", names.join(", "));
        let line = skate_format::format(&line).unwrap_or(line);
        match lead {
            Some(lead) => format!("{lead}\n\n```sk8\n{line}```"),
            None => format!("```sk8\n{line}```"),
        }
    }

    fn write_type(&mut self, entry: &TypeEntry<'a>, blocks: &mut Vec<String>) {
        let item = entry.item;
        let name = &item.path[0];
        blocks.push(format!("{} {name} {{#{name}}}", self.hashes(2)));
        blocks.push(format!("```sk8\n{}\n```", write_type_signature(entry)));
        if let Some(doc) = &item.doc {
            blocks.push(self.rewrite(doc, 0..doc.markdown.len(), self.top + 3));
        }
        let mut documented = Vec::new();
        for member in entry.members.iter().filter(|m| m.exported) {
            if let Some(doc) = &member.doc {
                let text = self.rewrite(doc, 0..doc.markdown.len(), self.top + 4);
                documented.push(format!(
                    "- `{}`: {}",
                    member.signature,
                    text.replace('\n', "\n  ").replace("\n  \n", "\n\n")
                ));
            }
        }
        if !documented.is_empty() {
            blocks.push(documented.join("\n"));
        }
        for function in &entry.functions {
            self.write_entry(function, self.top + 3, blocks);
        }
    }

    fn write_entry(&mut self, entry: &Entry<'a>, level: usize, blocks: &mut Vec<String>) {
        blocks.push(format!(
            "{} {} {{#{}}}",
            "#".repeat(level.min(DEEPEST)),
            entry.heading,
            entry.id()
        ));
        blocks.push(format!("```sk8\n{}\n```", entry.item.signature));
        if let Some(doc) = &entry.item.doc {
            blocks.push(self.rewrite(doc, 0..doc.markdown.len(), level + 1));
        }
    }

    /// `range` of a doc comment's Markdown as it goes on the page: each
    /// `[Name]` a link to its page and heading, and each heading shifted
    /// so that `#` is a heading of level `base`.
    fn rewrite(&mut self, doc: &DocText, range: Range<usize>, base: usize) -> String {
        let markdown = &doc.markdown;
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        for link in doc
            .links
            .iter()
            .filter(|link| range.start <= link.range.start && link.range.end <= range.end)
        {
            if let Some(written) = self.write_link(doc, link) {
                edits.push((link.range.clone(), written));
            }
        }
        let parser = Parser::new_ext(markdown, Options::ENABLE_HEADING_ATTRIBUTES);
        for (event, at) in parser.into_offset_iter() {
            let Event::Start(Tag::Heading { level, id, .. }) = event else {
                continue;
            };
            if at.start < range.start || at.end > range.end {
                continue;
            }
            let heading = &markdown[at.clone()];
            let line_end = at.start + heading.find('\n').unwrap_or(heading.len());
            let line = &markdown[at.start..line_end];
            match id {
                Some(id) => {
                    let source = doc.source_offset(at.start)..doc.source_offset(line_end);
                    self.claim_id(&id, Claim::Heading(source));
                }
                None => self.report_missing_id(doc, at.start, line_end),
            }
            let hashes = "#".repeat((base + level as usize - 1).min(DEEPEST));
            let indent = line.len() - line.trim_start().len();
            let written = line[indent..].chars().take_while(|&c| c == '#').count();
            if written > 0 {
                let start = at.start + indent;
                edits.push((start..start + written, hashes));
            } else {
                // A heading underlined with `===` or `---`: the same
                // heading written with `#`, its underline dropped.
                edits.push((at.start..at.start, format!("{hashes} ")));
                let text = heading.trim_end();
                if let Some(underline) = text.rfind('\n') {
                    edits.push((at.start + underline..at.start + text.len(), String::new()));
                }
            }
        }
        edits.sort_by_key(|(at, _)| at.start);
        let mut out = String::new();
        let mut from = range.start;
        for (at, text) in edits {
            out.push_str(&markdown[from..at.start]);
            out.push_str(&text);
            from = at.end;
        }
        out.push_str(&markdown[from..range.end]);
        out.trim().to_string()
    }

    /// `[Name]` as a link to its page and heading, or `None` (and the
    /// problem noted) when there's no heading for it.
    fn write_link(&mut self, doc: &DocText, link: &Link) -> Option<String> {
        let at = doc.source_offset(link.range.start + 1);
        let span = self.span(at..doc.source_offset(link.range.end - 1));
        let Some(target) = &link.target else {
            // The checker's own report, which offers the nearest name.
            let found = self
                .analysis
                .lints
                .iter()
                .find(|d| d.code == "L0012" && d.primary_span().is_some_and(|s| s == span));
            let mut diagnostic = found.cloned().unwrap_or_else(|| {
                Diagnostic::error(
                    "L0012",
                    format!(
                        "this doc comment links to `{}`, which names nothing",
                        link.text
                    ),
                )
                .primary(span, "names nothing")
            });
            diagnostic.level = Level::Error;
            self.problems.push(diagnostic);
            return None;
        };
        match self.locate(target) {
            Ok(Target::Page(href)) => {
                // A whole file's link shows what code imports it by.
                let shown = self
                    .find_module(target)
                    .filter(|module| file_id(module) == *target)
                    .map_or(link.text.clone(), |module| self.show_module(module));
                Some(format!("[`{shown}`]({href})"))
            }
            Ok(Target::Elsewhere(name)) => Some(format!("`{name}`")),
            Err(module) => {
                self.problems.push(
                    Diagnostic::error(
                        "L0012",
                        format!(
                            "this doc comment links to `{}`, which `{module}` doesn't export, so \
                             its page has no heading for it",
                            link.text
                        ),
                    )
                    .primary(span, "not exported")
                    .note(
                        "A page shows what its file exports, and a link goes to a heading on one.",
                    )
                    .help(format!(
                        "{}, or write it as code (`` `{}` ``) instead of a link",
                        if self.is_member(target) {
                            "make it public by taking away its `private`"
                        } else {
                            "export it"
                        },
                        link.text
                    )),
                );
                None
            }
        }
    }

    /// Whether `id` names a member of a type: a field, getter, setter or
    /// alternative.
    fn is_member(&self, id: &str) -> bool {
        self.analysis.docs.item(id).is_some_and(|item| {
            matches!(
                item.kind,
                ItemKind::Field | ItemKind::Getter | ItemKind::Setter | ItemKind::Alternative
            )
        })
    }

    /// The file whose item `id` is, or which `id` is, by the import path
    /// the program knows it by: the longest that `id` starts with.
    fn find_module(&self, id: &str) -> Option<&'a str> {
        self.analysis
            .docs
            .files
            .iter()
            .map(|file| file.module.as_str())
            .filter(|module| id.starts_with(&format!("{module}.")))
            .max_by_key(|module| module.len())
    }

    /// The import path code writes for `module`: `@acme.billing` for a
    /// package's `index`, which the program knows as
    /// `@acme.billing.index`.
    fn show_module(&self, module: &str) -> String {
        self.site
            .import_paths
            .get(module)
            .cloned()
            .unwrap_or_else(|| module.to_string())
    }

    /// Where the item `id` names is: `#Redis.call` on this page,
    /// `http.md#Message.setHeader` on another's, or off the site, as its
    /// name in full. A member of a type is shown in its type's signature,
    /// so it's found at its type. `Err` with its file when that file
    /// doesn't export it.
    fn locate(&self, id: &str) -> Result<Target, String> {
        let module = self.find_module(id).ok_or_else(|| id.to_string())?;
        let page = self.site.pages.get(module).map(|page| self.find_page(page));
        if id == file_id(module) {
            return Ok(match page {
                Some(page) => Target::Page(page),
                None => Target::Elsewhere(self.show_module(module)),
            });
        }
        let item = self
            .analysis
            .docs
            .item(id)
            .filter(|item| item.exported)
            .ok_or_else(|| self.show_module(module))?;
        let anchor = match item.kind {
            ItemKind::Field | ItemKind::Getter | ItemKind::Setter | ItemKind::Alternative => {
                item.path[0].clone()
            }
            _ => item.path.join("."),
        };
        let Some(page) = page else {
            let rest = &id[module.len()..];
            return Ok(Target::Elsewhere(format!(
                "{}{rest}",
                self.show_module(module)
            )));
        };
        if module == self.docs.module {
            Ok(Target::Page(format!("#{anchor}")))
        } else if !self.site.std || self.is_written(module) {
            Ok(Target::Page(format!("{page}#{anchor}")))
        } else {
            Ok(Target::Page(page))
        }
    }

    /// The page at `there` (`http/status`), from this page's folder:
    /// `redis.md` beside it, `http/status.md` below it, `../http.md`
    /// above.
    fn find_page(&self, there: &str) -> String {
        let here = self
            .site
            .pages
            .get(&self.docs.module)
            .map_or("", String::as_str);
        let mut folder: Vec<&str> = here.split('/').collect();
        folder.pop();
        let target: Vec<&str> = there.split('/').collect();
        let shared = folder
            .iter()
            .zip(&target)
            .take_while(|(a, b)| a == b)
            .count()
            .min(target.len() - 1);
        let mut parts: Vec<&str> = vec![".."; folder.len() - shared];
        parts.extend(&target[shared..]);
        format!("{}.md", parts.join("/"))
    }

    /// Whether `skate doc` writes the page of the std file `module`: it
    /// does for a file with a `//!` comment. A page written by hand
    /// doesn't have an item's heading ids, so a link to its item goes to
    /// the page, and to the heading once the file has its `//!` and its
    /// page is written again.
    fn is_written(&self, module: &str) -> bool {
        self.analysis
            .docs
            .files
            .iter()
            .any(|file| file.module == module && file.doc.is_some())
    }

    /// E0770: a heading in a doc comment written without an id.
    fn report_missing_id(&mut self, doc: &DocText, start: usize, end: usize) {
        let line = doc.markdown[start..end].trim();
        let text = line.trim_start_matches('#').trim();
        let id = write_id(text);
        let span = self.span(doc.source_offset(start)..doc.source_offset(end));
        let at = self.span(span.end..span.end);
        self.problems.push(
            Diagnostic::error(
                "E0770",
                format!("the heading `{text}` has no id, so nothing can link to it"),
            )
            .primary(span, "needs an id")
            .note(
                "Every heading on a page ends with an id, `{#id}`. Links and the contents use \
                 the id, so they still find the heading when its words change.",
            )
            .suggest(
                format!("give it one: `{text} {{#{id}}}`"),
                [Edit::insert(at, format!(" {{#{id}}}"))],
                Applicability::NeedsReview,
            ),
        );
    }
}

/// A type's signature as its page shows it: a record's members one to a
/// line, with `…` for those its file keeps private.
fn write_type_signature(entry: &TypeEntry) -> String {
    let signature = &entry.item.signature;
    let Some(header) = signature.strip_suffix("{ … }") else {
        return signature.clone();
    };
    let shown: Vec<&&Item> = entry
        .members
        .iter()
        .filter(|m| m.kind != ItemKind::Alternative && m.exported)
        .collect();
    if shown.is_empty() {
        return signature.clone();
    }
    let mut out = format!("{header}{{\n");
    for member in &shown {
        out.push_str(&format!("    {},\n", member.signature));
    }
    if shown.len() < entry.members.len() {
        out.push_str("    …\n");
    }
    out.push('}');
    out
}

/// The list of every name on the page, alphabetical, each a link to its
/// heading. A name two headings share says whose each is: `call (Redis)`.
fn list_names(mut names: Vec<(String, String)>) -> Vec<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for (label, _) in &names {
        *counts.entry(label.clone()).or_default() += 1;
    }
    names.sort();
    names
        .iter()
        .map(|(label, id)| {
            let owner = id.rsplit_once('.').map(|(owner, _)| owner);
            match owner {
                Some(owner) if counts[label] > 1 => format!("[`{label}` ({owner})](#{id})"),
                _ => format!("[`{label}`](#{id})"),
            }
        })
        .collect()
}

/// An id for a heading from its words: lowercase, joined by `-`.
fn write_id(text: &str) -> String {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    words.join("-")
}

/// The parts of a `//!` comment's Markdown.
struct FileDocParts {
    /// Its first block, when that's a paragraph.
    first: Option<Range<usize>>,
    /// Its second block, when the first is a paragraph and this one is a
    /// paragraph beginning `Needs `: the grants the file needs.
    needs: Option<Range<usize>>,
    /// The rest, up to its first heading.
    rest: Range<usize>,
    /// From its first heading on.
    recipes: Option<Range<usize>>,
}

fn split_file_doc(markdown: &str) -> FileDocParts {
    let mut first = None;
    let mut needs = None;
    let mut heading = None;
    let mut depth = 0usize;
    let mut blocks = 0usize;
    let parser = Parser::new_ext(markdown, Options::ENABLE_HEADING_ATTRIBUTES);
    for (event, at) in parser.into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0 {
                    blocks += 1;
                    if matches!(tag, Tag::Heading { .. }) {
                        heading = Some(at.start);
                        break;
                    }
                    if blocks == 1 && matches!(tag, Tag::Paragraph) {
                        first = Some(at.clone());
                    }
                    if blocks == 2
                        && first.is_some()
                        && matches!(tag, Tag::Paragraph)
                        && markdown[at.clone()].starts_with("Needs ")
                    {
                        needs = Some(at.clone());
                    }
                }
                depth += 1;
            }
            Event::End(_) => depth = depth.saturating_sub(1),
            _ if depth == 0 => blocks += 1,
            _ => {}
        }
    }
    let end = heading.unwrap_or(markdown.len());
    let start = needs
        .as_ref()
        .or(first.as_ref())
        .map_or(0, |block| block.end);
    FileDocParts {
        first,
        needs,
        rest: start..end.max(start),
        recipes: heading.map(|at| at..markdown.len()),
    }
}
