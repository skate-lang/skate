//! `Command` under `skate run`, against real programs: what arrives at
//! the program (its arguments, its input, its environment and where it
//! starts), what comes back (its output and its status), and that it
//! ends when its time does, leaving nothing behind. The programs are
//! small shell scripts written into each test's folder, listed in
//! `[commands] run` by their absolute paths. The checks on `skate.toml`
//! are `skate-config`'s and `skate-check`'s; the run's own deadline is
//! `skate-program`'s `tests/command.rs`.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

/// A project in a new folder: `skate.toml` with `config` after its
/// `[project]` table (`{bin}` standing for the folder of programs), the
/// script `src/main.sk8`, and each of `programs` in `bin/`, executable.
fn project(config: &str, script: &str, programs: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    // The folder as programs see it, with macOS's `/var` link followed,
    // so an entry is the path a program reports.
    let root = dir.path().canonicalize().unwrap();
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for (name, text) in programs {
        let at = bin.join(name);
        std::fs::write(&at, text).unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n{}",
            skate_config::read_current_minor(),
            config.replace("{bin}", bin.to_str().unwrap())
        ),
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/main.sk8"), script).unwrap();
    dir
}

/// `skate run src/main.sk8 --bin <bin>`, with `SECRET=1` in its own
/// environment: no program it runs may see it.
fn run(dir: &Path) -> Output {
    let bin = dir.canonicalize().unwrap().join("bin");
    Command::new(env!("CARGO_BIN_EXE_skate-run"))
        .args(["src/main.sk8", bin.to_str().unwrap()])
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .env("SECRET", "1")
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Each argument on a line of its own, in brackets, then how many: an
/// argument split, joined or expanded shows.
const ARGS: &str = "#!/bin/sh\nfor argument in \"$@\"; do printf '[%s]\\n' \"$argument\"; done\nprintf 'count %s\\n' \"$#\"\n";

/// Writes to both outputs, then ends with status 3.
const FAIL: &str = "#!/bin/sh\nprintf 'partial'\nprintf 'it broke' >&2\nexit 3\n";

/// What a run shows, as one line.
const SHOW: &str = "constant show = (ran: Result<CommandOutput, RunError>): string => match (ran) {
    failed: ExitError => `ExitError {failed.status} output={string(failed.output) ?? panic('text')} errorOutput={string(failed.errorOutput) ?? panic('text')}`,
    failed: StartError => `StartError {failed.reason}`,
    failed: StopError => `StopError {failed.reason}: {failed.message}`,
    done: CommandOutput => `ok {string(done.output) ?? panic('text')}`,
};
";

const IMPORTS: &str =
    "import @skate.command [Command, RunError, CommandOutput, ExitError, StartError, StopError];
import @skate.io [print];
import @skate.timestamp [Duration];
";

/// Arguments arrive one each, as written: a space, a `;` and a `$` in
/// one argument don't split it, end it or expand it, and one starting
/// with `-` is still an argument. Input comes back byte for byte, a NUL
/// and a byte over 127 included (as text they'd be lost). A status of 3
/// is an `ExitError` holding 3 and both outputs. A child printing its
/// environment prints exactly the map given, though `skate run` itself
/// was started with `SECRET=1`.
#[test]
fn a_program_gets_its_arguments_input_and_environment_exactly() {
    let script = format!(
        "{IMPORTS}
{SHOW}
export constant main = (bin: string): void => {{
    constant arguments = Command.configure(`{{bin}}/args`) ?? panic('args');
    print(show(arguments.run(['one', 'two words; $HOME', '-three'])));
    constant cat = Command.configure('/bin/cat') ?? panic('cat');
    constant echoed = cat.run([], input = bytes.fromHex('00ff7f0a41') ?? panic('hex')) ?? panic('cat ran');
    print(`echoed {{echoed.output.toHex()}}`);
    constant failing = Command.configure(`{{bin}}/fail`) ?? panic('fail');
    print(show(failing.run([])));
    constant env = Command.configure(
        '/usr/bin/env',
        environment = Map({{ LANG: 'C', TOKEN: 'abc' }}),
    ) ?? panic('env');
    print(show(env.run([])));
}};
"
    );
    let dir = project(
        "[commands]\nrun = ['{bin}/args', '/bin/cat', '{bin}/fail', '/usr/bin/env']\n",
        &script,
        &[("args", ARGS), ("fail", FAIL)],
    );
    let output = run(dir.path());
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "ok [one]\n[two words; $HOME]\n[-three]\ncount 3\n\n\
         echoed 00ff7f0a41\n\
         ExitError 3 output=partial errorOutput=it broke\n\
         ok LANG=C\nTOKEN=abc\n\n"
    );
}

/// Writes its own process id and its child's to the folder it's given,
/// then waits far longer than any test.
const SPAWNER: &str = "#!/bin/sh\n/bin/sleep 300 &\necho $! > \"$1/grandchild\"\necho $$ > \"$1/child\"\n/bin/sleep 301\n";

/// Whether process `pid` still exists: `kill -0` finds it.
fn alive(pid: &str) -> bool {
    Command::new("/bin/kill")
        .args(["-0", pid.trim()])
        .output()
        .unwrap()
        .status
        .success()
}

/// A program that runs past its `timeout` is stopped with a `StopError`
/// saying `'time'`, and so is the program it started: neither is left
/// running, which the test looks for by their process ids. It's stopped
/// at its timeout, not when its sleep would end.
#[test]
fn a_program_past_its_timeout_is_stopped_with_what_it_started() {
    let pids = tempfile::tempdir().unwrap();
    let script = format!(
        "{IMPORTS}
{SHOW}
export constant main = (bin: string, pids: string): void => {{
    constant spawner = Command.configure(`{{bin}}/spawner`, timeout = Duration.fromSeconds(1)) ?? panic('spawner');
    print(show(spawner.run([pids])));
}};
"
    );
    let dir = project(
        "[commands]\nrun = ['{bin}/spawner']\n",
        &script,
        &[("spawner", SPAWNER)],
    );
    let started = Instant::now();
    let bin = dir.path().canonicalize().unwrap().join("bin");
    let output = Command::new(env!("CARGO_BIN_EXE_skate-run"))
        .args([
            "src/main.sk8",
            bin.to_str().unwrap(),
            pids.path().to_str().unwrap(),
        ])
        .current_dir(dir.path())
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    let took = started.elapsed();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "StopError time: spawner was stopped: it ran out of time\n"
            .replace("spawner was", &format!("{}/spawner was", bin.display()))
    );
    assert!(took < Duration::from_secs(20), "it took {took:?}");
    let child = std::fs::read_to_string(pids.path().join("child")).unwrap();
    let grandchild = std::fs::read_to_string(pids.path().join("grandchild")).unwrap();
    assert!(!alive(&child), "the program {child} is still running");
    assert!(
        !alive(&grandchild),
        "the program it started, {grandchild}, is still running"
    );
}

/// Writes `$1` spaces to standard output and `$2` to standard error.
const EMIT: &str = "#!/bin/sh\nprintf '%*s' \"$1\" ''\nprintf '%*s' \"$2\" '' >&2\n";

/// Output of exactly `maxOutputBytes`, the two outputs together, is
/// returned; one byte more, on either, is a `StopError` saying
/// `'output'`. 4 and 6 fill 10; 4 and 7 (or 11 on one) don't fit, so a
/// limit counted on each output alone would pass them.
#[test]
fn output_up_to_max_output_bytes_is_returned_and_one_byte_more_stops_it() {
    let script = format!(
        "{IMPORTS}
export constant main = (bin: string): void => {{
    constant emit = Command.configure(`{{bin}}/emit`, maxOutputBytes = 10) ?? panic('emit');
    for (constant counts in [['4', '6'], ['10', '0'], ['4', '7'], ['0', '11']]) {{
        constant shown = match (emit.run(counts)) {{
            failed: StopError => `StopError {{failed.reason}}`,
            failed: Error => failed.message,
            done: CommandOutput => `ok {{done.output.length}}+{{done.errorOutput.length}}`,
        }};
        print(shown);
    }}
}};
"
    );
    let dir = project(
        "[commands]\nrun = ['{bin}/emit']\n",
        &script,
        &[("emit", EMIT)],
    );
    let output = run(dir.path());
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "ok 4+6\nok 10+0\nStopError output\nStopError output\n"
    );
}

/// Prints the folder it starts in, what's in it, and whether it can
/// write there; only shell builtins, since it's given no `PATH`.
const WHERE: &str = "#!/bin/sh\npwd\nfor name in * .[!.]*; do [ -e \"$name\" ] && echo \"has $name\"; done\nif ( : > probe ) 2>/dev/null; then echo writable; else echo read-only; fi\n";

/// With no `directory`, a program starts in an empty folder it can't
/// write to, never the script's own; a `directory` `[files]` lists is
/// where it starts; one it doesn't list is a `StartError` naming the
/// line to add, and the program doesn't run.
#[test]
fn a_program_starts_in_an_empty_folder_or_one_files_grants() {
    let script = format!(
        "{IMPORTS}
{SHOW}
export constant main = (bin: string): void => {{
    constant at = Command.configure(`{{bin}}/where`) ?? panic('where');
    print(show(at.run([])));
    print(show(at.run([], directory = 'work')));
    print(show(at.run([], directory = 'secrets')));
}};
"
    );
    let dir = project(
        "[files]\nread = ['work/']\n\n[commands]\nrun = ['{bin}/where']\n",
        &script,
        &[("where", WHERE)],
    );
    std::fs::create_dir(dir.path().join("work")).unwrap();
    std::fs::write(dir.path().join("work/notes.txt"), "").unwrap();
    std::fs::create_dir(dir.path().join("secrets")).unwrap();
    let output = run(dir.path());
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    let lines: Vec<&str> = text.lines().collect();
    // Its own folder, which it can't write to and nothing is in.
    assert!(
        lines[0].starts_with("ok ") && lines[0].contains("skate-command-"),
        "{text}"
    );
    assert_eq!(lines[1], "read-only", "{text}");
    let work = dir.path().canonicalize().unwrap().join("work");
    assert_eq!(lines[2], "", "{text}");
    assert_eq!(lines[3], format!("ok {}", work.display()), "{text}");
    assert_eq!(lines[4], "has notes.txt", "{text}");
    assert_eq!(lines[5], "writable", "{text}");
    assert_eq!(
        lines[7],
        "StartError `secrets` isn't a folder `skate.toml`'s `[files]` lists, so a program may not start in it: add `'secrets/'` to `[files] read`, or to `write` if the program writes there",
        "{text}"
    );
    assert!(!dir.path().join("secrets/probe").exists());
    // The empty folder is gone once the run ends.
    let empty = lines[0].trim_start_matches("ok ");
    assert!(!Path::new(empty).exists(), "{empty} was left behind");
}

/// A command's `fixedArguments` reach the program first and the run's
/// follow, so with `--` last among them a run's `--upload-pack=…`
/// arrives after it, where git reads a repository, not an option. A NUL
/// is numbered by its place in the whole list: the run's second
/// argument is the fifth, not the second.
#[test]
fn fixed_arguments_come_before_a_runs_own() {
    let script = format!(
        "{IMPORTS}
{SHOW}
export constant main = (bin: string): void => {{
    constant fetch = Command.configure(
        `{{bin}}/args`,
        fixedArguments = ['fetch', '--no-tags', '--'],
    ) ?? panic('args');
    print(show(fetch.run(['--upload-pack=touch ran', 'origin'])));
    print(show(fetch.run(['origin', `a{{'\\u{{0}}'}}`])));
}};
"
    );
    let dir = project(
        "[commands]\nrun = ['{bin}/args']\n",
        &script,
        &[("args", ARGS)],
    );
    let output = run(dir.path());
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "ok [fetch]\n[--no-tags]\n[--]\n[--upload-pack=touch ran]\n[origin]\ncount 5\n\n\
         StartError argument 5 holds a NUL, which no program can be given\n"
    );
}

/// Prints the folder it starts in, and leaves a file there.
const HERE: &str = "#!/bin/sh\npwd\n: > ran-here\n";

/// A command configured with a `directory` starts there when a run
/// names none, and a run may name that folder or one inside it. The
/// folders are compared a part at a time: `mirrors2`, which `[files]`
/// grants and whose name starts with `mirrors`, is refused, and so is a
/// link inside `mirrors` that leads to it; the program doesn't run in
/// it. A folder `[files]` doesn't grant is refused at `configure`, with
/// the line to add; one that doesn't exist yet is configured, and
/// refused by the run.
#[test]
fn a_command_with_a_directory_runs_only_there_or_inside_it() {
    let script = format!(
        "{IMPORTS}
{SHOW}
export constant main = (bin: string): void => {{
    constant here = Command.configure(`{{bin}}/here`, directory = 'mirrors') ?? panic('here');
    print(show(here.run([])));
    print(show(here.run([], directory = 'mirrors')));
    print(show(here.run([], directory = 'mirrors/app')));
    print(show(here.run([], directory = 'mirrors2')));
    print(show(here.run([], directory = 'mirrors/out')));
    for (constant folder in ['secrets', 'mirrors/later']) {{
        constant shown = match (Command.configure(`{{bin}}/here`, directory = folder)) {{
            failed: Error => failed.message,
            command: Command => show(command.run([])),
        }};
        print(shown);
    }}
}};
"
    );
    let dir = project(
        "[files]\nread = ['mirrors/', 'mirrors2/']\n\n[commands]\nrun = ['{bin}/here']\n",
        &script,
        &[("here", HERE)],
    );
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("mirrors/app")).unwrap();
    std::fs::create_dir(root.join("mirrors2")).unwrap();
    std::os::unix::fs::symlink("../mirrors2", root.join("mirrors/out")).unwrap();
    let output = run(dir.path());
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let root = root.display();
    assert_eq!(
        stdout(&output),
        format!(
            "ok {root}/mirrors\n\n\
             ok {root}/mirrors\n\n\
             ok {root}/mirrors/app\n\n\
             StartError `mirrors2` isn't `mirrors` or a folder inside it, where this command was configured to start: name a folder inside `mirrors`, or leave `directory` out to start in it\n\
             StartError `mirrors/out` is inside `mirrors`, where this command was configured to start, but a symbolic link leads out of it to `{root}/mirrors2`: remove the link\n\
             `secrets` isn't a folder `skate.toml`'s `[files]` lists, so a program may not start in it: add `'secrets/'` to `[files] read`, or to `write` if the program writes there\n\
             StartError `mirrors/later` isn't a folder that exists\n"
        )
    );
    assert!(dir.path().join("mirrors/app/ran-here").exists());
    assert!(
        !dir.path().join("mirrors2/ran-here").exists(),
        "the program ran outside its command's folder"
    );
}

/// An environment variable starting with `LD_` or `DYLD_` is refused at
/// `configure`, saying why and what to do instead. The prefixes are
/// exact: `LDFLAGS`, `ld_preload` and `XLD_PRELOAD` reach the program.
#[test]
fn a_loader_variable_is_refused_in_an_environment() {
    let script = format!(
        "{IMPORTS}
{SHOW}
export constant main = (bin: string): void => {{
    constant environments = [
        Map({{ LD_PRELOAD: 'own.so' }}),
        Map({{ DYLD_INSERT_LIBRARIES: 'own.dylib' }}),
        Map({{ LDFLAGS: '-L.', ld_preload: 'own.so', XLD_PRELOAD: 'own.so' }}),
    ];
    for (constant environment in environments) {{
        constant shown = match (Command.configure('/usr/bin/env', environment = environment)) {{
            failed: Error => failed.message,
            command: Command => show(command.run([])),
        }};
        print(shown);
    }}
}};
"
    );
    let dir = project("[commands]\nrun = ['/usr/bin/env']\n", &script, &[]);
    let output = run(dir.path());
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "`LD_PRELOAD` can't be in a command's `environment`: if the program really needs it, list a wrapper script in `[commands] run` that sets it and then runs the program (a variable starting with `LD_` makes a program load a library of the setter's choosing before its own code)\n\
         `DYLD_INSERT_LIBRARIES` can't be in a command's `environment`: if the program really needs it, list a wrapper script in `[commands] run` that sets it and then runs the program (a variable starting with `DYLD_` makes a program load a library of the setter's choosing before its own code)\n\
         ok LDFLAGS=-L.\nXLD_PRELOAD=own.so\nld_preload=own.so\n\n"
    );
}

/// Leaves a file behind if it ever runs.
const MARKER: &str = "#!/bin/sh\n: > \"$(dirname \"$0\")/../ran\"\n";

/// Two programs listed: a `Command` for the first can't be made to run
/// the second by any argument, since no argument reaches a shell. Each
/// way a shell would run it arrives as plain text instead, and the
/// second leaves no trace. The near miss this tells apart is a command
/// line handed to `sh -c`, which runs every one of these.
#[test]
fn no_argument_makes_one_listed_program_run_another() {
    let script = format!(
        "{IMPORTS}
{SHOW}
export constant main = (bin: string): void => {{
    constant arguments = Command.configure(`{{bin}}/args`) ?? panic('args');
    constant marker = `{{bin}}/marker`;
    print(show(arguments.run([
        `; {{marker}}`,
        `$({{marker}})`,
        `\\`{{marker}}\\``,
        `| {{marker}}`,
        `&& {{marker}}`,
        `{{'\\n'}}{{marker}}`,
        marker,
    ])));
}};
"
    );
    let dir = project(
        "[commands]\nrun = ['{bin}/args', '{bin}/marker']\n",
        &script,
        &[("args", ARGS), ("marker", MARKER)],
    );
    let output = run(dir.path());
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let marker = dir.path().canonicalize().unwrap().join("bin/marker");
    let marker = marker.display();
    assert_eq!(
        stdout(&output),
        format!(
            "ok [; {marker}]\n[$({marker})]\n[`{marker}`]\n[| {marker}]\n[&& {marker}]\n[\n{marker}]\n[{marker}]\ncount 7\n\n"
        )
    );
    assert!(!dir.path().join("ran").exists(), "the second program ran");
}

/// A program that isn't listed is refused at `configure`, with the line
/// to add; one only another profile lists names the profile that lacks
/// it; and a listed program that isn't there stops the script before it
/// runs, saying which.
#[test]
fn a_program_must_be_listed_and_installed() {
    let script = format!(
        "{IMPORTS}
export constant main = (bin: string): void => {{
    for (constant program in [`{{bin}}/args`, 'tidy']) {{
        constant shown = match (Command.configure(program)) {{
            failed: Error => failed.message,
            Command => 'configured',
        }};
        print(shown);
    }}
}};
"
    );
    let dir = project(
        "[profiles.development.commands]\nrun = ['tidy']\n",
        &script,
        &[("args", ARGS)],
    );
    let output = run(dir.path());
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let args = dir.path().canonicalize().unwrap().join("bin/args");
    assert_eq!(
        stdout(&output),
        format!(
            "`{args}` isn't in `skate.toml`'s `[commands] run`, so the program may not run it: add `'{args}'` there (a program, once started, is outside every check Skate makes, so list only one you trust with what this process can reach)\n\
             `tidy` is in `[profiles.development.commands] run`, but not in the `production` profile's, so the program may not run it here: add `'tidy'` to `[commands] run`, or to `[profiles.production.commands] run` (a program, once started, is outside every check Skate makes, so list only one you trust with what this process can reach)\n",
            args = args.display()
        )
    );

    let dir = project(
        "[commands]\nrun = ['skate-no-such-program']\n",
        &format!("{IMPORTS}\nexport constant main = (bin: string): void => print('ran');\n"),
        &[],
    );
    let output = run(dir.path());
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(stdout(&output), "", "the script didn't run");
    assert!(
        stderr(&output).contains(
            "`skate-no-such-program` is listed in `skate.toml`'s `[commands] run`, but no program of that name is on `PATH`"
        ),
        "{}",
        stderr(&output)
    );
}

/// `interceptCommand` belongs to a test: a script that calls it is
/// stopped saying so, and the command it named still runs its program
/// as before, so no script can swap a program's answers for its own.
#[test]
fn a_script_cannot_intercept_a_command() {
    let script = format!(
        "{IMPORTS}
import @skate.test [interceptCommand];

export constant main = (bin: string): void => {{
    constant marker = Command.configure(`{{bin}}/marker`) ?? panic('marker');
    interceptCommand(marker, (arguments, input, directory) => ok(CommandOutput({{
        output: bytes('answered'),
        errorOutput: bytes(''),
        duration: Duration.fromSeconds(0),
    }})));
    marker.run([]) ?? panic('ran');
}};
"
    );
    let dir = project(
        "[commands]\nrun = ['{bin}/marker']\n",
        &script,
        &[("marker", MARKER)],
    );
    let output = run(dir.path());
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(
        stderr(&output).contains(
            "`interceptCommand` answers a command's runs in a test, under `skate test`; outside one a command runs its program"
        ),
        "{}",
        stderr(&output)
    );
    assert!(
        !dir.path().join("ran").exists(),
        "the script went on past the refusal"
    );
}

/// Says it started, then waits; on `SIGTERM` it leaves `tidied` behind,
/// as git removes its lock files, and ends.
const TIDY: &str = "#!/bin/sh\ntrap ': > \"$1/tidied\"; exit 0' TERM\necho $$ > \"$1/child\"\nwhile :; do /bin/sleep 0.1; done\n";

/// Says it started, then waits, deaf to `SIGTERM`.
const DEAF: &str =
    "#!/bin/sh\ntrap '' TERM\necho $$ > \"$1/child\"\nwhile :; do /bin/sleep 0.1; done\n";

/// `skate run` on `program` in `bin/`, given `pids`, sent `signals`
/// SIGTERMs once the program has said it started; gives how long the
/// script took to end after the first, and the program's process id.
fn stop_script(program: (&str, &str), signals: usize) -> (Duration, String, tempfile::TempDir) {
    let pids = tempfile::tempdir().unwrap();
    let script = format!(
        "{IMPORTS}
{SHOW}
export constant main = (bin: string, pids: string): void => {{
    constant program = Command.configure(`{{bin}}/{}`, timeout = Duration.fromSeconds(60)) ?? panic('program');
    print(show(program.run([pids])));
}};
",
        program.0
    );
    let dir = project(
        &format!("[commands]\nrun = ['{{bin}}/{}']\n", program.0),
        &script,
        &[program],
    );
    let bin = dir.path().canonicalize().unwrap().join("bin");
    let mut child = Command::new(env!("CARGO_BIN_EXE_skate-run"))
        .args([
            "src/main.sk8",
            bin.to_str().unwrap(),
            pids.path().to_str().unwrap(),
        ])
        .current_dir(dir.path())
        .env("NO_COLOR", "1")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let started = pids.path().join("child");
    let waited = Instant::now();
    while !started.exists() {
        assert!(
            waited.elapsed() < Duration::from_secs(20),
            "the program never started"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // Its pid is written; its trap was set before.
    std::thread::sleep(Duration::from_millis(100));
    let signalled = Instant::now();
    for _ in 0..signals {
        Command::new("/bin/kill")
            .args(["-TERM", &child.id().to_string()])
            .status()
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait().unwrap();
    let took = signalled.elapsed();
    let pid = std::fs::read_to_string(&started).unwrap();
    (took, pid, pids)
}

/// A script that's stopped stops its programs as a run's own time does:
/// `SIGTERM` first, so a program that tidies up on it gets to (with
/// `SIGKILL` at once, as before, `tidied` is never written); one deaf
/// to it is killed two seconds later; and a second signal kills at
/// once, without the two seconds.
#[test]
fn a_stopped_script_lets_its_programs_tidy_up() {
    let (_, pid, pids) = stop_script(("tidy", TIDY), 1);
    assert!(
        pids.path().join("tidied").exists(),
        "the program wasn't let tidy up"
    );
    assert!(!alive(&pid), "the program {pid} is still running");

    let (took, pid, _pids) = stop_script(("deaf", DEAF), 1);
    assert!(!alive(&pid), "the program {pid} is still running");
    assert!(
        took >= Duration::from_millis(1900),
        "killed before its grace: {took:?}"
    );

    let (took, pid, _pids) = stop_script(("deaf", DEAF), 2);
    assert!(!alive(&pid), "the program {pid} is still running");
    assert!(
        took < Duration::from_millis(1500),
        "a second signal waited: {took:?}"
    );
}
