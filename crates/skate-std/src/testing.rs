//! `@skate.test`: `describe`, `test` and the assertions. A test runner puts
//! a [`Recorder`] in the VM's host slot; `test` runs each test as a run of
//! its own and records whether it passed.

use skate_vm::{Args, Trap, TrapKind, Value, Vm, equal};

use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.test.describe", describe),
    ("@skate.test.test", test),
    ("@skate.test.assert", assert),
    ("@skate.test.assertEqual", assert_equal),
    ("@skate.test.readLog", read_log),
];

/// The entries the run captured, oldest first: none unless its host
/// captures them, as the test runner does.
fn read_log(vm: &mut Vm<'_>, _args: Args) -> Result<Value, Trap> {
    let entries = vm
        .logged()
        .to_vec()
        .into_iter()
        .map(|entry| {
            vm.std_record(
                "LogEntry",
                &[
                    ("level", Value::str(entry.level.name())),
                    ("message", Value::str(entry.message)),
                ],
            )
        })
        .collect();
    Ok(Value::array(entries))
}

/// What a test file's run found: each test, by its `describe` names and
/// its own, and how it ended.
#[derive(Debug, Default)]
pub struct Recorder {
    path: Vec<String>,
    pub tests: Vec<TestResult>,
}

#[derive(Debug)]
pub struct TestResult {
    /// The enclosing `describe` names, then the test's own.
    pub name: Vec<String>,
    /// Why it failed: a failed assertion, or any other trap.
    pub failure: Option<Trap>,
    /// What it logged, every level, oldest first: shown when it fails.
    pub log: Vec<skate_vm::Logged>,
    /// The folder it ran in, kept because it failed: `None` if it
    /// passed, or never needed one (it opened no file).
    pub folder: Option<std::path::PathBuf>,
}

fn recorder<'a>(vm: &'a mut Vm<'_>) -> Result<&'a mut Recorder, Trap> {
    vm.host_mut::<Recorder>()
        .ok_or_else(|| wrong("`describe` or `test` ran outside the test runner"))
}

fn describe(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let name = vm.arg(args, 0).as_str().to_string();
    let body = vm.take_arg(args, 1);
    recorder(vm)?.path.push(name);
    let result = vm.call_value(&body, Vec::new());
    recorder(vm)?.path.pop();
    result.map(|_| Value::Null)
}

/// A test's `files`, each path given the embedded file's bytes, in the
/// test's folder: the runner's doing, not the program's, so no grant is
/// needed or loosened.
fn place_files(vm: &Vm<'_>, files: &Value) -> Result<(), Trap> {
    let Value::Map(files) = files else {
        return Err(wrong("a test's `files` that isn't a map"));
    };
    for (path, file) in files.iter() {
        let Value::Bytes(contents) = vm.field(file, "storedContents") else {
            return Err(wrong("a test's file that isn't an embedded file"));
        };
        crate::files::place_fixture(path.0.as_str(), &contents)
            .map_err(|why| Trap::new(TrapKind::Panic, why))?;
    }
    Ok(())
}

fn test(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let name = vm.arg(args, 0).as_str().to_string();
    let body = vm.take_arg(args, 1);
    let mut full = recorder(vm)?.path.clone();
    full.push(name);
    let depth = vm.depth();
    // Each test's entries are its own: `readLog()` in it, and its report,
    // see what it logged and nothing from before it.
    vm.take_logged();
    let outer = crate::client::enter_test();
    // Each test's relative paths start at a fresh, empty folder of its
    // own, so it makes the files it needs and sees no other test's.
    crate::files::enter_test();
    // The files it declared are there before its body runs; one that
    // can't be is the test's failure, and the body doesn't run.
    let mut failure = place_files(vm, vm.arg(args, 2)).err();
    if failure.is_none() {
        failure = crate::stopping_writers(|| vm.call_value_as_run(&body, Vec::new())).err();
    }
    crate::client::leave_test(outer);
    // The files it left open are closed, and what they held back
    // written, before its folder goes or is shown.
    crate::io_files::close_all(&mut |message| vm.log(skate_log::Level::Warning, message));
    // Its temporary folders go now, whether it passed or failed.
    crate::files::remove_temporary_folders(&mut |message| {
        vm.log(skate_log::Level::Warning, message)
    });
    let log = vm.take_logged();
    // Each test starts with no connections: an in-memory database is
    // empty again. Nor does it see another test's intercepts.
    crate::sql::release();
    if let Some(folder) = crate::files::test_folder() {
        crate::sql::close_pooled_in(&folder);
    }
    // Its folder is removed, unless it failed: then it's kept, and the
    // report shows where.
    let folder = crate::files::leave_test(failure.is_some());
    crate::client::release();
    // Nor its timers, and its clock is the real one again.
    crate::timers::release_test();
    // Nor its subscriptions, and it intercepts no channels until it says.
    crate::channel::release_test();
    // Nor its commands' handlers.
    crate::command::release_test();
    // Its rate limiters start empty.
    crate::ratelimit::release_test();
    // The trace from the test's body inwards: the runner's own calls
    // (the file's top level, `describe`) say nothing about the failure.
    if let Some(trap) = &mut failure {
        let keep = trap.stack.len().saturating_sub(depth);
        trap.stack.truncate(keep);
        if let Some(test) = trap.stack.last_mut() {
            test.function = format!("test('{}')", full.last().map_or("", String::as_str));
        }
    }
    // The time and memory limits stop the test, not the file: so does
    // anything else that stops it, except a bug in Skate itself.
    if let Some(trap) = &failure
        && trap.kind == TrapKind::Internal
    {
        return Err(trap.clone());
    }
    recorder(vm)?.tests.push(TestResult {
        name: full,
        failure,
        log,
        folder,
    });
    Ok(Value::Null)
}

fn assert(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    if vm.arg(args, 0).as_bool() {
        return Ok(Value::Null);
    }
    Err(Trap::new(
        TrapKind::Panic,
        "assertion failed: the condition is `false`",
    ))
}

fn assert_equal(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let (actual, expected) = (vm.arg(args, 0), vm.arg(args, 1));
    if equal(actual, expected) {
        return Ok(Value::Null);
    }
    let mut message = format!(
        "assertEqual failed: the values differ\nactual:   {}\nexpected: {}",
        vm.render(actual),
        vm.render(expected)
    );
    let differences = field_differences(vm, actual, expected);
    if !differences.is_empty() {
        message.push_str(&format!("\ndiffer at: {}", differences.join(", ")));
    }
    Err(Trap::new(TrapKind::Panic, message))
}

/// For two records of one type, the fields that differ: `age (36 ≠ 37)`.
fn field_differences(vm: &Vm<'_>, actual: &Value, expected: &Value) -> Vec<String> {
    let (Value::Record(a), Value::Record(b)) = (actual, expected) else {
        return Vec::new();
    };
    if a.tag != b.tag {
        return Vec::new();
    }
    let code = vm.code();
    let layout = &code.layouts[usize::from(a.tag)];
    layout
        .fields
        .iter()
        .zip(a.fields.iter().zip(&b.fields))
        .filter(|(_, (x, y))| !equal(x, y))
        .map(|(field, (x, y))| {
            format!(
                "{} ({} ≠ {})",
                code.fields[usize::from(field.0)],
                vm.render(x),
                vm.render(y)
            )
        })
        .collect()
}
