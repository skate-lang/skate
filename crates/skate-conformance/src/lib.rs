//! The conformance corpus: one directory per language feature in
//! `corpus/features`, each run through every stage of the pipeline.
//!
//! A feature is only as good as the stage it reaches. Parsing a form
//! says nothing about whether the checker understands it, and checking
//! it says nothing about whether it runs, so each case goes through all
//! four stages and the stages read the same program:
//!
//! 1. **parse** — the tree, snapshotted;
//! 2. **check** — no diagnostics (or the expected one), and the IR,
//!    snapshotted;
//! 3. **compile** — the bytecode, verified and snapshotted;
//! 4. **run** — `main`'s result, compared against the value the case
//!    declares.
//!
//! The declared result is the point: a snapshot shows that behaviour
//! hasn't changed, not that it was ever right, so what a feature should
//! produce is written by hand in the case and compared, never blessed.
//!
//! Each case also names the part of the documentation it proves, so
//! renaming a section or describing a feature nothing covers shows up
//! here rather than going unnoticed.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use skate_diagnostics::Level;
use skate_semantics::{Analysis, Program, Project, analyze};

/// What a case says should happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expect {
    /// `main` runs and its result renders as this text.
    Value(String),
    /// The checker reports this code, and the program isn't run.
    Error(String),
    /// The program checks, compiles and starts to load, and a check that
    /// can only run as it loads refuses it with this code (`finish`'s
    /// E0692 for a route table's conflicts): `main` never runs.
    Refused(String),
}

/// One case: a project, the feature it covers, and what it should do.
pub struct Case {
    /// `record_spread`, or `record_spread/rejects/subtype` for a case
    /// about code the language turns down.
    pub name: String,
    /// The project's folder, which holds a `skate.toml` only when the
    /// case is about its settings (see [`list_case_folders`]).
    pub directory: PathBuf,
    pub source: PathBuf,
    /// The feature in words, for a failure to name.
    pub feature: String,
    /// The parts of the documentation this case proves.
    pub describes: Vec<String>,
    pub expect: Expect,
}

impl Case {
    /// Whether the code this case turns down is turned down by the
    /// parser rather than the checker.
    pub fn rejects_at_parse(&self) -> bool {
        match &self.expect {
            Expect::Error(code) => code.starts_with("E00") || code.starts_with("E01"),
            Expect::Value(_) | Expect::Refused(_) => false,
        }
    }
}

/// The repository root, from this crate's manifest.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every case in `corpus/features`, by name: a feature's own directory,
/// then the `rejects/` cases beside it.
pub fn list_cases() -> Vec<Case> {
    let features = root().join("corpus/features");
    let mut cases: Vec<Case> = list_case_folders(&features)
        .into_iter()
        .map(|directory| read_case(&features, directory))
        .collect();
    cases.sort_by(|a, b| a.name.cmp(&b.name));
    cases
}

/// Every project folder under `dir`, sorted: each folder holding a
/// `skate.toml` or a `src/index.sk8`. A case leaves `skate.toml` out
/// unless it's about what the file says, and its harness loads it with
/// [`Project::load_case`], as if the file named only this Skate's
/// version; so the folder, not the file, is what marks a case. A case's
/// `packages/` folder holds the libraries it depends on by path, each
/// with a `skate.toml` of its own, which are part of the case and not
/// cases.
pub fn list_case_folders(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let case = dir.join("skate.toml").is_file() || dir.join("src/index.sk8").is_file();
        if case {
            found.push(dir.clone());
        }
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            // A project's own code holds no other project, nor do the
            // packages a case depends on.
            let held = path
                .file_name()
                .is_some_and(|name| name == "src" || (case && name == "packages"));
            if path.is_dir() && !held {
                stack.push(path);
            }
        }
    }
    found.sort();
    found
}

fn read_case(features: &Path, directory: PathBuf) -> Case {
    let name = directory
        .strip_prefix(features)
        .unwrap_or(&directory)
        .to_string_lossy()
        .replace('\\', "/");
    let source = directory.join("src/index.sk8");
    let text = std::fs::read_to_string(&source)
        .unwrap_or_else(|error| panic!("{}: {error}", source.display()));
    let header = Header::read(&text)
        .unwrap_or_else(|problem| panic!("{}: {problem}\n{HEADER_FORM}", source.display()));
    Case {
        name,
        directory,
        source,
        feature: header.feature,
        describes: header.describes,
        expect: header.expect,
    }
}

/// The header every case opens with, shown when one is wrong.
pub const HEADER_FORM: &str = "\nEvery case opens with a header:\n\n\
    // feature: a short name for what this proves\n\
    // describes: \"language/records\", \"language/records#field-defaults\" or \"@skate.redis.sk8\": a page, section or std file of the docs (several are fine)\n\
    // expect: the text `main`'s result renders as, `error E0123`, or `refused E0123`\n";

struct Header {
    feature: String,
    describes: Vec<String>,
    expect: Expect,
}

impl Header {
    /// Reads the `//` lines a case opens with. Anything missing or
    /// unknown is a mistake in the case, not something to skip: a case
    /// that doesn't say what it proves proves nothing.
    fn read(text: &str) -> Result<Header, String> {
        let mut feature = None;
        let mut describes = Vec::new();
        let mut expect = None;
        // A `#!` line comes first in a script that has one; the header
        // follows it.
        let mut lines = text.lines().peekable();
        lines.next_if(|line| line.starts_with("#!"));
        for line in lines {
            let Some(comment) = line.strip_prefix("//") else {
                break;
            };
            let comment = comment.trim();
            let Some((key, value)) = comment.split_once(':') else {
                continue;
            };
            let value = value.trim().to_string();
            match key.trim() {
                "feature" => feature = Some(value),
                "describes" => describes.extend(find_quoted(&value)),
                "expect" => expect = Some(value),
                _ => {}
            }
        }
        let feature = feature.ok_or("no `// feature:` line")?;
        if feature.is_empty() {
            return Err("the `// feature:` line is empty".to_string());
        }
        if describes.is_empty() {
            return Err("no quoted id on the `// describes:` line".to_string());
        }
        let expect = expect.ok_or("no `// expect:` line")?;
        let expect = if let Some(code) = expect.strip_prefix("error ") {
            Expect::Error(code.trim().to_string())
        } else if let Some(code) = expect.strip_prefix("refused ") {
            Expect::Refused(code.trim().to_string())
        } else if expect.is_empty() {
            return Err("the `// expect:` line is empty".to_string());
        } else {
            Expect::Value(expect)
        };
        Ok(Header {
            feature,
            describes,
            expect,
        })
    }
}

/// The double-quoted parts of a line.
fn find_quoted(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('"') {
        rest = &rest[open + 1..];
        match rest.find('"') {
            Some(close) => {
                found.push(rest[..close].to_string());
                rest = &rest[close + 1..];
            }
            None => break,
        }
    }
    found
}

/// The current version's documentation, `docs/<minor>/`: the folder for
/// the workspace version's minor. Code that reads the folder finds it
/// here rather than naming it, so a release doesn't have to move it.
pub fn find_docs() -> PathBuf {
    root().join("docs").join(read_docs_version())
}

/// The workspace version's minor, `0.3` for 0.3.0, which names the
/// current version's documentation.
pub fn read_docs_version() -> &'static str {
    let version = env!("CARGO_PKG_VERSION");
    version.rsplit_once('.').map_or(version, |(minor, _)| minor)
}

/// The manifest, `contents.toml`: the parts of the documentation in
/// order, each with groups of pages. It's written by hand, since only a
/// person can say what order a reader wants.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contents {
    /// The version, `0.3`, matching the folder it's in.
    pub skate: String,
    /// The day the version was released, `'2026-11-25'`, which `make
    /// release` writes; absent from the version `main` carries. Read as
    /// any value, so a date written unquoted is the docs check's to
    /// explain, not a parse error here.
    #[serde(default)]
    pub released: Option<toml::Value>,
    /// The page before every part.
    pub introduction: String,
    /// Pages with their place in the contents that aren't written yet.
    #[serde(default)]
    pub unwritten: Vec<String>,
    pub parts: Vec<Part>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub id: String,
    pub title: String,
    /// Read in order, page after page.
    #[serde(default)]
    pub sequence: bool,
    pub groups: Vec<Group>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    #[serde(default)]
    pub title: Option<String>,
    /// Read in order, page after page, as a part can be.
    #[serde(default)]
    pub sequence: bool,
    pub pages: Vec<String>,
}

impl Contents {
    /// Every page it lists, written or not, in the order a reader meets
    /// them: the introduction, then each part's.
    pub fn list_pages(&self) -> Vec<&str> {
        let mut pages = vec![self.introduction.as_str()];
        for part in &self.parts {
            for group in &part.groups {
                pages.extend(group.pages.iter().map(String::as_str));
            }
        }
        pages
    }

    /// The pages read in order, page after page: every page of a part
    /// marked `sequence`, and of a group marked so.
    pub fn list_sequence_pages(&self) -> Vec<&str> {
        let mut pages = Vec::new();
        for part in &self.parts {
            for group in &part.groups {
                if part.sequence || group.sequence {
                    pages.extend(group.pages.iter().map(String::as_str));
                }
            }
        }
        pages
    }

    /// Whether `page` has its place here but isn't written yet.
    pub fn is_unwritten(&self, page: &str) -> bool {
        self.unwritten.iter().any(|unwritten| unwritten == page)
    }
}

/// The current version's manifest.
pub fn read_contents() -> Contents {
    let path = find_docs().join("contents.toml");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    toml::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// One hand-written page of the current version's documentation.
pub struct Page {
    /// Its path under the version's folder without `.md`:
    /// `language/records`, what a link or a `// describes:` line names.
    pub id: String,
    pub path: PathBuf,
    pub text: String,
}

/// One heading of a page, outside its code blocks.
pub struct Heading {
    /// 1-based.
    pub line: usize,
    /// 1 for the page's title.
    pub level: usize,
    pub text: String,
    /// What `{#id}` at its end says.
    pub id: Option<String>,
}

impl Page {
    /// The page's headings, in order. A `#` line in a code block is code,
    /// not a heading.
    pub fn list_headings(&self) -> Vec<Heading> {
        let mut headings = Vec::new();
        let mut fenced = false;
        for (number, line) in self.text.lines().enumerate() {
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
                continue;
            }
            let level = line.chars().take_while(|&c| c == '#').count();
            if fenced || level == 0 || !line[level..].starts_with(' ') {
                continue;
            }
            let rest = line[level..].trim();
            let (text, id) = match rest.strip_suffix('}').and_then(|r| r.rsplit_once(" {#")) {
                Some((text, id)) => (text.to_string(), Some(id.to_string())),
                None => (rest.to_string(), None),
            };
            headings.push(Heading {
                line: number + 1,
                level,
                text,
                id,
            });
        }
        headings
    }
}

/// A standard-library file whose page `skate doc` writes: one with a
/// `//!` comment. Its page is `docs/<minor>/std/<file>.md`, and has to
/// be what `skate doc` writes from the file now.
pub struct GeneratedPage {
    /// Its import path, `@skate.toml`.
    pub module: &'static str,
    /// Its page's id, `std/toml`.
    pub page: String,
    /// Its source, from the repository root: `packages/skate/toml.sk8`.
    pub source: String,
}

/// Every standard-library file with a `//!` comment, whose page `make
/// docs` writes; a file without one keeps its hand-written page. Read
/// from the files on disk, as `make docs` reads them.
pub fn list_generated_pages() -> Vec<GeneratedPage> {
    skate_semantics::STD_FILES
        .iter()
        .filter_map(|(module, _)| {
            let file = skate_semantics::locate_std_file(module)?;
            let source = format!("packages/skate/{file}.sk8");
            let text = std::fs::read_to_string(root().join(&source))
                .unwrap_or_else(|error| panic!("{source}: {error}"));
            skate_doc::has_file_doc(&text).then(|| GeneratedPage {
                module,
                page: format!("std/{file}"),
                source,
            })
        })
        .collect()
}

/// Every page the manifest lists that is written, in its order.
pub fn read_pages() -> Vec<Page> {
    let contents = read_contents();
    let folder = find_docs();
    contents
        .list_pages()
        .into_iter()
        .filter(|id| !contents.is_unwritten(id))
        .map(|id| {
            let path = folder.join(format!("{id}.md"));
            let text = std::fs::read_to_string(&path).unwrap_or_else(|error| {
                panic!("{}, which contents.toml lists: {error}", path.display())
            });
            Page {
                id: id.to_string(),
                path,
                text,
            }
        })
        .collect()
}

/// Every `.md` file under the version's folder, by page id, whether the
/// manifest lists it or not.
pub fn list_page_files() -> Vec<String> {
    let folder = find_docs();
    let mut ids = Vec::new();
    let mut stack = vec![folder.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|extension| extension == "md") {
                let id = path
                    .strip_prefix(&folder)
                    .unwrap_or(&path)
                    .with_extension("");
                ids.push(id.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    ids.sort();
    ids
}

/// What a case's `// describes:` line may name: every written page
/// (`language/records`), every heading id on one
/// (`language/records#field-defaults`), and every standard-library file
/// by its id (`@skate.redis.sk8`), whose page may be hand-written today
/// and generated tomorrow at the same address.
pub fn list_documented_ids() -> Vec<String> {
    let mut ids = Vec::new();
    for page in read_pages() {
        ids.push(page.id.clone());
        for heading in page.list_headings() {
            if let Some(id) = heading.id {
                ids.push(format!("{}#{id}", page.id));
            }
        }
    }
    ids.extend(
        skate_semantics::STD_FILES
            .iter()
            .map(|(name, _)| skate_semantics::docs::file_id(name)),
    );
    ids
}

/// Stage 1: the tree the case parses to. A case parses cleanly unless it
/// is about a form the parser itself turns down, which the expected code
/// says (`E00xx` and `E01xx` are the parser's).
pub fn parse_tree(case: &Case) -> String {
    let text = std::fs::read_to_string(&case.source).expect("the case's source");
    let parsed = skate_syntax::parse(&text);
    if !case.rejects_at_parse() {
        assert!(
            parsed.errors().is_empty(),
            "{}: should parse cleanly, got {:#?}",
            case.name,
            parsed.errors()
        );
    }
    parsed.debug_tree_without_ranges()
}

/// Stage 2: the program, checked.
pub fn analyse_case(case: &Case) -> (Program, Analysis) {
    let project = Project::load_case(&case.directory)
        .unwrap_or_else(|error| panic!("{}: {error}", case.name));
    let program = Program::load(&project).unwrap_or_else(|error| panic!("{}: {error}", case.name));
    let analysis = analyze(&program);
    (program, analysis)
}

/// Everything wrong with the project, from both stages, the way `skate
/// check` gathers it: the parser's diagnostics and the checker's.
pub fn gather_problems(
    program: &Program,
    analysis: &Analysis,
) -> Vec<skate_diagnostics::Diagnostic> {
    let mut problems: Vec<skate_diagnostics::Diagnostic> = Vec::new();
    for info in program.infos.iter().filter(|info| !info.is_std) {
        let text = &program.files.get(info.id).text;
        problems.extend(skate_syntax::parse(text).to_diagnostics(info.id));
    }
    problems.extend(analysis.diagnostics.iter().cloned());
    problems.retain(|d| d.level != Level::Notice);
    problems
}

/// The project's own problems, rendered as a person reads them.
pub fn render_errors(program: &Program, analysis: &Analysis) -> String {
    skate_diagnostics::render_human(&gather_problems(program, analysis), &program.files, false)
}

/// The codes reported, in order.
pub fn list_codes(program: &Program, analysis: &Analysis) -> Vec<String> {
    gather_problems(program, analysis)
        .into_iter()
        .map(|d| d.code)
        .collect()
}

/// Stage 2's lowering: the IR of the case's own files.
///
/// The standard library's dispatch tables are left out: they belong to
/// every program equally, so keeping them would churn every case's
/// snapshot whenever the standard library changes.
pub fn render_ir(program: &Program, analysis: &Analysis) -> String {
    let text = skate_semantics::ir::pretty_files(&analysis.module, &analysis.types, &|file| {
        !program.info(file).is_std
    });
    let own: Vec<&str> = text
        .lines()
        .skip_while(|line| line.starts_with("dispatch ") || line.is_empty())
        .collect();
    own.join("\n")
}

/// Stage 3: the bytecode of the case's own files, verified.
pub fn render_bytecode(case: &Case, program: &Program, analysis: &Analysis) -> String {
    let code = skate_compile::compile(program, analysis, &skate_compile::Options::default());
    render_code(case, program, &code)
}

/// [`render_bytecode`] for code already compiled from `program`.
pub fn render_code(case: &Case, program: &Program, code: &skate_bytecode::Code) -> String {
    if let Err(error) = skate_bytecode::verify(code) {
        panic!(
            "{}: the bytecode doesn't verify: {error}\n\n{}",
            case.name,
            skate_bytecode::disassemble(code)
        );
    }
    let std: Vec<String> = program
        .infos
        .iter()
        .filter(|info| info.is_std)
        .map(|info| program.files.get(info.id).name.clone())
        .collect();
    let keep = |file: u32| !std.contains(&code.files[file as usize]);
    skate_bytecode::disassemble_files(code, &keep)
}

/// Stage 4: `main`'s result, rendered. Runs on a worker's stack, since a
/// native calling back into Skate nests the interpreter loop.
pub fn run(case: &Case) -> Result<String, String> {
    run_project(&case.directory)
}

/// Stage 4 for a project that isn't a corpus case, in `folder`: the
/// generated cells of the check-vs-run sweep, which exist for one run
/// and are gone.
pub fn run_project(folder: &Path) -> Result<String, String> {
    run_on_a_worker(folder, None)
}

/// Stage 4 from the program stage 2 checked, `whole` as
/// [`analyse_case`] read it and `analysis` what checking it found, so
/// the project isn't checked a second time to run it. It runs what
/// [`run_project`] would: `skate_program::compile_analysed` checks the
/// program again only when the build it makes would leave some of
/// `whole` out.
pub fn run_analysed(folder: &Path, whole: Program, analysis: Analysis) -> Result<String, String> {
    run_on_a_worker(folder, Some((whole, analysis)))
}

/// Runs `main` from the project in `folder`, compiled from `checked`
/// when it's given and from the source otherwise.
///
/// A big stack because the VM recurses on the program's own calls, and
/// its own thread because a trap here must not take the test process
/// with it -- the sweep's whole job is to meet traps and report them.
fn run_on_a_worker(folder: &Path, checked: Option<(Program, Analysis)>) -> Result<String, String> {
    let folder = folder.to_path_buf();
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let limits = skate_vm::Limits::default().enable_checks();
            let project = Project::load_case(&folder).map_err(|error| error.to_string())?;
            // Under `development`'s parameters, as `skate test` runs.
            let parameters = skate_program::development_parameters(&project)?;
            skate_std::set_destinations(skate_program::development_destinations(&project)?, true);
            skate_std::set_files(skate_program::development_files(&project)?, true);
            skate_std::set_commands(skate_program::development_commands(&project)?, true);
            skate_std::set_profile("development", true);
            skate_std::set_trusted_origins(
                &skate_program::development_trusted_origins(&project)?,
                true,
            );
            let profile = skate_program::development_profile(&project)?;
            skate_std::set_resource_origins(&profile.resource_origins, true);
            skate_std::timers::set_maximum(profile.timers.maximum, true);
            skate_std::allow_limits(skate_std::AllowedLimits::of(&profile.limits), true);
            skate_std::websocket::set_settings(profile.websockets, true);
            skate_std::event_stream::set_settings(profile.event_streams, true);
            skate_std::channel::set_limits(
                skate_std::channel::Limits::of(&profile.subscriptions),
                true,
            );
            skate_std::timers::own_version_here();
            let loaded = match checked {
                None => skate_program::load_with(
                    &project,
                    skate_std::natives(),
                    limits,
                    &parameters,
                    skate_program::Tests::Include,
                ),
                Some((whole, analysis)) => skate_program::compile_analysed(
                    &project,
                    whole,
                    &analysis,
                    skate_program::Tests::Include,
                )
                .and_then(|(compiled, program)| {
                    skate_program::load_compiled(
                        compiled,
                        Some(program),
                        skate_std::natives(),
                        limits,
                        &parameters,
                        project.root.clone(),
                    )
                }),
            }
            .map_err(|error| error.to_string())?;
            loaded.limit_shared_here(&profile);
            let main = loaded
                .entry_function("main")
                .ok_or("no `main` in src/index.sk8")?;
            let mut run = loaded.run(limits);
            // Kept rather than written, so a case reads its own entries
            // with `readLog()` and its expectation says what they were.
            run.vm_mut()
                .set_logging(skate_vm::Logging::Capture(Vec::new()));
            // What it writes to standard output and error is kept too,
            // and follows the result in the expectation, so a case that
            // prints says exactly what, in order.
            skate_std::io::capture();
            let value = run.call(main, Vec::new());
            let written = skate_std::io::captured();
            let mut result = run.render(&value.map_err(|trap| trap.to_string())?);
            for (stream, bytes) in [("stdout", &written.stdout), ("stderr", &written.stderr)] {
                if !bytes.is_empty() {
                    result.push_str(&format!(" {stream}: {:?}", String::from_utf8_lossy(bytes)));
                }
            }
            Ok(result)
        })
        .expect("a thread")
        .join()
        .expect("the run finished")
}

/// `each` over `items`, on as many threads as there are cores, in the
/// items' order: `None` where it panicked. Checking a case means
/// checking the whole standard library with it, so a loop over the
/// corpus on one core is what holds the suite up.
///
/// Scoped threads rather than `rayon`'s pool, because a thread takes
/// the test's captured output when it is spawned: a pool's threads keep
/// that of whichever test started them, so a panic message would land
/// in another test's output, or nowhere.
pub fn run_on_every_core<T: Sync, U: Send>(
    items: &[T],
    each: impl Fn(&T) -> U + Sync,
) -> Vec<Option<U>> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let slots: Vec<Mutex<Option<U>>> = items.iter().map(|_| Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(items.len());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else {
                        break;
                    };
                    let value =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| each(item)));
                    *slots[index].lock().unwrap_or_else(|e| e.into_inner()) = value.ok();
                }
            });
        }
    });
    slots
        .into_iter()
        .map(|slot| slot.into_inner().unwrap_or_else(|e| e.into_inner()))
        .collect()
}

/// A reminder of which cases cover a stage, for a report.
pub fn summarise_cases(cases: &[Case]) -> String {
    let mut text = String::new();
    for case in cases {
        let expect = match &case.expect {
            Expect::Value(value) => value.clone(),
            Expect::Error(code) => format!("error {code}"),
            Expect::Refused(code) => format!("refused {code}"),
        };
        let _ = writeln!(text, "{}: {} -> {expect}", case.name, case.feature);
    }
    text
}

// ---- coverage ----

/// Every project in the repository that a stage can be measured over,
/// grouped by the corpus it belongs to: a project's folder, or a `.sk8`
/// file of `corpus/ok`, which has no projects. Coverage is only
/// meaningful across corpora: a form can be thoroughly parsed and never
/// run, which is how four decided features shipped unrunnable.
pub fn list_corpora() -> Vec<(&'static str, Vec<PathBuf>)> {
    let root = root();
    let mut found = Vec::new();
    let files = std::fs::read_dir(root.join("corpus/ok"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "sk8"));
    let mut files: Vec<PathBuf> = files.collect();
    files.sort();
    found.push(("parse", files));
    for (name, dir) in [
        ("check", "corpus/semantic/ok"),
        ("run", "corpus/vm/ok"),
        ("features", "corpus/features"),
    ] {
        // A rejection is parsed and checked, never run, and a refused
        // case is compiled but stops as it loads, so neither can honour
        // what the `features` gate promises: that a kind a case reaches
        // is parsed, checked, compiled, *and* executed. Counting one
        // would let a waiver go stale on a case that never runs.
        let features = root.join(dir);
        let folders = list_case_folders(&features)
            .into_iter()
            .filter(|path| {
                dir != "corpus/features"
                    || matches!(read_case(&features, path.clone()).expect, Expect::Value(_))
                        && !path
                            .components()
                            .any(|c| c.as_os_str() == std::ffi::OsStr::new("rejects"))
            })
            .collect();
        found.push((name, folders));
    }
    found
}

/// The node kinds a file's tree contains.
pub fn list_node_kinds(text: &str) -> std::collections::BTreeSet<&'static str> {
    fn walk(node: &skate_syntax::SyntaxNode, seen: &mut std::collections::BTreeSet<&'static str>) {
        if let Some(name) = find_kind_name(node.kind()) {
            seen.insert(name);
        }
        for child in node.children() {
            walk(&child, seen);
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    walk(&skate_syntax::parse(text).syntax_node(), &mut seen);
    seen
}

/// A node kind's name, from the grammar's own table.
pub fn find_kind_name(kind: skate_syntax::SyntaxKind) -> Option<&'static str> {
    NODE_NAMES
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, name)| *name)
}

/// Every node kind with its name, built once from the generated table.
static NODE_NAMES: std::sync::LazyLock<Vec<(skate_syntax::SyntaxKind, &'static str)>> =
    std::sync::LazyLock::new(|| {
        skate_syntax::SyntaxKind::NODES
            .iter()
            .map(|&kind| (kind, &*Box::leak(format!("{kind:?}").into_boxed_str())))
            .collect()
    });

/// The instruction names a compiled project contains, for the project's
/// own files: an instruction the compiler never emits is a gap.
pub fn list_emitted_ops(
    program: &Program,
    analysis: &Analysis,
) -> std::collections::BTreeSet<String> {
    let code = skate_compile::compile(program, analysis, &skate_compile::Options::default());
    let std: Vec<String> = program
        .infos
        .iter()
        .filter(|info| info.is_std)
        .map(|info| program.files.get(info.id).name.clone())
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    for function in &code.functions {
        let file = code.files.get(function.file as usize);
        if file.is_some_and(|name| std.contains(name)) {
            continue;
        }
        for op in &function.ops {
            seen.insert(op.name().to_string());
        }
    }
    seen
}

/// The IR nodes a checked program's own code lowers to, by the names
/// [`list_ir_node_names`] lists: every node of every function outside
/// the standard library that a backend runs, so not a poisoned one.
pub fn list_ir_nodes(
    program: &Program,
    analysis: &Analysis,
) -> std::collections::BTreeSet<&'static str> {
    let mut seen = std::collections::BTreeSet::new();
    for function in &analysis.module.functions {
        if !program.info(function.file).is_std && !function.poisoned {
            ir_nodes::block(&function.body, &mut seen);
        }
    }
    seen
}

/// Every form of IR node a program can lower to, each once.
///
/// The list is the exhaustive matches in `ir_nodes` that name the
/// forms, not a copy of them, so a variant added to the IR fails to
/// compile there until it's named, and is then a form the corpus has to
/// reach. A variant the compiler emits two ways (`return` with and
/// without a value) is two forms, and the IR's `If` is one form as a
/// statement and another as a value.
pub fn list_ir_node_names() -> Vec<&'static str> {
    ir_nodes::ALL.iter().copied().flatten().copied().collect()
}

/// The forms no run can reach, by what they are: [`list_ir_nodes`]
/// leaves out the poisoned functions they're confined to.
pub const UNRUNNABLE_IR_NODES: &[&str] = &["ExprKind::Error"];

mod ir_nodes {
    use skate_semantics::ir::{
        Block, Const, Expr, ExprKind, Place, PrimOp, SqlPart, Stmt, TemplatePart, Test,
    };
    use std::collections::BTreeSet;

    /// For each IR enum, a function naming a node's form, and the list of
    /// every name it gives: one match is both, so they can't drift.
    macro_rules! name_forms {
        ($( fn $name:ident($ty:ty) -> $all:ident { $($form:pat => $text:literal,)* } )*) => {
            $(
                const $all: &[&str] = &[$($text,)*];
                fn $name(node: &$ty) -> &'static str {
                    match node {
                        $($form => $text,)*
                    }
                }
            )*
            pub(super) const ALL: &[&[&str]] = &[$($all,)*];
        };
    }

    name_forms! {
        fn name_stmt(Stmt) -> STMTS {
            Stmt::Let(..) => "Stmt::Let",
            Stmt::Assign(..) => "Stmt::Assign",
            Stmt::Expr(_) => "Stmt::Expr",
            Stmt::If(..) => "Stmt::If",
            Stmt::Loop(_) => "Stmt::Loop",
            Stmt::Break => "Stmt::Break",
            Stmt::Continue => "Stmt::Continue",
            Stmt::Return(None) => "Stmt::Return",
            Stmt::Return(Some(_)) => "Stmt::Return(value)",
            Stmt::Defer(_) => "Stmt::Defer",
        }
        fn name_place(Place) -> PLACES {
            Place::Local(_) => "Place::Local",
            Place::Field(..) => "Place::Field",
            Place::Index(..) => "Place::Index",
        }
        fn name_expr(ExprKind) -> EXPRS {
            ExprKind::Const(_) => "ExprKind::Const",
            ExprKind::Null => "ExprKind::Null",
            ExprKind::Local(_) => "ExprKind::Local",
            ExprKind::Global(_) => "ExprKind::Global",
            ExprKind::Function(_) => "ExprKind::Function",
            ExprKind::MakeRecord { .. } => "ExprKind::MakeRecord",
            ExprKind::GetField(..) => "ExprKind::GetField",
            ExprKind::MakeArray(_) => "ExprKind::MakeArray",
            ExprKind::Call { .. } => "ExprKind::Call",
            ExprKind::CallMutating { .. } => "ExprKind::CallMutating",
            ExprKind::CallRequired { place: None, .. } => "ExprKind::CallRequired",
            ExprKind::CallRequired { place: Some(_), .. } => "ExprKind::CallRequired(mutable)",
            ExprKind::CallHook { .. } => "ExprKind::CallHook",
            ExprKind::TypeArg(_) => "ExprKind::TypeArg",
            ExprKind::EmbeddedFile(_) => "ExprKind::EmbeddedFile",
            ExprKind::CallValue { .. } => "ExprKind::CallValue",
            ExprKind::MakeClosure { .. } => "ExprKind::MakeClosure",
            ExprKind::PrimOp(..) => "ExprKind::PrimOp",
            ExprKind::Coerce(_) => "ExprKind::Coerce",
            ExprKind::If(..) => "ExprKind::If",
            ExprKind::OrElse(..) => "ExprKind::OrElse",
            ExprKind::Block(..) => "ExprKind::Block",
            ExprKind::Panic(_, None) => "ExprKind::Panic",
            ExprKind::Panic(_, Some(_)) => "ExprKind::Panic(cause)",
            ExprKind::TypeTest(..) => "ExprKind::TypeTest",
            ExprKind::Downcast(_) => "ExprKind::Downcast",
            ExprKind::MakeOk(_) => "ExprKind::MakeOk",
            ExprKind::MakeFailure(..) => "ExprKind::MakeFailure",
            ExprKind::IsFailure(_) => "ExprKind::IsFailure",
            ExprKind::UnwrapOk(_) => "ExprKind::UnwrapOk",
            ExprKind::UnwrapFailure(_) => "ExprKind::UnwrapFailure",
            ExprKind::Propagate(..) => "ExprKind::Propagate",
            ExprKind::ContinueTrace(..) => "ExprKind::ContinueTrace",
            ExprKind::Template(_) => "ExprKind::Template",
            ExprKind::Render(..) => "ExprKind::Render",
            ExprKind::Sql(_) => "ExprKind::Sql",
            ExprKind::Escape(..) => "ExprKind::Escape",
            ExprKind::Unreachable => "ExprKind::Unreachable",
            ExprKind::Error => "ExprKind::Error",
        }
        fn name_const(Const) -> CONSTS {
            Const::Int { .. } => "Const::Int",
            Const::Fraction(_) => "Const::Fraction",
            Const::String(_) => "Const::String",
            Const::Bool(_) => "Const::Bool",
        }
        fn name_prim_op(PrimOp) -> PRIM_OPS {
            PrimOp::Add => "PrimOp::Add",
            PrimOp::Subtract => "PrimOp::Subtract",
            PrimOp::Multiply => "PrimOp::Multiply",
            PrimOp::Divide => "PrimOp::Divide",
            PrimOp::Remainder => "PrimOp::Remainder",
            PrimOp::Negate => "PrimOp::Negate",
            PrimOp::Less => "PrimOp::Less",
            PrimOp::LessEqual => "PrimOp::LessEqual",
            PrimOp::Greater => "PrimOp::Greater",
            PrimOp::GreaterEqual => "PrimOp::GreaterEqual",
            PrimOp::Equal => "PrimOp::Equal",
            PrimOp::NotEqual => "PrimOp::NotEqual",
            PrimOp::And => "PrimOp::And",
            PrimOp::Or => "PrimOp::Or",
            PrimOp::Convert => "PrimOp::Convert",
            PrimOp::MapFromRecord => "PrimOp::MapFromRecord",
            PrimOp::BytesFromText => "PrimOp::BytesFromText",
            PrimOp::TextFromBytes => "PrimOp::TextFromBytes",
            PrimOp::MapEntries => "PrimOp::MapEntries",
            PrimOp::SetFrom => "PrimOp::SetFrom",
            PrimOp::Get => "PrimOp::Get",
            PrimOp::Length => "PrimOp::Length",
            PrimOp::Element => "PrimOp::Element",
            PrimOp::Iterate => "PrimOp::Iterate",
            PrimOp::IteratorDone => "PrimOp::IteratorDone",
            PrimOp::IteratorNext => "PrimOp::IteratorNext",
            PrimOp::ToText => "PrimOp::ToText",
            PrimOp::TemplateJoin => "PrimOp::TemplateJoin",
            PrimOp::SqlJoin => "PrimOp::SqlJoin",
        }
        fn name_test(Test) -> TESTS {
            Test::Tag(_) => "Test::Tag",
            Test::Kind(_) => "Test::Kind",
            Test::Null => "Test::Null",
            Test::NotNull => "Test::NotNull",
            Test::Shape(_) => "Test::Shape",
        }
        fn name_template_part(TemplatePart) -> TEMPLATE_PARTS {
            TemplatePart::Text(_) => "TemplatePart::Text",
            TemplatePart::Value(_) => "TemplatePart::Value",
            TemplatePart::Placeholder(..) => "TemplatePart::Placeholder",
            TemplatePart::Select(_) => "TemplatePart::Select",
            TemplatePart::Format { .. } => "TemplatePart::Format",
            TemplatePart::Wrap(..) => "TemplatePart::Wrap",
        }
        fn name_sql_part(SqlPart) -> SQL_PARTS {
            SqlPart::Text(_) => "SqlPart::Text",
            SqlPart::Bind(_) => "SqlPart::Bind",
            SqlPart::Fragment(_) => "SqlPart::Fragment",
            SqlPart::Identifier(_) => "SqlPart::Identifier",
            SqlPart::Direction(_) => "SqlPart::Direction",
            SqlPart::Placeholder(_) => "SqlPart::Placeholder",
        }
    }

    // The walk below matches every variant by name, with no `_` arm, so
    // a variant added with children can't be passed over: a skipped
    // child is a node the corpus is never asked to reach.

    pub(super) fn block(block: &Block, seen: &mut BTreeSet<&'static str>) {
        for stmt in &block.stmts {
            seen.insert(name_stmt(stmt));
            match stmt {
                Stmt::Let(_, value) | Stmt::Expr(value) | Stmt::Return(Some(value)) => {
                    expr(value, seen);
                }
                Stmt::Assign(target, value) => {
                    place(target, seen);
                    expr(value, seen);
                }
                Stmt::If(cond, then, otherwise) => {
                    expr(cond, seen);
                    self::block(then, seen);
                    self::block(otherwise, seen);
                }
                Stmt::Loop(body) | Stmt::Defer(body) => self::block(body, seen),
                Stmt::Break | Stmt::Continue | Stmt::Return(None) => {}
            }
        }
    }

    fn place(target: &Place, seen: &mut BTreeSet<&'static str>) {
        seen.insert(name_place(target));
        match target {
            Place::Local(_) => {}
            Place::Field(base, _) => place(base, seen),
            Place::Index(base, key) => {
                place(base, seen);
                expr(key, seen);
            }
        }
    }

    fn expr(e: &Expr, seen: &mut BTreeSet<&'static str>) {
        seen.insert(name_expr(&e.kind));
        match &e.kind {
            ExprKind::Const(constant) => {
                seen.insert(name_const(constant));
            }
            ExprKind::Null
            | ExprKind::Local(_)
            | ExprKind::Global(_)
            | ExprKind::Function(_)
            | ExprKind::TypeArg(_)
            | ExprKind::EmbeddedFile(_)
            | ExprKind::Unreachable
            | ExprKind::Error => {}
            ExprKind::MakeRecord { fields: items, .. }
            | ExprKind::MakeArray(items)
            | ExprKind::Call { args: items, .. }
            | ExprKind::CallHook { args: items, .. }
            | ExprKind::MakeClosure {
                captures: items, ..
            } => exprs(items, seen),
            ExprKind::CallMutating {
                place: target,
                args,
                ..
            } => {
                place(target, seen);
                exprs(args, seen);
            }
            ExprKind::CallRequired {
                args,
                place: target,
                ..
            } => {
                if let Some(target) = target {
                    place(target, seen);
                }
                exprs(args, seen);
            }
            ExprKind::PrimOp(op, args) => {
                seen.insert(name_prim_op(op));
                exprs(args, seen);
            }
            ExprKind::CallValue { callee, args } => {
                expr(callee, seen);
                exprs(args, seen);
            }
            ExprKind::TypeTest(value, test) => {
                seen.insert(name_test(test));
                expr(value, seen);
            }
            ExprKind::GetField(value, _)
            | ExprKind::Coerce(value)
            | ExprKind::Panic(value, None)
            | ExprKind::Downcast(value)
            | ExprKind::MakeOk(value)
            | ExprKind::MakeFailure(value, _)
            | ExprKind::IsFailure(value)
            | ExprKind::UnwrapOk(value)
            | ExprKind::UnwrapFailure(value)
            | ExprKind::Propagate(value, _)
            | ExprKind::Escape(value, _) => expr(value, seen),
            ExprKind::Panic(a, Some(b))
            | ExprKind::OrElse(a, b)
            | ExprKind::ContinueTrace(a, b) => {
                expr(a, seen);
                expr(b, seen);
            }
            ExprKind::If(cond, then, otherwise) => {
                expr(cond, seen);
                expr(then, seen);
                expr(otherwise, seen);
            }
            ExprKind::Block(body, value) => {
                block(body, seen);
                expr(value, seen);
            }
            ExprKind::Template(parts) => template_parts(parts, seen),
            ExprKind::Render(template, fillings) => {
                expr(template, seen);
                for filling in fillings {
                    expr(&filling.value, seen);
                }
            }
            ExprKind::Sql(parts) => {
                for part in parts {
                    seen.insert(name_sql_part(part));
                    match part {
                        SqlPart::Bind(value)
                        | SqlPart::Fragment(value)
                        | SqlPart::Identifier(value)
                        | SqlPart::Direction(value) => expr(value, seen),
                        SqlPart::Text(_) | SqlPart::Placeholder(_) => {}
                    }
                }
            }
        }
    }

    fn exprs(items: &[Expr], seen: &mut BTreeSet<&'static str>) {
        for item in items {
            expr(item, seen);
        }
    }

    fn template_parts(parts: &[TemplatePart], seen: &mut BTreeSet<&'static str>) {
        for part in parts {
            seen.insert(name_template_part(part));
            match part {
                TemplatePart::Value(value) => expr(value, seen),
                TemplatePart::Wrap(_, inner) => template_parts(inner, seen),
                TemplatePart::Select(selection) => {
                    for variant in &selection.variants {
                        template_parts(&variant.parts, seen);
                    }
                }
                TemplatePart::Text(_)
                | TemplatePart::Placeholder(..)
                | TemplatePart::Format { .. } => {}
            }
        }
    }
}
