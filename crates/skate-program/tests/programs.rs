//! Runs each program in `corpus/vm`: in `ok/`, `main`'s result is
//! compared with the one its `expect.txt` declares; in `err/`, the
//! error that stops the load or the run is snapshotted; in `limits/`,
//! the same under small limits.

use std::time::Duration;

use skate_semantics::Project;
use skate_vm::Limits;

fn run(config: &std::path::Path) -> Result<String, String> {
    run_with(config, Limits::default())
}

/// Runs on a thread with a worker's stack: each call back into Skate from
/// a native (`map`) nests the interpreter loop, whose frame is large in
/// debug builds.
fn run_with(config: &std::path::Path, limits: Limits) -> Result<String, String> {
    let config = config.to_path_buf();
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || run_on_this_thread(&config, limits))
        .expect("a thread")
        .join()
        .expect("the run finished")
}

fn run_on_this_thread(config: &std::path::Path, limits: Limits) -> Result<String, String> {
    let project = Project::from_config(config).unwrap();
    let parameters = skate_program::development_parameters(&project)?;
    let loaded = skate_program::load_with(
        &project,
        skate_std::natives(),
        limits,
        &parameters,
        skate_program::Tests::LeaveOut,
    )
    .map_err(|error| error.to_string())?;
    let main = loaded
        .entry_function("main")
        .expect("a `main` in src/index.sk8");
    let mut run = loaded.run(limits);
    let value = run
        .call(main, Vec::new())
        .map_err(|trap| trap.to_string())?;
    Ok(run.render(&value))
}

/// Runs `main` from `compiled`, on a thread with a worker's stack, as
/// [`run_with`] does: with its source when `program` is there, and with
/// none when it was read back from a file.
fn run_compiled(
    project: &Project,
    compiled: skate_program::Compiled,
    program: Option<skate_semantics::Program>,
) -> Result<String, String> {
    let directory = project.root.clone();
    let parameters = skate_program::development_parameters(project)?;
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let limits = Limits::default();
            let loaded = skate_program::load_compiled(
                compiled,
                program,
                skate_std::natives(),
                limits,
                &parameters,
                directory,
            )
            .map_err(|error| error.to_string())?;
            let main = loaded.entry_function("main").expect("a `main`");
            let mut run = loaded.run(limits);
            let value = run
                .call(main, Vec::new())
                .map_err(|trap| trap.to_string())?;
            Ok(run.render(&value))
        })
        .expect("a thread")
        .join()
        .expect("the run finished")
}

/// Each program in `corpus/vm/ok`, checked once, gives the result its
/// `expect.txt` says, written by hand: run from its source, and run
/// from a compiled file, its bytes written and read back and loaded
/// with no source at hand, so the file keeps everything a run needs.
/// And the two reachability walks, over the intermediate form and over
/// the bytecode, keep the same functions: a `.sk8r`'s listing shows
/// what the source's intermediate form shows.
#[test]
fn programs_produce_their_results() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/vm/ok");
    let mut configs: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path().join("skate.toml"))
        .filter(|config| config.is_file())
        .collect();
    configs.sort();
    assert!(
        configs.len() > 10,
        "only {} programs were tried",
        configs.len()
    );
    for config in &configs {
        let name = config.parent().unwrap().display();
        let expect = config.with_file_name("expect.txt");
        let expected = std::fs::read_to_string(&expect)
            .unwrap_or_else(|error| panic!("{}: {error}", expect.display()));
        let expected = expected.strip_suffix('\n').unwrap_or(&expected);
        let project = Project::from_config(config).unwrap();
        let (program, analysis) = skate_program::analyze(&project, skate_program::Tests::LeaveOut)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let module = &analysis.module;
        let mut from_intermediate: Vec<&str> = module
            .symbols
            .iter()
            .zip(skate_semantics::reach::reachable(module))
            .filter_map(|(symbol, reached)| reached.then_some(symbol.as_str()))
            .collect();
        let (compiled, program) = skate_program::compile_analysed(
            &project,
            program,
            &analysis,
            skate_program::Tests::LeaveOut,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        let mut from_bytecode: Vec<&str> = compiled
            .code
            .functions
            .iter()
            .zip(skate_bytecode::reachable(&compiled.code))
            .filter_map(|(function, reached)| reached.then_some(function.symbol.as_str()))
            .collect();
        from_intermediate.sort_unstable();
        from_bytecode.sort_unstable();
        assert_eq!(
            from_bytecode, from_intermediate,
            "{name}: the bytecode and the intermediate form reach different functions"
        );

        let bytes = compiled.to_bytes();
        let from_source = run_compiled(&project, compiled, Some(program));
        assert_eq!(
            from_source.as_deref(),
            Ok(expected),
            "{name}: run from its source"
        );
        let read = skate_program::Compiled::from_bytes(&bytes)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let from_file = run_compiled(&project, read, None);
        assert_eq!(
            from_file.as_deref(),
            Ok(expected),
            "{name}: run from a compiled file"
        );
    }
}

#[test]
fn errors_stop_loads_and_runs() {
    insta::glob!("../../../corpus/vm/err", "*/skate.toml", |config| {
        match run(config) {
            Ok(result) => panic!("expected an error, got {result}"),
            Err(error) => insta::assert_snapshot!(error),
        }
    });
}

#[test]
fn limits_stop_loads_and_runs() {
    insta::glob!("../../../corpus/vm/limits", "*/skate.toml", |config| {
        // Each case is meant to reach one limit. A memory case on a busy
        // machine can take longer than 50 ms to fill its megabyte, and would
        // then stop at the time limit instead; it gets a long one, there
        // only to end the run if the memory limit ever fails to.
        let memory = config
            .parent()
            .and_then(|dir| dir.file_name())
            .is_some_and(|name| name.to_string_lossy().starts_with("memory_"));
        let time = if memory { 30_000 } else { 50 };
        let limits = Limits {
            time: Some(Duration::from_millis(time)),
            memory: Some(1024 * 1024),
            ..Limits::default()
        };
        match run_with(config, limits) {
            Ok(result) => panic!("expected an error, got {result}"),
            Err(error) => insta::assert_snapshot!(error),
        }
    });
}

#[test]
fn a_bug_in_a_native_stops_only_its_run() {
    fn broken(
        _: &mut skate_vm::Vm<'_>,
        _: skate_vm::Args,
    ) -> Result<skate_vm::Value, skate_vm::Trap> {
        panic!("broken native");
    }
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/vm/ok/collections/skate.toml");
    let project = Project::from_config(&config).unwrap();
    let mut natives = skate_std::natives();
    natives.register("map_from_record", broken);
    let loaded = skate_program::load_with(
        &project,
        natives,
        Limits::default(),
        &Default::default(),
        skate_program::Tests::LeaveOut,
    )
    .unwrap();
    let main = loaded.entry_function("main").unwrap();
    let mut run = loaded.run(Limits::default());
    let trap = run.call(main, Vec::new()).unwrap_err();
    assert_eq!(trap.kind, skate_vm::TrapKind::Internal);
    assert_eq!(
        trap.message,
        "a bug in Skate stopped the run: broken native"
    );
    // The run's state can't be trusted any more: it stays stopped.
    assert_eq!(run.call(main, Vec::new()).unwrap_err(), trap);
}

/// The routing benchmark's tables answer what it measures: the last
/// route of a table of 10, 100 or 1,000, with a typed `:id`, is a hit
/// (200), and a path no route has is a miss (404). The benchmarks
/// (`make bench-vm`) aren't run with the tests, so this is what keeps
/// the program they time a program that routes; how a table picks a
/// route is `corpus/features/routes`.
#[test]
fn the_routing_benchmark_answers_hits_and_misses() {
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("benches/programs/routing/skate.toml");
    let project = Project::from_config(&config).unwrap();
    let (compiled, program) = skate_program::compile_to_run(&project).unwrap();
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let loaded = skate_program::load_compiled(
                compiled,
                Some(program),
                skate_std::natives(),
                Limits::default(),
                &Default::default(),
                project.root.clone(),
            )
            .unwrap();
            for (entry, status) in [
                ("hit10", 200),
                ("hit100", 200),
                ("hit1000", 200),
                ("miss10", 404),
                ("miss100", 404),
                ("miss1000", 404),
            ] {
                let function = loaded.entry_function(entry).expect("an entry");
                let answered = loaded.run(Limits::default()).call(function, Vec::new());
                assert!(
                    matches!(answered, Ok(skate_vm::Value::Int(found)) if found == status),
                    "{entry} answered {answered:?}, not {status}"
                );
            }
        })
        .expect("a thread")
        .join()
        .expect("the routes answered");
}

/// The ways a file isn't a program this Skate can run, each its own
/// message, told apart from the nearest: a file from another build is
/// refused by its fingerprint before any of it is read, one cut short or
/// with bytes after the program is damaged, and one that isn't a program
/// at all says so.
#[test]
fn a_file_that_isnt_a_program_this_skate_can_run_is_refused() {
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/vm/ok/collections/skate.toml");
    let project = Project::from_config(&config).unwrap();
    let bytes = skate_program::compile(&project).unwrap().to_bytes();
    use skate_program::{Compiled, ReadError};
    assert!(Compiled::from_bytes(&bytes).is_ok());

    assert_eq!(
        Compiled::from_bytes(b"#!/bin/sh\n").unwrap_err(),
        ReadError::NotCompiled
    );
    let mut other = bytes.clone();
    other[4] ^= 0xff;
    match Compiled::from_bytes(&other).unwrap_err() {
        ReadError::OtherBuild { version } => assert_eq!(version, env!("CARGO_PKG_VERSION")),
        error => panic!("expected another build, got {error:?}"),
    }
    let short = &bytes[..bytes.len() - 10];
    assert!(matches!(
        Compiled::from_bytes(short).unwrap_err(),
        ReadError::Damaged(_)
    ));
    let mut longer = bytes.clone();
    longer.push(0);
    assert_eq!(
        Compiled::from_bytes(&longer).unwrap_err(),
        ReadError::Damaged("bytes after the program".to_string())
    );
    assert!(
        ReadError::OtherBuild {
            version: "0.9.0".into()
        }
        .to_string()
        .contains("built by Skate 0.9.0")
    );
}

/// A compiled program calling natives this runtime lacks (built against
/// another standard library) is refused at load, naming them, rather
/// than failing when one is first called.
#[test]
fn a_program_calling_a_missing_native_is_refused() {
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/vm/ok/collections/skate.toml");
    let project = Project::from_config(&config).unwrap();
    let compiled = skate_program::compile(&project).unwrap();
    let wanted = compiled.code.natives.clone();
    assert!(!wanted.is_empty(), "the program calls natives");
    let error = skate_program::load_compiled(
        compiled,
        None,
        skate_vm::NativeTable::new(),
        Limits::default(),
        &Default::default(),
        project.root.clone(),
    )
    .err()
    .expect("refused");
    // The standard library's natives, which the table supplies; the
    // language's own are the VM's and never missing.
    let skate_program::LoadError::MissingNatives(names) = &error else {
        panic!("expected missing natives, got {error}");
    };
    assert!(names.iter().all(|name| wanted.contains(name)), "{names:?}");
    assert!(
        names.iter().all(|name| name.starts_with("@skate.")),
        "{names:?}"
    );
    let shown = error.to_string();
    assert!(shown.contains(&names[0]), "{shown}");
    assert!(
        shown.contains(&format!("and {} more", names.len() - 5)),
        "{shown}"
    );
}

/// An embedded file is read when the program is compiled, and is part of
/// it from then on: a `.sk8r` built before its files were deleted runs to
/// the same result as the source did, opening none of them, while the
/// source checked after the deletion is refused. Together, the two tell
/// "read when compiled" from both "read when the program loads" and
/// "read again when a request needs it".
#[test]
fn an_embedded_file_is_read_when_the_program_is_compiled() {
    let case = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/features/embedded_files");
    let dir = tempfile::tempdir().unwrap();
    for part in [
        "skate.toml",
        "src/index.sk8",
        "assets/one.txt",
        "assets/two.txt",
        "assets/raw.bin",
        "assets/empty.txt",
    ] {
        let to = dir.path().join(part);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(case.join(part), to).unwrap();
    }
    let config = dir.path().join("skate.toml");
    let from_source = run(&config).unwrap();
    // Written by hand from the files: `shasum -a 256`, `xxd`.
    assert_eq!(
        from_source,
        "{ emptyLength: 0, oneHash: 'b640e840b19d378660b32fb51ae18d67dccb4a8596a29e7bd72c1b2ae5928f41', oneHex: '66697273740a', oneName: 'one.txt', onePath: 'assets/one.txt', rawHash: 'c933d2fe5a3675b959c287c271739ac2db888cc8c0d68c1c5b58ac5b80f5d735', rawHex: 'ff000a', same: true, twoHash: '3baf320cb9f62723f07edb981e6f77803fd3427ac480775f2baa925055fed116', twoHex: '7365636e640a' }"
    );
    let project = Project::from_config(&config).unwrap();
    let bytes = skate_program::compile(&project).unwrap().to_bytes();
    std::fs::remove_dir_all(dir.path().join("assets")).unwrap();

    let compiled = skate_program::Compiled::from_bytes(&bytes).unwrap();
    // 6 + 6 + 3 + 0 bytes; `assets/one.txt` is stored once.
    assert!(
        compiled
            .describe()
            .ends_with(", 4 embedded files (15 bytes)"),
        "{}",
        compiled.describe()
    );
    // One byte of a file changed after it was built: the file is damaged,
    // and nothing serves the changed bytes under the old tag.
    let mut damaged = bytes.clone();
    let at = damaged
        .windows(6)
        .position(|w| w == b"secnd\n")
        .expect("the file's bytes are in the program");
    damaged[at] = b'S';
    assert_eq!(
        skate_program::Compiled::from_bytes(&damaged)
            .unwrap_err()
            .to_string(),
        "this compiled program is damaged or incomplete (the embedded file `assets/two.txt` doesn't match its hash); build it again"
    );
    let parameters = skate_program::development_parameters(&project).unwrap();
    let loaded = skate_program::load_compiled(
        compiled,
        None,
        skate_std::natives(),
        Limits::default(),
        &parameters,
        project.root.clone(),
    )
    .unwrap();
    let main = loaded.entry_function("main").expect("a `main`");
    let mut running = loaded.run(Limits::default());
    let value = running.call(main, Vec::new()).unwrap();
    assert_eq!(running.render(&value), from_source);

    match skate_program::compile(&project) {
        Err(skate_program::LoadError::Diagnostics { diagnostics, .. }) => {
            let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
            // One for each call: `assets/one.txt` is named twice.
            assert_eq!(codes, ["E0651"; 5], "{diagnostics:?}");
        }
        Err(other) => panic!("refused, but not for the missing files: {other}"),
        Ok(_) => panic!("the source compiled without its embedded files"),
    }
}

/// A built program carries its `skate.toml` as it was when built, word
/// for word: a later change to the file doesn't reach it, and one changed
/// byte inside it is refused, since it would run under settings nobody
/// reviewed.
#[test]
fn a_compiled_program_carries_its_settings() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("skate.toml");
    let written = format!(
        "[project]\nskate = '{}'\n\n[profiles.production.parameters]\nmarker = 'as built'\n",
        skate_config::toolchain()
    );
    std::fs::write(&config, &written).unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("src/index.sk8"),
        "export constant main = (): integer => 1;\n",
    )
    .unwrap();
    let project = Project::from_config(&config).unwrap();
    let bytes = skate_program::compile(&project).unwrap().to_bytes();
    std::fs::write(
        &config,
        format!("[project]\nskate = '{}'\n", skate_config::toolchain()),
    )
    .unwrap();

    let compiled = skate_program::Compiled::from_bytes(&bytes).unwrap();
    assert_eq!(compiled.config.expect("its settings").text, written);

    let mut damaged = bytes.clone();
    let at = damaged
        .windows(8)
        .position(|w| w == b"as built")
        .expect("the settings are in the program");
    damaged[at] = b'A';
    assert_eq!(
        skate_program::Compiled::from_bytes(&damaged)
            .unwrap_err()
            .to_string(),
        "this compiled program is damaged or incomplete (its `skate.toml` doesn't match its hash); build it again"
    );
}
