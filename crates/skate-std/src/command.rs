//! `@skate.command`'s `Command`: running a program `skate.toml` lists.
//! The only file that starts another program.
//!
//! A command is a `Resource` whose settings live here, by its id, as an
//! `HttpClient`'s do. Which programs may run is the profile's
//! `[commands] run`, which the host gives with [`set_commands`] before
//! running anything, each bare name already found on `PATH` by
//! [`Commands::resolve`]; with none given, nothing runs.
//!
//! A run is bounded: its arguments go to the program as a list, with no
//! shell; it gets only the environment it was configured with; it
//! starts in a folder `[files]` grants, or an empty one it can't write
//! to; and it ends with the run that started it. The program leads a
//! process group of its own, so what it starts is stopped with it.
//!
//! Under `skate test` no program is ever started: a test answers a
//! command's runs with `interceptCommand`, as it answers a client's
//! requests with `intercept`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use skate_log::Level;
use skate_vm::{Args, Resource, Trap, Value, Vm};

use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.command.Command.configure", configure),
    ("@skate.command.Command.run", run),
    ("@skate.test.interceptCommand", intercept_command),
];

/// How long a program asked to stop (`SIGTERM`) has before it's made to
/// (`SIGKILL`).
const GRACE: Duration = Duration::from_secs(2);

/// The programs a profile lets the program run, each with the file it
/// runs, found once, as the host starts.
#[derive(Debug, Clone, Default)]
pub struct Commands {
    /// Each `[commands] run` entry as written, with the file it runs:
    /// `None` where nothing will ever run (under `skate test`).
    listed: Vec<(String, Option<PathBuf>)>,
    /// `[profiles.<name>.commands] maximum`.
    maximum: usize,
    /// The profile these are, for a refusal to name.
    profile: Option<String>,
    /// The programs other profiles list and this one doesn't, each with
    /// the first profile that does: a refusal names it.
    elsewhere: Vec<(String, String)>,
    /// Whether `[commands]` lists anything at all, for the message.
    any: bool,
}

impl Commands {
    /// `profile`'s programs (one of `config`'s, with a script's own
    /// added if it runs one), each bare name found on `PATH` now and
    /// never again. Gives the lines to log, `commands: git is
    /// /usr/bin/git`, or why the host can't start: a listed program
    /// that isn't there.
    pub fn resolve(
        config: &skate_config::Config,
        profile: &skate_config::Profile,
    ) -> Result<(Commands, Vec<String>), String> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut commands = Commands::unresolved(config, profile);
        let mut lines = Vec::new();
        for (program, file) in &mut commands.listed {
            let found = find(program, &path)?;
            lines.push(format!("commands: {program} is {}", found.display()));
            *file = Some(found);
        }
        Ok((commands, lines))
    }

    /// `profile`'s programs without looking for them: what `skate test`
    /// runs with, where `Command.configure` still checks the list but no
    /// program ever starts, so none needs to be installed.
    pub fn unresolved(config: &skate_config::Config, profile: &skate_config::Profile) -> Commands {
        let mut elsewhere: Vec<(String, String)> = Vec::new();
        for other in config.profiles.iter().filter(|p| p.name != profile.name) {
            for entry in &other.commands.run {
                if !profile.commands.lists(&entry.program)
                    && !elsewhere.iter().any(|(p, _)| *p == entry.program)
                {
                    elsewhere.push((entry.program.clone(), other.name.clone()));
                }
            }
        }
        Commands {
            listed: profile
                .commands
                .run
                .iter()
                .map(|entry| (entry.program.clone(), None))
                .collect(),
            maximum: profile.commands.maximum,
            profile: Some(profile.name.clone()),
            any: config.profiles.iter().any(|p| !p.commands.run.is_empty()),
            elsewhere,
        }
    }
}

/// The file `program` runs: an absolute path as it is, a bare name the
/// first match on `path`'s absolute folders. Either must be a file this
/// process may run.
fn find(program: &str, path: &std::ffi::OsStr) -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;
    let runnable = |file: &Path| {
        std::fs::metadata(file)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    };
    if program.starts_with('/') {
        return if runnable(Path::new(program)) {
            Ok(PathBuf::from(program))
        } else {
            Err(format!(
                "`{program}` is listed in `skate.toml`'s `[commands] run`, but there's no program there: install it, or correct the entry"
            ))
        };
    }
    // A relative folder on `PATH` would depend on where the host was
    // started, so only absolute ones are searched.
    for folder in std::env::split_paths(path).filter(|f| f.is_absolute()) {
        let file = folder.join(program);
        if runnable(&file) {
            return Ok(file);
        }
    }
    Err(format!(
        "`{program}` is listed in `skate.toml`'s `[commands] run`, but no program of that name is on `PATH` ({}): install it, or list it by its absolute path, such as `'/usr/bin/{program}'`",
        path.to_string_lossy()
    ))
}

static COMMANDS: RwLock<Option<Commands>> = RwLock::new(None);

thread_local! {
    static THREAD_COMMANDS: RefCell<Option<Commands>> = const { RefCell::new(None) };
}

/// What this process's programs may run. A server runs under one
/// profile, so this is set once, before the program runs; `thread` sets
/// them for this thread only, for a runner whose threads run projects
/// with lists of their own.
pub fn set_commands(commands: Commands, thread: bool) {
    if thread {
        THREAD_COMMANDS.with(|c| *c.borrow_mut() = Some(commands));
    } else {
        *COMMANDS.write().unwrap_or_else(|e| e.into_inner()) = Some(commands);
    }
}

fn commands() -> Commands {
    THREAD_COMMANDS
        .with(|c| c.borrow().clone())
        .or_else(|| COMMANDS.read().unwrap_or_else(|e| e.into_inner()).clone())
        .unwrap_or_default()
}

/// A command's settings, by its resource id.
struct Settings {
    /// As written, and as `[commands] run` lists it.
    program: String,
    /// The file it runs, found as the host started; `None` under
    /// `skate test`.
    file: Option<PathBuf>,
    environment: Vec<(String, String)>,
    /// What every run's arguments start with.
    fixed_arguments: Vec<String>,
    /// The folder every run starts in or inside, as written.
    directory: Option<String>,
    timeout: Duration,
    max_output: u64,
    /// The host's `maximum`, when it was configured.
    maximum: usize,
}

fn settings() -> &'static Mutex<HashMap<u64, Arc<Settings>>> {
    static SETTINGS: OnceLock<Mutex<HashMap<u64, Arc<Settings>>>> = OnceLock::new();
    SETTINGS.get_or_init(|| Mutex::new(HashMap::new()))
}

thread_local! {
    /// A test's handlers, by command id. Cleared when the test ends.
    static INTERCEPTS: RefCell<HashMap<u64, Value>> = RefCell::new(HashMap::new());
}

/// A test has ended: the next intercepts no command until it says.
pub(crate) fn release_test() {
    INTERCEPTS.with(|i| i.borrow_mut().clear());
}

/// `interceptCommand(command, handler)`: the command's runs go to
/// `handler` for the rest of the test, and no program starts.
fn intercept_command(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    if !crate::client::in_test() {
        return Err(panic(
            "`interceptCommand` answers a command's runs in a test, under `skate test`; outside one a command runs its program",
        ));
    }
    let Value::Resource(resource) = vm.arg(args, 0) else {
        return Err(wrong("a command that isn't a `Command`"));
    };
    let id = resource.id;
    let handler = vm.arg(args, 1).clone();
    INTERCEPTS.with(|i| i.borrow_mut().insert(id, handler));
    Ok(Value::Null)
}

static NEXT: AtomicU64 = AtomicU64::new(1);

/// How many programs are running in this process now.
static RUNNING: AtomicUsize = AtomicUsize::new(0);

/// The process groups of the programs running now, for [`stop_all`].
fn groups() -> &'static Mutex<HashSet<i32>> {
    static GROUPS: OnceLock<Mutex<HashSet<i32>>> = OnceLock::new();
    GROUPS.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Stops every program running now, and what each started: for a host
/// that's ending, so no program outlives the runs that started it. As a
/// run's own time does: `SIGTERM`, so a program can tidy up (git removes
/// its lock files), then `SIGKILL` for what's left after [`GRACE`].
/// Returns once every program has gone, the run waiting for each having
/// reaped it, or the grace is over.
pub fn stop_all() {
    for group in running_groups() {
        signal(group, rustix::process::Signal::TERM);
    }
    let until = Instant::now() + GRACE;
    while !running_groups().is_empty() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    kill_all();
}

/// Kills every program running now, and what each started, with no
/// grace: for a second signal, which means now.
pub fn kill_all() {
    for group in running_groups() {
        signal(group, rustix::process::Signal::KILL);
    }
}

fn running_groups() -> Vec<i32> {
    groups()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .copied()
        .collect()
}

/// Forgets the settings of the `Command` handles `ids` (see
/// [`crate::end_run`]).
pub(crate) fn forget(ids: &[u64]) {
    settings()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|id, _| !ids.contains(id));
}

/// Forgets these `Command` handles' settings (see [`crate::retire`]).
pub(crate) fn retire(resources: &[Resource]) {
    let ids: Vec<u64> = resources
        .iter()
        .filter(|r| r.kind == "Command")
        .map(|r| r.id)
        .collect();
    forget(&ids);
}

fn configuration_error(vm: &Vm<'_>, reason: String) -> Value {
    let error = vm.std_record("ConfigurationError", &[("reason", Value::str(reason))]);
    Value::failure(error, Vec::new())
}

/// `Command.configure(program, environment, fixedArguments, directory,
/// timeout, maxOutputBytes)`.
fn configure(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let program = vm.arg(args, 0).as_str().to_string();
    let commands = commands();
    let Some((_, file)) = commands.listed.iter().find(|(p, _)| *p == program) else {
        return Ok(configuration_error(vm, unlisted(&commands, &program)));
    };
    let mut environment = Vec::new();
    if let Value::Map(variables) = vm.arg(args, 1) {
        for (name, value) in variables.iter() {
            let name = name.0.as_str().to_string();
            let value = value.as_str().to_string();
            if name.is_empty() || name.contains(['=', '\0']) {
                return Ok(configuration_error(
                    vm,
                    format!(
                        "`{name}` can't be an environment variable's name: a name is never empty and holds no `=` or NUL"
                    ),
                ));
            }
            if let Some(prefix) = ["LD_", "DYLD_"].iter().find(|p| name.starts_with(**p)) {
                return Ok(configuration_error(
                    vm,
                    format!(
                        "`{name}` can't be in a command's `environment`: if the program really needs it, list a wrapper script in `[commands] run` that sets it and then runs the program (a variable starting with `{prefix}` makes a program load a library of the setter's choosing before its own code)"
                    ),
                ));
            }
            if value.contains('\0') {
                return Ok(configuration_error(
                    vm,
                    format!(
                        "the environment variable `{name}` holds a NUL, which no program can be given"
                    ),
                ));
            }
            environment.push((name, value));
        }
    }
    let fixed_arguments: Vec<String> = match vm.arg(args, 2) {
        Value::Array(items) => items.iter().map(|a| a.as_str().to_string()).collect(),
        _ => return Err(wrong("a command's fixed arguments that aren't an array")),
    };
    if let Some(at) = fixed_arguments.iter().position(|a| a.contains('\0')) {
        return Ok(configuration_error(
            vm,
            format!(
                "fixed argument {} holds a NUL, which no program can be given",
                at + 1
            ),
        ));
    }
    // Checked against the grants as written, not against the disk: a
    // server configures its commands as it starts, perhaps before the
    // folder is made, and under `skate test` every test has a new one.
    // That it exists, and that no link leads out of it, is checked at
    // each run, as a run's own `directory` is.
    let directory = match vm.arg(args, 3) {
        Value::Null => None,
        other => {
            let text = other.as_str().to_string();
            if let Err(reason) = crate::files::check_folder(&text) {
                return Ok(configuration_error(vm, reason));
            }
            Some(text)
        }
    };
    let Some(timeout) = u64::try_from(vm.arg(args, 4).as_int())
        .ok()
        .filter(|micros| *micros > 0)
    else {
        return Err(panic("a command's `timeout` must be more than zero"));
    };
    let Ok(max_output) = u64::try_from(vm.arg(args, 5).as_int()) else {
        return Err(panic("a command's `maxOutputBytes` can't be negative"));
    };
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    settings().lock().unwrap_or_else(|e| e.into_inner()).insert(
        id,
        Arc::new(Settings {
            program: program.clone(),
            file: file.clone(),
            environment,
            fixed_arguments,
            directory,
            timeout: Duration::from_micros(timeout),
            max_output,
            maximum: commands.maximum,
        }),
    );
    crate::configured("Command", id);
    Ok(Value::Resource(Rc::new(Resource {
        id,
        kind: "Command".to_string(),
        settings: program,
        ty: None,
    })))
}

/// Why `program` may not run: the line to add, and the profile that
/// lacks it when another lists it.
fn unlisted(commands: &Commands, program: &str) -> String {
    let warning = "a program, once started, is outside every check Skate makes, so list only one you trust with what this process can reach";
    if let (Some(profile), Some((_, other))) = (
        &commands.profile,
        commands.elsewhere.iter().find(|(p, _)| p == program),
    ) {
        return format!(
            "`{program}` is in `[profiles.{other}.commands] run`, but not in the `{profile}` profile's, so the program may not run it here: add `'{program}'` to `[commands] run`, or to `[profiles.{profile}.commands] run` ({warning})"
        );
    }
    if commands.any {
        format!(
            "`{program}` isn't in `skate.toml`'s `[commands] run`, so the program may not run it: add `'{program}'` there ({warning})"
        )
    } else {
        format!(
            "`{program}` isn't in `skate.toml`'s `[commands] run`, so the program may not run it: add a `[commands]` section with `run = ['{program}']` ({warning})"
        )
    }
}

fn command_of(vm: &Vm<'_>, args: Args) -> Result<Arc<Settings>, Trap> {
    let Value::Resource(resource) = vm.arg(args, 0) else {
        return Err(wrong("a command that isn't a `Command`"));
    };
    settings()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&resource.id)
        .cloned()
        .ok_or_else(|| wrong("a `Command` this process didn't configure"))
}

fn start_error(vm: &Vm<'_>, program: &str, reason: String) -> Value {
    let error = vm.std_record(
        "StartError",
        &[
            ("program", Value::str(program)),
            ("reason", Value::str(reason)),
        ],
    );
    Value::failure(error, Vec::new())
}

/// Why a run was stopped, as `StopError`'s `reason` says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stopped {
    Time,
    Output,
    Signal,
}

impl Stopped {
    fn word(self) -> &'static str {
        match self {
            Stopped::Time => "time",
            Stopped::Output => "output",
            Stopped::Signal => "signal",
        }
    }
}

/// What a run came to, before it's a value.
enum Ended {
    Status {
        status: i32,
        output: Vec<u8>,
        error_output: Vec<u8>,
    },
    Stopped(Stopped),
}

/// `command.run(arguments, input, directory)`.
fn run(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let command = command_of(vm, args)?;
    let Value::Array(items) = vm.arg(args, 1) else {
        return Err(wrong("a command's arguments that aren't an array"));
    };
    // The command's own first, then the run's: everything below sees
    // the whole list.
    let arguments: Vec<String> = command
        .fixed_arguments
        .iter()
        .cloned()
        .chain(items.iter().map(|a| a.as_str().to_string()))
        .collect();
    let input = match vm.arg(args, 2) {
        Value::Bytes(input) => input.to_vec(),
        _ => Vec::new(),
    };
    let asked = match vm.arg(args, 3) {
        Value::Null => None,
        other => Some(other.as_str().to_string()),
    };
    let program = command.program.as_str();
    // A run names a folder inside the command's, or starts in it.
    let directory = asked.or_else(|| command.directory.clone());
    let Value::Resource(resource) = vm.arg(args, 0) else {
        return Err(wrong("a command that isn't a `Command`"));
    };
    // A handler counts only in a test, which clears its own as it ends.
    let in_test = crate::client::in_test();
    let intercepted = INTERCEPTS
        .with(|i| i.borrow().get(&resource.id).cloned())
        .filter(|_| in_test);
    let file = command.file.clone().filter(|_| !in_test);
    if intercepted.is_none() && file.is_none() {
        return Err(panic(format!(
            "a test ran `{program}` without `interceptCommand`: under `skate test` no program is ever started, so answer the command's runs with `interceptCommand(command, (arguments, input, directory) => …)` from `@skate.test`"
        )));
    }
    if let Some(at) = arguments.iter().position(|a| a.contains('\0')) {
        return Ok(start_error(
            vm,
            program,
            format!(
                "argument {} holds a NUL, which no program can be given",
                at + 1
            ),
        ));
    }
    // Where it starts: a folder the program may open, or one of its own
    // that's empty and that it can't write to.
    let empty;
    let folder = match &directory {
        Some(text) => match start_folder(text, command.directory.as_deref()) {
            Ok(folder) => folder,
            Err(reason) => return Ok(start_error(vm, program, reason)),
        },
        None if intercepted.is_some() => PathBuf::new(),
        None => {
            empty = match empty_folder() {
                Ok(empty) => empty,
                Err(error) => {
                    return Ok(start_error(
                        vm,
                        program,
                        format!("its empty folder couldn't be made: {error}"),
                    ));
                }
            };
            empty.path().to_path_buf()
        }
    };
    // Checked as the run would be, then answered by the test, so a test
    // sees the same `StartError`s production would.
    if let Some(handler) = intercepted {
        vm.log(Level::Debug, &format!("{program} arguments {arguments:?}"));
        let given = vec![
            Value::array(arguments.into_iter().map(Value::str).collect()),
            vm.arg(args, 2).clone(),
            directory.map_or(Value::Null, Value::str),
        ];
        return vm.call_value(&handler, given);
    }
    let Some(file) = file else {
        return Err(wrong("a run with no program to start"));
    };
    let timeout = vm.deadline().map_or(command.timeout, |deadline| {
        deadline
            .saturating_duration_since(Instant::now())
            .min(command.timeout)
    });
    if timeout.is_zero() {
        return Ok(stop_error(vm, program, Stopped::Time));
    }
    let Some(_slot) = Slot::take(command.maximum) else {
        return Ok(start_error(
            vm,
            program,
            format!(
                "{} programs are running already, the profile's `[commands] maximum`: try again later, or raise `maximum` under `[profiles.<name>.commands]`",
                command.maximum
            ),
        ));
    };
    // Only at `debug`: an argument can hold a token.
    vm.log(Level::Debug, &format!("{program} arguments {arguments:?}"));
    let started = Instant::now();
    let ended = match spawn(&command, &file, &arguments, &folder, input, timeout) {
        Ok(ended) => ended,
        Err(reason) => return Ok(start_error(vm, program, reason)),
    };
    let elapsed = started.elapsed();
    let millis = elapsed.as_millis();
    Ok(match ended {
        Ended::Status {
            status: 0,
            output,
            error_output,
        } => {
            vm.log(Level::Debug, &format!("{program} exit 0 {millis}ms"));
            vm.std_record(
                "CommandOutput",
                &[
                    ("output", Value::bytes(output)),
                    ("errorOutput", Value::bytes(error_output)),
                    (
                        "duration",
                        Value::Int(i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX)),
                    ),
                ],
            )
        }
        Ended::Status {
            status,
            output,
            error_output,
        } => {
            vm.log(
                Level::Warning,
                &format!("{program} exit {status} {millis}ms"),
            );
            let error = vm.std_record(
                "ExitError",
                &[
                    ("program", Value::str(program)),
                    ("status", Value::Int(i64::from(status))),
                    ("output", Value::bytes(output)),
                    ("errorOutput", Value::bytes(error_output)),
                ],
            );
            Value::failure(error, Vec::new())
        }
        Ended::Stopped(why) => {
            vm.log(
                Level::Warning,
                &format!("{program} stopped ({}) {millis}ms", why.word()),
            );
            stop_error(vm, program, why)
        }
    })
}

/// The folder `text` names for a run to start in, checked as
/// [`crate::files::folder`] checks it, and inside `within`, the
/// command's own, when it has one. Compared a part at a time, so
/// `mirrors2` isn't inside `mirrors`; and again once links are followed,
/// so none inside the command's folder leads out of it.
fn start_folder(text: &str, within: Option<&str>) -> Result<PathBuf, String> {
    let Some(within) = within else {
        return crate::files::folder(text);
    };
    if !crate::files::check_folder(text)?.starts_with(crate::files::check_folder(within)?) {
        return Err(format!(
            "`{text}` isn't `{within}` or a folder inside it, where this command was configured to start: name a folder inside `{within}`, or leave `directory` out to start in it"
        ));
    }
    let folder = crate::files::folder(text)?;
    let own = crate::files::folder(within)?;
    if !folder.starts_with(&own) {
        return Err(format!(
            "`{text}` is inside `{within}`, where this command was configured to start, but a symbolic link leads out of it to `{}`: remove the link",
            folder.display()
        ));
    }
    Ok(folder)
}

fn stop_error(vm: &Vm<'_>, program: &str, why: Stopped) -> Value {
    let error = vm.std_record(
        "StopError",
        &[
            ("program", Value::str(program)),
            ("reason", Value::str(why.word())),
        ],
    );
    Value::failure(error, Vec::new())
}

/// A place among the `maximum` that may run at once, given back when
/// it's dropped.
struct Slot;

impl Slot {
    fn take(maximum: usize) -> Option<Slot> {
        let mut running = RUNNING.load(Ordering::Acquire);
        while running < maximum {
            match RUNNING.compare_exchange(
                running,
                running + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(Slot),
                Err(now) => running = now,
            }
        }
        None
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::AcqRel);
    }
}

/// An empty folder of the runtime's own that the program can't write
/// to, removed when it's dropped.
fn empty_folder() -> std::io::Result<EmptyFolder> {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::Builder::new()
        .prefix("skate-command-")
        .tempdir()?;
    std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o555))?;
    Ok(EmptyFolder(Some(folder)))
}

struct EmptyFolder(Option<tempfile::TempDir>);

impl EmptyFolder {
    fn path(&self) -> &Path {
        self.0.as_ref().map_or(Path::new("/"), |f| f.path())
    }
}

impl Drop for EmptyFolder {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        if let Some(folder) = self.0.take() {
            let _ = std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o700));
            let _ = folder.close();
        }
    }
}

/// What the threads around a running program tell the one waiting.
enum Event {
    /// The program has ended; it's not yet reaped, so its process group
    /// can't be anyone else's.
    Ended,
    /// It wrote more than `maxOutputBytes`.
    TooMuch,
    /// One of its outputs is closed: everything it wrote there is read.
    Closed,
}

/// Starts `file` and waits for it, at most `timeout`: what it ended
/// with, or why it didn't start.
fn spawn(
    command: &Settings,
    file: &Path,
    arguments: &[String],
    folder: &Path,
    input: Vec<u8>,
    timeout: Duration,
) -> Result<Ended, String> {
    let mut child = std::process::Command::new(file)
        .args(arguments)
        .env_clear()
        .envs(command.environment.iter().map(|(n, v)| (n, v)))
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Its own group, so a signal to the group reaches what it starts.
        .process_group(0)
        .spawn()
        .map_err(|error| format!("it couldn't be started: {error}"))?;
    let Ok(pid) = i32::try_from(child.id()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("its process id was out of range".to_string());
    };
    groups()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(pid);
    let (events, received) = mpsc::channel();
    // Its input is written on a thread of its own, so a program that
    // writes before it reads can't stall the run. One that never reads
    // it is ended all the same, which closes the pipe.
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let written = Arc::new(AtomicU64::new(0));
    let output = Arc::new(Mutex::new(Vec::new()));
    let error_output = Arc::new(Mutex::new(Vec::new()));
    if let Some(pipe) = child.stdout.take() {
        collect(pipe, &output, &written, command.max_output, events.clone());
    }
    if let Some(pipe) = child.stderr.take() {
        collect(
            pipe,
            &error_output,
            &written,
            command.max_output,
            events.clone(),
        );
    }
    {
        let events = events.clone();
        std::thread::spawn(move || {
            wait_without_reaping(pid);
            let _ = events.send(Event::Ended);
        });
    }
    drop(events);
    let deadline = Instant::now() + timeout;
    let mut closed = 0;
    let mut stopped = None;
    let mut ended = false;
    // Until it ends, runs out of time or writes too much.
    while !ended && stopped.is_none() {
        match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Event::Ended) => ended = true,
            Ok(Event::TooMuch) => stopped = Some(Stopped::Output),
            Ok(Event::Closed) => closed += 1,
            Err(mpsc::RecvTimeoutError::Timeout) => stopped = Some(Stopped::Time),
            Err(mpsc::RecvTimeoutError::Disconnected) => ended = true,
        }
    }
    if !ended {
        signal(pid, rustix::process::Signal::TERM);
        let grace = Instant::now() + GRACE;
        while !ended {
            match received.recv_timeout(grace.saturating_duration_since(Instant::now())) {
                Ok(Event::Ended) | Err(mpsc::RecvTimeoutError::Disconnected) => ended = true,
                Ok(Event::Closed) => closed += 1,
                Ok(Event::TooMuch) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => break,
            }
        }
        if !ended {
            signal(pid, rustix::process::Signal::KILL);
        }
    }
    // What it started goes with it. Its process isn't reaped yet, so the
    // group's id is still its own and can't name anyone else's.
    signal(pid, rustix::process::Signal::KILL);
    let status = child.wait();
    groups()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&pid);
    // Everything in the group is gone, so its outputs close; a process
    // that left the group and kept one open isn't waited for long.
    let drained = Instant::now() + GRACE;
    while closed < 2 {
        match received.recv_timeout(drained.saturating_duration_since(Instant::now())) {
            Ok(Event::Closed) => closed += 1,
            Ok(Event::TooMuch) => stopped = stopped.or(Some(Stopped::Output)),
            Ok(Event::Ended) => {}
            Err(_) => break,
        }
    }
    if written.load(Ordering::Acquire) > command.max_output {
        stopped = stopped.or(Some(Stopped::Output));
    }
    if let Some(why) = stopped {
        return Ok(Ended::Stopped(why));
    }
    let status = status.map_err(|error| format!("its end couldn't be read: {error}"))?;
    match status.code() {
        Some(code) => Ok(Ended::Status {
            status: code,
            output: std::mem::take(&mut *output.lock().unwrap_or_else(|e| e.into_inner())),
            error_output: std::mem::take(
                &mut *error_output.lock().unwrap_or_else(|e| e.into_inner()),
            ),
        }),
        // Ended by a signal it was sent from elsewhere.
        None => Ok(Ended::Stopped(Stopped::Signal)),
    }
}

/// Reads `pipe` into `into` on a thread of its own, counting what it
/// reads in `written` with the program's other output: past `max`, it
/// says so and stops reading. Says when the pipe is closed.
fn collect(
    mut pipe: impl Read + Send + 'static,
    into: &Arc<Mutex<Vec<u8>>>,
    written: &Arc<AtomicU64>,
    max: u64,
    events: mpsc::Sender<Event>,
) {
    let into = Arc::clone(into);
    let written = Arc::clone(written);
    std::thread::spawn(move || {
        let mut chunk = [0u8; 16 * 1024];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let total = written.fetch_add(n as u64, Ordering::AcqRel) + n as u64;
                    if total > max {
                        let _ = events.send(Event::TooMuch);
                        break;
                    }
                    into.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .extend_from_slice(&chunk[..n]);
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let _ = events.send(Event::Closed);
    });
}

/// Sends `signal` to the process group `group` leads. A group that has
/// gone changes nothing.
fn signal(group: i32, signal: rustix::process::Signal) {
    if let Some(group) = rustix::process::Pid::from_raw(group) {
        let _ = rustix::process::kill_process_group(group, signal);
    }
}

/// Waits for `pid` to end, leaving it to be reaped, so its id (and its
/// group's) stays its own until then.
fn wait_without_reaping(pid: i32) {
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
    let Some(pid) = Pid::from_raw(pid) else {
        return;
    };
    while let Err(rustix::io::Errno::INTR) = waitid(
        WaitId::Pid(pid),
        WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
    ) {}
}

#[cfg(test)]
mod tests {
    use super::Slot;

    /// `maximum` may run at once: the one after them is refused, and a
    /// place given back is taken again. With 2, a limit that let one
    /// more through, or counted one fewer, fails here.
    #[test]
    fn only_maximum_run_at_once() {
        let first = Slot::take(2).expect("the first");
        let second = Slot::take(2).expect("the second");
        assert!(Slot::take(2).is_none(), "a third ran");
        drop(first);
        let third = Slot::take(2).expect("a place given back");
        assert!(Slot::take(2).is_none(), "a third ran");
        drop((second, third));
        assert!(Slot::take(1).is_some());
    }
}
