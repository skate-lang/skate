//! Running a project's tests: each `*.test.sk8` file's top level, top to
//! bottom, in a session of its own. Its `it` calls each run as a run of
//! their own (with their own limits) and are recorded; a test that traps
//! fails, and the file goes on.

use skate_std::testing::{Recorder, TestResult};
use skate_vm::{Limits, Trap};

use crate::Loaded;

/// What running one test file found.
#[derive(Debug)]
pub struct FileReport {
    /// The file's path, from the project root (`src/users.test.sk8`).
    pub file: String,
    pub tests: Vec<TestResult>,
    /// What stopped the file's top level outside any test, if anything.
    pub stopped: Option<Trap>,
}

impl FileReport {
    pub fn failed(&self) -> usize {
        self.tests.iter().filter(|t| t.failure.is_some()).count()
    }
}

/// A worker's stack: each call back into Skate from a native nests the
/// interpreter loop.
const STACK: usize = 16 * 1024 * 1024;

/// Runs every test file, in path order, each on a thread of its own.
pub fn run_tests(loaded: &Loaded, limits: Limits) -> Vec<FileReport> {
    let mut files: Vec<(String, u32)> = loaded
        .code
        .test_files
        .iter()
        .map(|&(file, function)| (loaded.code.files[file as usize].clone(), function.0))
        .collect();
    files.sort();
    std::thread::scope(|scope| {
        files
            .into_iter()
            .map(|(file, function)| {
                std::thread::Builder::new()
                    .stack_size(STACK)
                    .spawn_scoped(scope, move || run_file(loaded, file, function, limits))
                    .expect("a thread")
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|handle| handle.join().expect("the test file finished"))
            .collect()
    })
}

fn run_file(loaded: &Loaded, file: String, function: u32, limits: Limits) -> FileReport {
    let mut session = loaded.session(limits);
    session.set_host(Box::new(Recorder::default()));
    // Kept, every level, whatever `skate.toml` says: a test's entries
    // are read with `logged()` and shown when it fails.
    session
        .vm_mut()
        .set_logging(skate_vm::Logging::Capture(Vec::new()));
    let stopped = session.call(function, Vec::new()).err();
    let tests = session
        .take_host()
        .and_then(|host| host.downcast::<Recorder>().ok())
        .map(|recorder| recorder.tests)
        .unwrap_or_default();
    FileReport {
        file,
        tests,
        stopped,
    }
}
