//! Loads a Skate program and runs its functions.
//!
//! [`load`] checks a project, compiles it, verifies the bytecode and
//! computes the top-level constants once, under a profile's parameters;
//! [`Loaded::run`] runs functions over the result. `skate serve`, `skate test` and the VM's
//! tests all go through here.

pub mod compiled;
pub mod inspect;
pub mod json;
pub mod script;
pub mod shared;
pub mod testing;

pub use compiled::{
    Compiled, CompiledConfig, CompiledPackage, CompiledScript, NoApp, ReadError, ScriptDefault,
    ScriptParameter, TooLarge,
};

use std::path::PathBuf;

use skate_bytecode::Code;
use skate_config::{Parameter, ParameterKind, Parameters};
use skate_diagnostics::{Diagnostic, Files, Level};
use skate_semantics::{Program, Project};
use skate_vm::{
    FrozenGlobals, FrozenValue, Json, Limits, NativeFn, NativeTable, Trap, TrapKind, Value, Vm,
};

/// A program ready to run.
pub struct Loaded {
    /// The source, when it was loaded from source rather than from a
    /// compiled file: the development error page shows from it.
    pub program: Option<Program>,
    /// Each file's import path and file name.
    pub files: Vec<(String, String)>,
    /// The entrypoint's import path.
    pub entrypoint: Option<String>,
    pub code: Code,
    /// The top-level constants, computed and frozen.
    pub globals: FrozenGlobals,
    /// Each native `code` calls, resolved once in the runtime's table:
    /// every session shares them.
    pub natives: Vec<Option<NativeFn>>,
    /// The project's directory, for relative paths in settings.
    pub directory: PathBuf,
    /// The entrypoint's exported `app`, by its index among the top-level
    /// constants, or what to add when there's none.
    pub app: Result<u32, NoApp>,
    /// The profile's parameters, a frozen `Json`: what
    /// `ProfileParameters.read()` returns in every run.
    pub parameters: FrozenValue,
    /// The scripts it holds: what `skate run` can call.
    pub scripts: Vec<CompiledScript>,
}

// One loaded program serves every worker thread.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<Loaded>();
};

#[derive(Debug)]
pub enum LoadError {
    /// The project has errors.
    Diagnostics {
        diagnostics: Vec<Diagnostic>,
        files: Files,
    },
    /// The compiler produced bytecode that doesn't verify: a bug.
    Compiler(skate_bytecode::VerifyError),
    /// Computing the top-level constants stopped.
    Trap(Trap),
    /// Computing the top-level constants stopped at a check that
    /// refused the program with diagnostics (a route table's
    /// conflicts), said with the source as the checker's are: what a
    /// trap that carries some becomes when the source is at hand.
    Refused {
        diagnostics: Vec<Diagnostic>,
        files: Files,
    },
    /// The project couldn't be read.
    Io(String),
    /// A compiled program calls natives this runtime doesn't have: it was
    /// built against another standard library.
    MissingNatives(Vec<String>),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Diagnostics { diagnostics, files }
            | LoadError::Refused { diagnostics, files } => {
                write!(
                    f,
                    "{}",
                    skate_diagnostics::render_human(diagnostics, files, false)
                )
            }
            LoadError::Compiler(error) => write!(f, "{error}"),
            LoadError::Trap(trap) => write!(f, "{trap}"),
            LoadError::Io(message) => write!(f, "{message}"),
            LoadError::MissingNatives(names) => {
                // A program built against another standard library may
                // miss dozens; the first few say which library.
                let shown: Vec<&str> = names.iter().take(5).map(String::as_str).collect();
                let more = match names.len().saturating_sub(shown.len()) {
                    0 => String::new(),
                    n => format!(" and {n} more"),
                };
                write!(
                    f,
                    "the program calls {} this Skate doesn't have ({}{more}); build it again with this version",
                    if names.len() == 1 {
                        "a native function"
                    } else {
                        "native functions"
                    },
                    shown.join(", ")
                )
            }
        }
    }
}

/// Whether a loaded or compiled program keeps the project's test files.
/// They're checked either way; only `skate test` runs them, so a server
/// and a `.sk8r` leave them out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tests {
    Include,
    LeaveOut,
}

/// Loads a project with the standard library's natives, under the
/// `development` profile's parameters, computing its top-level constants
/// in a checked run (`Limits::checked`), as `skate test` does by default.
pub fn load(project: &Project) -> Result<Loaded, LoadError> {
    let parameters = development_parameters(project).map_err(LoadError::Io)?;
    let destinations = development_destinations(project).map_err(LoadError::Io)?;
    skate_std::set_destinations(destinations, true);
    skate_std::set_files(development_files(project).map_err(LoadError::Io)?, true);
    skate_std::set_commands(development_commands(project).map_err(LoadError::Io)?, true);
    skate_std::set_profile("development", true);
    skate_std::set_trusted_origins(
        &development_trusted_origins(project).map_err(LoadError::Io)?,
        true,
    );
    let profile = development_profile(project).map_err(LoadError::Io)?;
    skate_std::set_resource_origins(&profile.resource_origins, true);
    skate_std::timers::set_maximum(profile.timers.maximum, true);
    skate_std::allow_limits(skate_std::AllowedLimits::of(&profile.limits), true);
    skate_std::websocket::set_settings(profile.websockets, true);
    skate_std::event_stream::set_settings(profile.event_streams, true);
    skate_std::channel::set_limits(skate_std::channel::Limits::of(&profile.subscriptions), true);
    skate_std::timers::own_version_here();
    let loaded = load_with(
        project,
        skate_std::natives(),
        Limits::default().enable_checks(),
        &parameters,
        Tests::Include,
    )?;
    loaded.limit_shared_here(&profile);
    Ok(loaded)
}

/// The project's `development` profile, as `skate.toml` gives it.
pub fn development_profile(project: &Project) -> Result<skate_config::Profile, String> {
    let config: &skate_config::Config = &project.settings;
    config
        .profile("development")
        .cloned()
        .ok_or_else(|| "no `development` profile".to_string())
}

/// The `development` profile's parameters in the project's `skate.toml`:
/// what a run that names no profile gets, except `skate serve`'s.
pub fn development_parameters(project: &Project) -> Result<Parameters, String> {
    let config: &skate_config::Config = &project.settings;
    Ok(config
        .profile("development")
        .map(|profile| profile.parameters.clone())
        .unwrap_or_default())
}

/// The `development` profile's `[network] destinations`: where such a run
/// may send.
pub fn development_destinations(
    project: &Project,
) -> Result<Vec<skate_config::Destination>, String> {
    let config: &skate_config::Config = &project.settings;
    Ok(config
        .profile("development")
        .map(|profile| profile.destinations.clone())
        .unwrap_or_default())
}

/// The `development` profile's `[commands]`, each program found on `PATH`
/// now: what such a run may start.
pub fn development_commands(project: &Project) -> Result<skate_std::Commands, String> {
    let config: &skate_config::Config = &project.settings;
    match config.profile("development") {
        Some(profile) => {
            skate_std::Commands::resolve(config, profile).map(|(commands, _)| commands)
        }
        None => Ok(skate_std::Commands::default()),
    }
}

/// The `development` profile's `[files]`, its relative entries from the
/// project's directory: what such a run may open.
pub fn development_files(project: &Project) -> Result<skate_std::Files, String> {
    let config: &skate_config::Config = &project.settings;
    Ok(match config.profile("development") {
        Some(profile) => {
            skate_std::Files::of_profile(config, profile, &profile.working_directory(&project.root))
        }
        None => skate_std::Files::new(&Default::default(), &project.root),
    })
}

/// The `development` profile's `[http] trustedOrigins`: the other sites
/// such a run lets send requests that change something.
pub fn development_trusted_origins(
    project: &Project,
) -> Result<Vec<skate_config::Destination>, String> {
    let config: &skate_config::Config = &project.settings;
    Ok(config
        .profile("development")
        .map(|profile| profile.trusted_origins.clone())
        .unwrap_or_default())
}

/// Loads a project with these natives, computing the constants under
/// these limits with these profile parameters, with or without its tests.
/// Relative paths it opens start from the project's directory.
pub fn load_with(
    project: &Project,
    natives: NativeTable,
    limits: Limits,
    parameters: &Parameters,
    tests: Tests,
) -> Result<Loaded, LoadError> {
    load_in(
        project,
        natives,
        limits,
        parameters,
        tests,
        project.root.clone(),
    )
}

/// [`load_with`], with relative paths starting from `directory`: a
/// profile's `workingDirectory`, resolved.
pub fn load_in(
    project: &Project,
    natives: NativeTable,
    limits: Limits,
    parameters: &Parameters,
    tests: Tests,
    directory: PathBuf,
) -> Result<Loaded, LoadError> {
    let (compiled, program) = compile_with(project, &skate_compile::Options::default(), tests)?;
    load_compiled(
        compiled,
        Some(program),
        natives,
        limits,
        parameters,
        directory,
    )
}

/// A `parameters` table as the `Json` a program reads.
pub fn parameters_json(parameters: &Parameters) -> FrozenValue {
    fn table(parameters: &Parameters) -> FrozenValue {
        FrozenValue::Json(Box::new(Json::Object(
            parameters
                .entries
                .iter()
                .map(|entry| (entry.key.clone(), value(&entry.value)))
                .collect(),
        )))
    }
    fn value(parameter: &Parameter) -> FrozenValue {
        match &parameter.kind {
            ParameterKind::String(text) => FrozenValue::Json(Box::new(Json::String(text.clone()))),
            ParameterKind::Number(text) => FrozenValue::Json(Box::new(Json::Number(text.clone()))),
            ParameterKind::Boolean(on) => FrozenValue::Json(Box::new(Json::Bool(*on))),
            ParameterKind::Array(items) => {
                FrozenValue::Json(Box::new(Json::Array(items.iter().map(value).collect())))
            }
            ParameterKind::Table(inner) => table(inner),
        }
    }
    table(parameters)
}

/// `load_with`, compiling with these options (to measure what an
/// optimisation does).
pub fn load_with_options(
    project: &Project,
    natives: NativeTable,
    limits: Limits,
    parameters: &Parameters,
    options: &skate_compile::Options,
    tests: Tests,
) -> Result<Loaded, LoadError> {
    let (compiled, program) = compile_with(project, options, tests)?;
    load_compiled(
        compiled,
        Some(program),
        natives,
        limits,
        parameters,
        project.root.clone(),
    )
}

/// Checks a project and compiles it, as `skate build` does: what
/// [`load_compiled`] runs, without the top-level constants (they're
/// computed where the program runs, under that profile's parameters),
/// and without its tests, which are checked and left out.
pub fn compile(project: &Project) -> Result<Compiled, LoadError> {
    let (mut compiled, _) =
        compile_with(project, &skate_compile::Options::default(), Tests::LeaveOut)?;
    skate_bytecode::verify(&compiled.code).map_err(LoadError::Compiler)?;
    compiled.config = Some(read_config(project)?);
    Ok(compiled)
}

/// The project's settings as a built program keeps them: it runs under
/// the settings it was built with, not whatever file ends up beside it.
fn read_config(project: &Project) -> Result<CompiledConfig, LoadError> {
    if let Some(text) = &project.settings_text {
        return Ok(CompiledConfig::new(text.clone()));
    }
    let path = project.root.join(skate_config::FILE_NAME);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| LoadError::Io(format!("couldn't read {}: {error}", path.display())))?;
    Ok(CompiledConfig::new(text))
}

/// Checks and compiles a project to run from its source, without its
/// tests: what [`load_compiled`] then loads, with the source kept for the
/// development error pages. `skate serve` compiles before it starts a
/// server in the background, and computes the top-level constants in
/// that server.
pub fn compile_to_run(project: &Project) -> Result<(Compiled, Program), LoadError> {
    compile_with(project, &skate_compile::Options::default(), Tests::LeaveOut)
}

/// Checks and compiles a project with these options, keeping its source.
fn compile_with(
    project: &Project,
    options: &skate_compile::Options,
    tests: Tests,
) -> Result<(Compiled, Program), LoadError> {
    let whole = Program::load(project).map_err(LoadError::Io)?;
    check_scripts(project, &whole)?;
    let roots = whole.roots(tests == Tests::Include);
    let (program, analysis) = analyze_from(whole, &roots)?;
    compile_checked(project, program, &analysis, options)
}

/// Compiles a project from an analysis already made of it, as
/// [`load_with`] compiles it, verified and with its settings as
/// [`compile`] keeps them: for a caller that has checked the program
/// for its own reasons and shouldn't check it twice. `whole` is what
/// [`Program::load`] read and `analysis` what checking it found. When
/// some file of `whole` is one the build wouldn't reach, the program
/// the build compiles differs from the one checked, and it's checked
/// again. `options` are the compiler's: `Options::default()`, but for
/// measuring or testing what an optimisation does.
pub fn compile_analysed(
    project: &Project,
    whole: Program,
    analysis: &skate_semantics::Analysis,
    tests: Tests,
    options: &skate_compile::Options,
) -> Result<(Compiled, Program), LoadError> {
    check_scripts(project, &whole)?;
    let roots = whole.roots(tests == Tests::Include);
    let reached = whole.reached(&roots);
    let (mut compiled, program) = if whole
        .infos
        .iter()
        .all(|info| info.is_std || reached.contains(&info.id))
    {
        find_errors(&whole, analysis)?;
        compile_checked(project, whole, analysis, options)?
    } else {
        let (program, analysis) = analyze_from(whole, &roots)?;
        compile_checked(project, program, &analysis, options)?
    };
    skate_bytecode::verify(&compiled.code).map_err(LoadError::Compiler)?;
    compiled.config = Some(read_config(project)?);
    Ok((compiled, program))
}

/// A declared script's file is a root: one that isn't there is a build
/// with a hole in it, as `skate check` says (E0737).
fn check_scripts(project: &Project, whole: &Program) -> Result<(), LoadError> {
    for script in &project.scripts {
        if !whole
            .scripts
            .iter()
            .any(|(name, _)| *name == script.settings.name)
        {
            return Err(LoadError::Io(format!(
                "`[scripts.{}] entrypoint` names `{}`, and there's no such file: run `skate check` for the fix",
                script.settings.name,
                script.path.display()
            )));
        }
    }
    Ok(())
}

/// Compiles a program that checked cleanly, its scripts described.
fn compile_checked(
    project: &Project,
    program: Program,
    analysis: &skate_semantics::Analysis,
    options: &skate_compile::Options,
) -> Result<(Compiled, Program), LoadError> {
    let mut scripts = Vec::new();
    let mut problems = Vec::new();
    for (name, file) in &program.scripts {
        match script::describe(&program, analysis, *file, Some(name.clone())) {
            Ok(script) => scripts.push(script),
            Err(found) => problems.extend(found),
        }
    }
    if !problems.is_empty() {
        return Err(LoadError::Diagnostics {
            diagnostics: problems,
            files: program.files.clone(),
        });
    }
    Ok(compiled_from(project, program, analysis, options, scripts))
}

/// Checks and compiles what one script needs, from source: its file and
/// what it reaches by import, nothing else. `path` is its file; `name`
/// its name under `[scripts]`, when it's declared. What `skate run`
/// runs from a checkout.
pub fn compile_script(
    project: &Project,
    path: &std::path::Path,
    name: Option<String>,
) -> Result<(Compiled, Program), LoadError> {
    let whole = Program::load(project).map_err(LoadError::Io)?;
    let wanted = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let file = whole
        .infos
        .iter()
        .filter(|info| !info.is_std && info.package.is_none())
        .find(|info| {
            let at = project.root.join(&whole.files.get(info.id).name);
            at.canonicalize().unwrap_or(at) == wanted
        })
        .map(|info| info.id)
        .ok_or_else(|| {
            LoadError::Io(format!(
                "{} isn't one of the project's files: they're the `.sk8` files under {}",
                path.display(),
                project.source_root.display()
            ))
        })?;
    let (program, analysis) = analyze_from(whole, &[file])?;
    // The file again, in the program holding only what it reaches.
    let script_file = program
        .infos
        .iter()
        .filter(|info| !info.is_std && info.package.is_none())
        .find(|info| {
            let at = project.root.join(&program.files.get(info.id).name);
            at.canonicalize().unwrap_or(at) == wanted
        })
        .map(|info| info.id)
        .expect("the script's file is a root of its program");
    let script = script::describe(&program, &analysis, script_file, name).map_err(|found| {
        LoadError::Diagnostics {
            diagnostics: found,
            files: program.files.clone(),
        }
    })?;
    Ok(compiled_from(
        project,
        program,
        &analysis,
        &skate_compile::Options::default(),
        vec![script],
    ))
}

/// Checks and compiles a script with no `skate.toml` above it: a program
/// of that one file and the standard library, which it alone can import.
pub fn compile_file(path: &std::path::Path) -> Result<(Compiled, Program), LoadError> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| LoadError::Io(format!("couldn't read {}: {error}", path.display())))?;
    let mut whole = Program::new();
    let module = path.file_stem().map_or_else(
        || "script".to_string(),
        |s| s.to_string_lossy().into_owned(),
    );
    let file = whole.add_file(&module, &path.display().to_string(), text);
    let (program, analysis) = analyze_from(whole, &[file])?;
    let file = program
        .infos
        .iter()
        .find(|info| !info.is_std)
        .map(|info| info.id)
        .expect("the script's file is in its program");
    let script = script::describe(&program, &analysis, file, None).map_err(|found| {
        LoadError::Diagnostics {
            diagnostics: found,
            files: program.files.clone(),
        }
    })?;
    let project = Project {
        root: path.parent().map(PathBuf::from).unwrap_or_default(),
        source_root: path.parent().map(PathBuf::from).unwrap_or_default(),
        entrypoint: PathBuf::new(),
        dependencies: Vec::new(),
        packages: Vec::new(),
        scripts: Vec::new(),
        settings: Box::default(),
        settings_text: None,
    };
    Ok(compiled_from(
        &project,
        program,
        &analysis,
        &skate_compile::Options::default(),
        vec![script],
    ))
}

/// The compiled program, from its checked source.
fn compiled_from(
    project: &Project,
    program: Program,
    analysis: &skate_semantics::Analysis,
    options: &skate_compile::Options,
    scripts: Vec<CompiledScript>,
) -> (Compiled, Program) {
    let code = skate_compile::compile(&program, analysis, options);
    let app = app(&program, analysis);
    // A library read in place has nothing in the lock to say what it
    // needs: its code is read now, as it's compiled in.
    let inferred = if project.packages.iter().any(|p| p.path.is_some()) {
        skate_semantics::capabilities::capabilities(&program, analysis)
    } else {
        Default::default()
    };
    let compiled = Compiled {
        files: program
            .infos
            .iter()
            .map(|info| (info.module.clone(), program.files.get(info.id).name.clone()))
            .collect(),
        entrypoint: program.entrypoint.map(|id| program.info(id).module.clone()),
        code,
        app,
        // Only the packages whose files it holds: one nothing reaches
        // isn't part of the program, whatever the lock lists.
        packages: project
            .packages
            .iter()
            .filter(|package| {
                program
                    .infos
                    .iter()
                    .any(|info| info.package.as_ref() == Some(&package.info.name))
            })
            .map(|package| CompiledPackage {
                name: package.info.name.clone(),
                version: package.info.version.clone(),
                hash: package.hash.clone(),
                capabilities: match &package.path {
                    Some(_) => {
                        let mut found: Vec<String> = inferred
                            .get(&package.info.name)
                            .into_iter()
                            .flatten()
                            .map(|used| used.capability.to_string())
                            .collect();
                        found.sort();
                        found
                    }
                    None => package.locked_capabilities.clone(),
                },
            })
            .collect(),
        config: None,
        scripts,
    };
    (compiled, program)
}

/// Reads and checks a project: its source and what the checker made of
/// it (the intermediate form), or its errors. Only the files the roots
/// reach are read into the program: the entrypoint's imports, followed
/// file by file, and with `Tests::Include` each test file's too. A file
/// nothing reaches isn't compiled, so an error in it is `skate check`'s
/// to report, not a reason to refuse to run.
pub fn analyze(
    project: &Project,
    tests: Tests,
) -> Result<(Program, skate_semantics::Analysis), LoadError> {
    let whole = Program::load(project).map_err(LoadError::Io)?;
    let roots = whole.roots(tests == Tests::Include);
    analyze_from(whole, &roots)
}

/// Checks what `roots` reach in `whole`, every file of the project.
fn analyze_from(
    whole: Program,
    roots: &[skate_diagnostics::FileId],
) -> Result<(Program, skate_semantics::Analysis), LoadError> {
    let program = whole.reachable_from(roots);
    let analysis = skate_semantics::analyze(&program);
    find_errors(&program, &analysis)?;
    Ok((program, analysis))
}

/// The program's errors, if it has any: the parser's and the checker's.
fn find_errors(program: &Program, analysis: &skate_semantics::Analysis) -> Result<(), LoadError> {
    // The analysis leaves syntax errors to the parser's own diagnostics.
    let syntax = program.infos.iter().flat_map(|info| {
        skate_syntax::parse(&program.files.get(info.id).text).to_diagnostics(info.id)
    });
    let errors: Vec<Diagnostic> = syntax
        .chain(analysis.diagnostics.iter().cloned())
        .filter(|d| d.level == Level::Error)
        .collect();
    if !errors.is_empty() {
        return Err(LoadError::Diagnostics {
            diagnostics: errors,
            files: program.files.clone(),
        });
    }
    Ok(())
}

/// What loading checks before running anything: the bytecode verifies
/// (whatever made it: a file can be from anywhere), and this runtime has
/// every native it calls. What `skate check app.sk8r` checks.
pub fn validate(code: &Code, natives: &NativeTable) -> Result<(), LoadError> {
    skate_bytecode::verify(code).map_err(LoadError::Compiler)?;
    let missing: Vec<String> = code
        .natives
        .iter()
        .filter(|native| natives.get(&native.name).is_none())
        .map(|native| native.name.clone())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(LoadError::MissingNatives(missing))
    }
}

/// Loads a compiled program: verifies it, checks this runtime has every
/// native it calls, and computes the top-level constants under these
/// limits and profile parameters. `program` is its source, when there is
/// one. `directory` is where relative paths in settings resolve from.
pub fn load_compiled(
    compiled: Compiled,
    program: Option<Program>,
    natives: NativeTable,
    limits: Limits,
    parameters: &Parameters,
    directory: PathBuf,
) -> Result<Loaded, LoadError> {
    load_compiled_logging(
        compiled,
        program,
        natives,
        limits,
        parameters,
        directory,
        skate_vm::Logging::Stderr,
    )
}

/// [`load_compiled`], with what the top-level constants log going to
/// `logging`: a script's log, under its run's reference.
pub fn load_compiled_logging(
    compiled: Compiled,
    program: Option<Program>,
    natives: NativeTable,
    limits: Limits,
    parameters: &Parameters,
    directory: PathBuf,
    logging: skate_vm::Logging,
) -> Result<Loaded, LoadError> {
    let Compiled {
        code,
        files,
        entrypoint,
        app,
        packages: _,
        config: _,
        scripts,
    } = compiled;
    validate(&code, &natives)?;
    let parameters = parameters_json(parameters);
    let natives = natives.resolve(&code);
    let mut loading = Vm::loading(&code, &natives, limits);
    loading.set_logging(logging);
    loading.set_directory(directory.clone());
    loading.set_parameters(&parameters);
    let globals = skate_std::stopping_writers(|| loading.compute_globals()).and_then(|values| {
        values
            .iter()
            .map(FrozenValue::freeze)
            .collect::<Result<_, _>>()
            .map(FrozenGlobals::new)
    });
    // The handles the constants hold are the program's, kept until a
    // server retires them; any other the top level configured is gone
    // with the load.
    if let Ok(globals) = &globals {
        skate_std::keep(&globals.resources());
    }
    // The load is a run: the locks and connections its top level took
    // go back now, as a request's do when it ends, rather than staying
    // with the thread that loaded it.
    skate_std::end_run(&mut loading);
    let globals = globals.map_err(|trap| load_stopped(trap, program.as_ref()))?;
    Ok(Loaded {
        program,
        files,
        entrypoint,
        code,
        globals,
        natives,
        directory,
        app,
        parameters,
        scripts,
    })
}

/// Why computing the top-level constants stopped: the diagnostics a
/// trap carries, with the source, when it carries some and the source
/// is at hand; the trap otherwise, whose text gives them with their
/// lines.
fn load_stopped(trap: Trap, program: Option<&Program>) -> LoadError {
    match program {
        Some(program) if !trap.diagnostics.is_empty() => LoadError::Refused {
            diagnostics: diagnose(&trap, &program.files),
            files: program.files.clone(),
        },
        _ => LoadError::Trap(trap),
    }
}

/// The diagnostics a trap carries, as the checker's are: each label on
/// the word at its line and column in `files` (a call, a name). A label
/// in no file of `files` becomes a note naming its line.
pub fn diagnose(trap: &Trap, files: &Files) -> Vec<Diagnostic> {
    trap.diagnostics
        .iter()
        .map(|carried| {
            let mut diagnostic = Diagnostic::error(&carried.code, &carried.message);
            for label in &carried.labels {
                let at = &label.at;
                match locate(files, at) {
                    Some(span) if label.primary => {
                        diagnostic = diagnostic.primary(span, &label.message);
                    }
                    Some(span) => diagnostic = diagnostic.secondary(span, &label.message),
                    None => {
                        diagnostic = diagnostic.note(format!(
                            "{} ({}:{}:{})",
                            label.message, at.file, at.line, at.column
                        ));
                    }
                }
            }
            for note in &carried.notes {
                diagnostic = diagnostic.note(note);
            }
            for help in &carried.help {
                diagnostic = diagnostic.help(help);
            }
            diagnostic
        })
        .collect()
}

/// The span of the word a trap's location starts, or of its one
/// character when no word starts there.
fn locate(files: &Files, at: &skate_vm::Location) -> Option<skate_diagnostics::Span> {
    let file = files.find(&at.file)?;
    let source = files.get(file);
    let start = source.offset(skate_diagnostics::Position {
        line: at.line as usize,
        column: at.column as usize,
    })?;
    let rest = &source.text[start..];
    let word: usize = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
        .map(char::len_utf8)
        .sum();
    let end = match word {
        0 => start + rest.chars().next().map_or(0, char::len_utf8),
        word => start + word,
    };
    Some(files.span(file, start..end))
}

/// The entrypoint's exported `app`, the `Application` a server serves
/// (decisions: *Application value*); or, when it exports none, the line
/// that would serve it. An `app` that isn't an `Application` was refused
/// by the checker (E0710), so it's found here or not at all.
fn app(program: &Program, analysis: &skate_semantics::Analysis) -> Result<u32, NoApp> {
    if let Some(app) = skate_semantics::entrypoint::app_global(program, analysis) {
        return Ok(app);
    }
    let Some(entry) = program.entrypoint else {
        return Err(NoApp {
            file: None,
            line: String::new(),
            function: None,
            imports: Vec::new(),
        });
    };
    let serving = skate_semantics::entrypoint::serving(program, analysis, entry, None);
    Err(NoApp {
        file: Some(program.files.get(entry).name.clone()),
        line: serving.line,
        function: serving.function,
        imports: serving
            .imports
            .iter()
            .map(|name| name.to_string())
            .collect(),
    })
}

impl Loaded {
    /// Checks a `set` of a `Shared` value against `profile`'s `[limits]
    /// shared`, as one worker would, for the runs of this thread's
    /// version outside a server: a test's, a corpus case's.
    pub fn limit_shared_here(&self, profile: &skate_config::Profile) {
        skate_std::shared::set_budget(skate_std::timers::version(), self.shared_budget(profile, 1));
    }

    /// A top-level function of a file, by the file's import path
    /// (`index`, `lib.users`) and the function's name.
    pub fn function(&self, module: &str, name: &str) -> Option<u32> {
        let (_, file_name) = self.files.iter().find(|(m, _)| m == module)?;
        let file = self.code.files.iter().position(|f| f == file_name)? as u32;
        self.code
            .functions
            .iter()
            .position(|f| f.file == file && f.name == name)
            .map(|i| i as u32)
    }

    /// A top-level function of the entrypoint (`src/index.sk8`).
    pub fn entry_function(&self, name: &str) -> Option<u32> {
        let module = self.entrypoint.clone()?;
        self.function(&module, name)
    }

    /// A VM over the loaded program, for one request, test file or run.
    pub fn run(&self, limits: Limits) -> Run<'_> {
        // No run on this thread holds a copy of a `Shared` value from
        // before its last change now.
        skate_std::shared::between_runs();
        let mut vm = Vm::session(&self.code, &self.natives, &self.globals, limits);
        vm.set_directory(self.directory.clone());
        vm.set_parameters(&self.parameters);
        Run {
            vm,
            code: &self.code,
            broken: None,
        }
    }

    /// Why a trap stopped the program starting, said as a load's is: the
    /// diagnostics it carries, with the source, when a check refused the
    /// program in `onStart`, which is part of the start as the top-level
    /// constants are; the trap otherwise.
    pub fn describe_stop(&self, trap: Trap) -> LoadError {
        load_stopped(trap, self.program.as_ref())
    }

    /// The diagnostics a trap carries, with the files they point into,
    /// when it carries some and the source is at hand: for a server
    /// reporting a check that refused during a request.
    pub fn diagnose(&self, trap: &Trap) -> Option<(Vec<Diagnostic>, &Files)> {
        let program = self.program.as_ref()?;
        if trap.diagnostics.is_empty() {
            return None;
        }
        Some((diagnose(trap, &program.files), &program.files))
    }
}

pub struct Run<'l> {
    vm: Vm<'l>,
    code: &'l Code,
    /// A bug stopped a call: the VM's state can't be trusted after it.
    broken: Option<Trap>,
}

/// The request's (or test file's) locks and connections are released
/// when its run ends.
impl Drop for Run<'_> {
    fn drop(&mut self) {
        skate_std::end_run(&mut self.vm);
    }
}

impl<'l> Run<'l> {
    /// Runs a function. A Rust panic inside (a bug in a native or in the
    /// VM) comes back as an `Internal` trap rather than unwinding into
    /// the caller, and every later call returns it too.
    pub fn call(&mut self, function: u32, args: Vec<Value>) -> Result<Value, Trap> {
        self.guarded(|vm| vm.call(function, args))
    }

    /// An application's `onRequest`, called as the server calls it: with
    /// the request, the seed response and the application's own context,
    /// last, which a function that doesn't take it never sees.
    /// `app` is the constant that holds it.
    pub fn on_request(&mut self, app: u32, request: Value, seed: Value) -> Result<Value, Trap> {
        self.guarded(|vm| {
            let app = vm.global_value(app)?;
            let on_request = vm.field(&app, "onRequest");
            let context = vm.field(&app, "context");
            vm.call_closure(&on_request, vec![request, seed, context])
        })
    }

    /// An application's `onStart`, called as the server calls it before
    /// a version's first request, with the application's own context. A
    /// failure it returns comes back as a trap, as a panic in it does:
    /// either way the version doesn't load.
    pub fn on_start(&mut self, app: u32) -> Result<(), Trap> {
        let started = self.guarded(|vm| {
            let app = vm.global_value(app)?;
            let on_start = vm.field(&app, "onStart");
            let context = vm.field(&app, "context");
            let value = vm.call_closure(&on_start, vec![context])?;
            Ok(vm.failure(&value))
        });
        match started {
            Ok(None) => Ok(()),
            Ok(Some(failure)) => {
                let said = failure.message.clone().unwrap_or(failure.rendered.clone());
                let mut trap = Trap::new(
                    TrapKind::StartFailure,
                    format!("the application's `onStart` failed: {said}"),
                );
                trap.failure = Some(Box::new(failure));
                Err(trap)
            }
            Err(mut trap) => {
                trap.message = format!("the application's `onStart` failed: {}", trap.message);
                Err(trap)
            }
        }
    }

    /// A timer's function, called as the server calls it when the timer
    /// `key` falls due: `run` with `context`, both as `set` kept them. A
    /// failure it returns comes back as a trap, as a panic in it does,
    /// each saying which timer failed.
    pub fn on_timer(
        &mut self,
        key: &str,
        run: &FrozenValue,
        context: &FrozenValue,
    ) -> Result<(), Trap> {
        let ran = self.guarded(|vm| {
            let run = run.thaw();
            let context = context.thaw();
            let value = vm.call_closure(&run, vec![context])?;
            Ok(vm.failure(&value))
        });
        match ran {
            Ok(None) => Ok(()),
            Ok(Some(failure)) => {
                let said = failure.message.clone().unwrap_or(failure.rendered.clone());
                let mut trap = Trap::new(
                    TrapKind::HandlerFailure,
                    format!("the timer `{key}` failed: {said}"),
                );
                trap.failure = Some(Box::new(failure));
                Err(trap)
            }
            Err(mut trap) => {
                trap.message = format!("the timer `{key}` failed: {}", trap.message);
                Err(trap)
            }
        }
    }

    /// An event of a WebSocket connection, run as the server runs it:
    /// the handler's function for `happened`, with what the connection
    /// kept, as the whole of this run. A failure, or a state over
    /// `websockets.state`, comes back as a trap saying which function.
    pub fn on_event(
        &mut self,
        kept: &skate_std::websocket::Kept,
        happened: skate_std::websocket::Happened,
        outbound: &std::sync::Arc<skate_std::websocket::Outbound>,
        id: &str,
    ) -> Result<skate_std::websocket::Ran, Trap> {
        self.guarded(|vm| skate_std::websocket::event(vm, kept, happened, outbound, id, false))
    }

    /// An event of an event stream, run as the server runs it: the
    /// handler's `onOpen` or `onClose`, with what the stream kept, as the
    /// whole of this run. A failure, or a state over `websockets.state`,
    /// comes back as a trap saying which function.
    pub fn on_stream_event(
        &mut self,
        kept: &skate_std::event_stream::Kept,
        happened: skate_std::event_stream::Happened,
        outbound: &std::sync::Arc<skate_std::websocket::Outbound>,
        id: &str,
    ) -> Result<skate_std::event_stream::Kept, Trap> {
        self.guarded(|vm| skate_std::event_stream::event(vm, kept, happened, outbound, id, false))
    }

    /// One turn of a channel's lane, as the server runs it: `onMessage`
    /// with a `ChannelMessage` and the context, or `onMissed` with the
    /// channel's name and the context. A failure it returns comes back as
    /// a trap, as a panic in it does, each naming the function and the
    /// channel.
    pub fn on_channel(&mut self, item: &skate_std::channel::serve::Item) -> Result<(), Trap> {
        let which = item.which();
        let ran = self.guarded(|vm| {
            let function = item.function.thaw();
            let context = item.context.thaw();
            let argument = match &item.event {
                skate_std::channel::serve::Event::Message { channel, text } => {
                    skate_std::channel::message_value(vm, channel, text)
                }
                skate_std::channel::serve::Event::Missed => Value::str(item.name.clone()),
            };
            let value = vm.call_closure(&function, vec![argument, context])?;
            Ok(vm.failure(&value))
        });
        match ran {
            Ok(None) => Ok(()),
            Ok(Some(failure)) => {
                let said = failure.message.clone().unwrap_or(failure.rendered.clone());
                let mut trap = Trap::new(
                    TrapKind::HandlerFailure,
                    skate_std::channel::failed(which, &item.name, &said),
                );
                trap.failure = Some(Box::new(failure));
                Err(trap)
            }
            Err(mut trap) => {
                trap.message = skate_std::channel::failed(which, &item.name, &trap.message);
                Err(trap)
            }
        }
    }

    /// Runs `f` on the VM, unless a bug has already stopped this run; a
    /// Rust panic inside is that bug.
    fn guarded<T>(&mut self, f: impl FnOnce(&mut Vm<'l>) -> Result<T, Trap>) -> Result<T, Trap> {
        if let Some(trap) = &self.broken {
            return Err(trap.clone());
        }
        let vm = &mut self.vm;
        let mut broken = None;
        // A panic, or any other trap, throws away the `'replace'` writers
        // the call left open.
        let result = skate_std::stopping_writers(|| {
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(vm))) {
                Ok(result) => result,
                Err(payload) => {
                    let message = payload
                        .downcast_ref::<&str>()
                        .map(|s| s.to_string())
                        .or_else(|| payload.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "no message".to_string());
                    let trap = Trap::new(
                        TrapKind::Internal,
                        format!("a bug in Skate stopped the run: {message}"),
                    );
                    broken = Some(trap.clone());
                    Err(trap)
                }
            }
        });
        if broken.is_some() {
            self.broken = broken;
        }
        result
    }

    /// The URLs HTML templates blocked since the last call, to log.
    pub fn take_blocked_urls(&mut self) -> Vec<skate_vm::BlockedUrl> {
        self.vm.take_blocked_urls()
    }

    /// Bodies a reader turned down for their content type, to log.
    pub fn take_refused_bodies(&mut self) -> Vec<skate_vm::RefusedBody> {
        self.vm.take_refused_bodies()
    }

    /// Where the run first sent `text/html` through `setBody`, if it did.
    pub fn take_html_body(&mut self) -> Option<skate_vm::Location> {
        self.vm.take_html_body()
    }

    /// The VM, for building values to call with.
    pub fn vm(&self) -> &Vm<'_> {
        &self.vm
    }

    /// The run's VM, for a host that reads a returned value back:
    /// a failure's report needs to call the error's `message`.
    pub fn vm_mut(&mut self) -> &mut Vm<'l> {
        &mut self.vm
    }

    /// Gives the natives the host's state, such as a test runner's.
    pub fn set_host(&mut self, host: Box<dyn std::any::Any>) {
        self.vm.set_host(host);
    }

    pub fn take_host(&mut self) -> Option<Box<dyn std::any::Any>> {
        self.vm.take_host()
    }

    /// A value as Skate would write it.
    pub fn render(&self, value: &Value) -> String {
        skate_vm::render(self.code, value)
    }
}
