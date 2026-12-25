//! Runs each program in `corpus/vm`: in `ok/`, `main`'s result is
//! compared with the one its `expect.txt` declares; in `err/`, the
//! error that stops the load or the run is snapshotted; in `limits/`,
//! the same under small limits.

use std::time::Duration;

use skate_semantics::Project;
use skate_vm::Limits;

/// The case a `src/index.sk8` the corpus globs find belongs to. A case
/// has a `skate.toml` only when it's about the file's settings.
fn locate_case(index: &std::path::Path) -> &std::path::Path {
    index
        .parent()
        .and_then(std::path::Path::parent)
        .expect("a case's src/index.sk8")
}

fn run(case: &std::path::Path) -> Result<String, String> {
    run_with(case, Limits::default().enable_checks())
}

/// Runs on a thread with a worker's stack: each call back into Skate from
/// a native (`map`) nests the interpreter loop, whose frame is large in
/// debug builds.
fn run_with(case: &std::path::Path, limits: Limits) -> Result<String, String> {
    let case = case.to_path_buf();
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || run_on_this_thread(&case, limits))
        .expect("a thread")
        .join()
        .expect("the run finished")
}

fn run_on_this_thread(case: &std::path::Path, limits: Limits) -> Result<String, String> {
    let project = Project::load_case(case).unwrap();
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
            let limits = Limits::default().enable_checks();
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
/// from a `.sk8r`, its bytes written, read back, and compiled with
/// nothing from the project's folder, so the file keeps everything a run
/// needs.
/// And the two reachability walks, over the intermediate representation and over
/// the bytecode, keep the same functions: a `.sk8r`'s listing shows
/// what the source's intermediate representation shows.
#[test]
fn programs_produce_their_results() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/vm/ok");
    let mut cases: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|case| case.join("src/index.sk8").is_file())
        .collect();
    cases.sort();
    assert!(cases.len() > 10, "only {} programs were tried", cases.len());
    for case in &cases {
        let name = case.display();
        let expect = case.join("expect.txt");
        let expected = std::fs::read_to_string(&expect)
            .unwrap_or_else(|error| panic!("{}: {error}", expect.display()));
        let expected = expected.strip_suffix('\n').unwrap_or(&expected);
        let project = Project::load_case(case).unwrap();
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
            "{name}: the bytecode and the intermediate representation reach different functions"
        );

        // The file `skate build` writes, compiled again from what it
        // holds: the same code, to the last instruction and line.
        let (bundle, built) =
            skate_program::bundle(&project).unwrap_or_else(|error| panic!("{name}: {error}"));
        let bytes = bundle.to_bytes(skate_config::DEFAULT_BUILD_SIZE).unwrap();
        let version = compiled.version();
        assert_eq!(built.version(), version, "{name}: built another program");
        let from_source = run_compiled(&project, compiled, Some(program));
        assert_eq!(
            from_source.as_deref(),
            Ok(expected),
            "{name}: run from its source"
        );
        let read = skate_program::Bundle::from_bytes(&bytes, skate_config::LARGEST_BUILD_SIZE)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(read, bundle, "{name}: read back as it was written");
        let (read, program) = read
            .compile()
            .unwrap_or_else(|error| panic!("{name}: compiled from its file: {error}"));
        assert_eq!(read.version(), version, "{name}: compiled from its file");
        let from_file = run_compiled(&project, read, Some(program));
        assert_eq!(
            from_file.as_deref(),
            Ok(expected),
            "{name}: run from its built file"
        );
    }
}

#[test]
fn errors_stop_loads_and_runs() {
    insta::glob!("../../../corpus/vm/err", "*/src/index.sk8", |index| {
        match run(locate_case(index)) {
            Ok(result) => panic!("expected an error, got {result}"),
            Err(error) => insta::assert_snapshot!(error),
        }
    });
}

/// E0692 says a group's routes join the table only for `Routes`, whose
/// related labels are the `addRoutes` a route came through. A router of
/// an app's own over `RouteIndex` labels a line of its own beside each
/// route (`corpus/features/route_index`'s `conflict`), and its note
/// stops at the rule.
#[test]
fn only_a_conflict_across_groups_says_so() {
    let rule = "note: A path both could take would have no clear winner: neither pattern is more specific (a literal segment beats a parameter, a parameter beats a wildcard), and two parameters of different kinds at one position conflict.";
    let groups = " A group's routes join the table they're added to, so this holds across groups.";
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus");

    let own = run(&root.join("features/route_index/rejects/conflict")).unwrap_err();
    assert!(own.contains("added with its group here"), "{own}");
    assert!(own.contains(&format!("{rule}\n")), "{own}");
    assert!(!own.contains(groups), "{own}");

    let grouped = run(&root.join("vm/err/group_conflict")).unwrap_err();
    assert!(grouped.contains(&format!("{rule}{groups}\n")), "{grouped}");
}

#[test]
fn limits_stop_loads_and_runs() {
    insta::glob!("../../../corpus/vm/limits", "*/src/index.sk8", |index| {
        let case = locate_case(index);
        // Each case is meant to reach one limit. A memory case on a busy
        // machine can take longer than 50 ms to fill its megabyte, and would
        // then stop at the time limit instead; it gets a long one, there
        // only to end the run if the memory limit ever fails to.
        let memory = case
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("memory_"));
        let time = if memory { 30_000 } else { 50 };
        let limits = Limits {
            time: Some(Duration::from_millis(time)),
            memory: Some(1024 * 1024),
            ..Limits::default().enable_checks()
        };
        match run_with(case, limits) {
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
    let config =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/vm/ok/collections");
    let project = Project::load_case(&config).unwrap();
    let mut natives = skate_std::natives();
    natives.register("map_from_record", broken);
    let loaded = skate_program::load_with(
        &project,
        natives,
        Limits::default().enable_checks(),
        &Default::default(),
        skate_program::Tests::LeaveOut,
    )
    .unwrap();
    let main = loaded.entry_function("main").unwrap();
    let mut run = loaded.run(Limits::default().enable_checks());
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
/// (200), and a path no route has is a miss (404); each kind of hit,
/// the 405, the steps and the group answer 200 or the refusal it
/// times, and `finish` keeps every route. The benchmarks
/// (`make bench-vm`) aren't run with the tests, so this is what keeps
/// the program they time a program that routes; how a table picks a
/// route is `corpus/features/routes`.
#[test]
fn the_routing_benchmark_answers_hits_and_misses() {
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("benches/programs/routing");
    let project = Project::load_case(&config).unwrap();
    let (compiled, program) = skate_program::compile_to_run(&project).unwrap();
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let loaded = skate_program::load_compiled(
                compiled,
                Some(program),
                skate_std::natives(),
                Limits::default().enable_checks(),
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
                ("hitStatic", 200),
                ("hitTyped", 200),
                ("hitThree", 200),
                ("hitRest", 200),
                ("hitConstrained", 200),
                ("hitLong", 200),
                ("fallThrough", 200),
                ("notAllowed", 405),
                ("missBare", 404),
                ("missAnswered", 404),
                ("postChecked", 200),
                ("stepsNone", 200),
                ("stepsOne", 200),
                ("stepsThree", 200),
                ("hitGrouped", 200),
                ("routesTyped", 200),
                ("userTyped", 200),
                ("first50", 200),
                ("first500", 200),
                ("finish500", 500),
                ("finish1000", 1000),
                ("finishFiles", 1000),
            ] {
                let function = loaded.entry_function(entry).expect("an entry");
                let answered = loaded
                    .run(Limits::default().enable_checks())
                    .call(function, Vec::new());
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

/// A `.sk8r`'s header (`SK8R`, the format, the version's length, the
/// version and the most it unpacks to) and the rest, which is the
/// program packed with zstd.
fn split_header(bytes: &[u8]) -> (&[u8], &[u8]) {
    let length = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
    bytes.split_at(14 + length + 8)
}

/// A header written by hand as a file from before the size was recorded
/// starts: `SK8R`, `format` and `version`.
fn write_header(format: u64, version: &str) -> Vec<u8> {
    let mut out = b"SK8R".to_vec();
    out.extend_from_slice(&format.to_le_bytes());
    out.extend_from_slice(&(version.len() as u16).to_le_bytes());
    out.extend_from_slice(version.as_bytes());
    out
}

/// This Skate's header written by hand, recording `size` as the most the
/// program unpacks to.
fn write_sized_header(size: u64) -> Vec<u8> {
    let mut out = write_header(skate_program::bundle::FORMAT, env!("CARGO_PKG_VERSION"));
    out.extend_from_slice(&size.to_le_bytes());
    out
}

/// `bytes` with its program unpacked, changed by `change`, and packed
/// again: for a byte changed inside the program, which packing hides.
fn repack(bytes: &[u8], change: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let (header, packed) = split_header(bytes);
    let mut program = zstd::decode_all(packed).unwrap();
    change(&mut program);
    let mut out = header.to_vec();
    out.extend(zstd::encode_all(program.as_slice(), 3).unwrap());
    out
}

/// The program a few of the tests below write.
fn build_collections() -> skate_program::Bundle {
    let config =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/vm/ok/collections");
    skate_program::bundle(&Project::load_case(&config).unwrap())
        .unwrap()
        .0
}

/// The ways a file isn't a program this Skate can run, each its own
/// message, told apart from the nearest: a file from another build is
/// refused by its fingerprint before any of it is unpacked, one cut
/// short or with bytes after the program is damaged, and one that isn't
/// a program at all says so.
// describes: "tools/build"
#[test]
fn a_file_that_isnt_a_program_this_skate_can_run_is_refused() {
    let bytes = build_collections()
        .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
        .unwrap();
    use skate_program::{Bundle, ReadError};
    assert!(Bundle::from_bytes(&bytes, skate_config::LARGEST_BUILD_SIZE).is_ok());

    assert_eq!(
        Bundle::from_bytes(b"#!/bin/sh\n", skate_config::LARGEST_BUILD_SIZE).unwrap_err(),
        ReadError::NotBuilt
    );
    let mut other = bytes.clone();
    other[4] ^= 0xff;
    let refused = Bundle::from_bytes(&other, skate_config::LARGEST_BUILD_SIZE).unwrap_err();
    assert_eq!(
        refused,
        ReadError::OtherFormat {
            version: env!("CARGO_PKG_VERSION").to_string()
        }
    );
    // The same version number is another build of it, as `main` is
    // before and after a change to the format.
    assert_eq!(
        refused.to_string(),
        format!(
            "this was built by another build of Skate {}, in a form that this one ({}) can't read; run `skate build` again with this one",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_VERSION")
        )
    );
    let short = &bytes[..bytes.len() - 10];
    assert_eq!(
        Bundle::from_bytes(short, skate_config::LARGEST_BUILD_SIZE)
            .unwrap_err()
            .to_string(),
        "this `.sk8r` is damaged or incomplete (the program is cut short); run `skate build` again"
    );
    let mut longer = bytes.clone();
    longer.push(0);
    assert_eq!(
        Bundle::from_bytes(&longer, skate_config::LARGEST_BUILD_SIZE).unwrap_err(),
        ReadError::Damaged("bytes after the program".to_string())
    );
    // The same, inside the packed program.
    assert_eq!(
        Bundle::from_bytes(
            &repack(&bytes, |program| program.push(0)),
            skate_config::LARGEST_BUILD_SIZE
        )
        .unwrap_err(),
        ReadError::Damaged("bytes after the program".to_string())
    );
}

/// A `.sk8r` is packed with zstd behind a header that isn't, so the
/// version that wrote one is named before anything is unpacked, even
/// when what follows the header can't be. A small program is a small
/// file: it doesn't hold the standard library.
// describes: "tools/build"
#[test]
fn a_compiled_program_is_packed_behind_a_readable_header() {
    use skate_program::{Bundle, ReadError};
    let config =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello/skate.toml");
    let (bundle, compiled) =
        skate_program::bundle(&Project::from_config(&config).unwrap()).unwrap();
    let unpacked = postcard::to_allocvec(&bundle.contents).unwrap();
    let bytes = bundle.to_bytes(skate_config::DEFAULT_BUILD_SIZE).unwrap();
    let (header, packed) = split_header(&bytes);
    assert_eq!(header, write_sized_header(skate_config::DEFAULT_BUILD_SIZE));
    assert_eq!(&packed[..4], [0x28, 0xb5, 0x2f, 0xfd], "a zstd frame");
    assert_eq!(zstd::decode_all(packed).unwrap(), unpacked);
    // `examples/hello` is a kilobyte or two of source, and none of the
    // standard library's, which alone is hundreds.
    assert!(bytes.len() < 4 << 10, "{} bytes", bytes.len());
    let read = Bundle::from_bytes(&bytes, skate_config::LARGEST_BUILD_SIZE).unwrap();
    assert_eq!(read, bundle);
    let (read, _) = read.compile().unwrap();
    assert_eq!(read.describe(), compiled.describe());
    assert_eq!(read.version(), compiled.version());

    // A later Skate's file, with its program in a form this one doesn't
    // know: only the header is read.
    let mut later = write_header(skate_program::bundle::FORMAT + 1, "0.9.0");
    later.extend_from_slice(b"\x00\x01 not zstd at all");
    let refused = Bundle::from_bytes(&later, skate_config::LARGEST_BUILD_SIZE).unwrap_err();
    assert_eq!(
        refused,
        ReadError::OtherMinor {
            version: "0.9.0".to_string()
        }
    );
    let minor = skate_config::read_current_minor();
    assert_eq!(
        refused.to_string(),
        format!(
            "this was built by Skate 0.9.0, and this is Skate {}. A `.sk8r` runs only on the minor version of Skate that built it: serve it with Skate 0.9, or move its project to Skate {minor} and run `skate build` again",
            env!("CARGO_PKG_VERSION")
        )
    );
}

/// A file from before packing (the program right after the header, under
/// that format's fingerprint) is refused by its fingerprint, asking for a
/// build; the nearest wrong file, the same with this format's
/// fingerprint, is damaged rather than read as a program.
// describes: "tools/build"
#[test]
fn an_unpacked_file_is_refused() {
    use skate_program::{Bundle, ReadError};
    let unpacked = postcard::to_allocvec(&build_collections().contents).unwrap();
    let version = env!("CARGO_PKG_VERSION");
    let mut old = write_header(skate_program::bundle::FORMAT ^ 0x5a5a, version);
    old.extend_from_slice(&unpacked);
    assert_eq!(
        Bundle::from_bytes(&old, skate_config::LARGEST_BUILD_SIZE)
            .unwrap_err()
            .to_string(),
        format!(
            "this was built by another build of Skate {version}, in a form that this one ({version}) can't read; run `skate build` again with this one"
        )
    );
    let mut unpacked_now = write_sized_header(skate_config::DEFAULT_BUILD_SIZE);
    unpacked_now.extend_from_slice(&unpacked);
    assert_eq!(
        Bundle::from_bytes(&unpacked_now, skate_config::LARGEST_BUILD_SIZE).unwrap_err(),
        ReadError::Damaged("the program after its header isn't packed with zstd".to_string())
    );
}

/// A packed program that's damaged is refused, by zstd's checksum when
/// its bytes still unpack: the last four bytes of the frame are it.
// describes: "tools/build"
#[test]
fn a_damaged_packed_program_is_refused() {
    use skate_program::{Bundle, ReadError};
    let bytes = build_collections()
        .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
        .unwrap();
    let mut checksum = bytes.clone();
    *checksum.last_mut().unwrap() ^= 0x01;
    assert_eq!(
        Bundle::from_bytes(&checksum, skate_config::LARGEST_BUILD_SIZE).unwrap_err(),
        ReadError::Damaged("the packed program doesn't match its checksum".to_string())
    );
    // Its first block's header: a block type zstd doesn't have.
    let (header, packed) = split_header(&bytes);
    let mut garbled = header.to_vec();
    garbled.extend_from_slice(packed);
    let block = header.len() + measure_frame_header(packed);
    garbled[block] |= 0b110;
    assert_eq!(
        Bundle::from_bytes(&garbled, skate_config::LARGEST_BUILD_SIZE).unwrap_err(),
        ReadError::Damaged("the packed program doesn't unpack".to_string())
    );
}

/// The size of a zstd frame's header, from its descriptor byte (RFC 8878
/// 3.1.1.1): the magic, the descriptor, then the window, dictionary and
/// content size fields it says are there.
fn measure_frame_header(frame: &[u8]) -> usize {
    let descriptor = frame[4];
    let single_segment = descriptor & 0x20 != 0;
    let dictionary = [0, 1, 2, 4][(descriptor & 0x03) as usize];
    let content = match descriptor >> 6 {
        0 if single_segment => 1,
        0 => 0,
        1 => 2,
        2 => 4,
        _ => 8,
    };
    5 + usize::from(!single_segment) + dictionary + content
}

/// `bytes` zeros packed as one frame that doesn't say its size, as a
/// crafted one needn't: a few kilobytes for hundreds of megabytes.
fn pack_zeros(bytes: usize) -> Vec<u8> {
    use std::io::Write;
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 1).unwrap();
    encoder.include_contentsize(false).unwrap();
    let zeros = vec![0; 1 << 20];
    let mut left = bytes;
    while left > 0 {
        let now = left.min(zeros.len());
        encoder.write_all(&zeros[..now]).unwrap();
        left -= now;
    }
    encoder.finish().unwrap()
}

/// A program that unpacks past the size its header records is refused
/// once that's passed, whatever size its frame claims, by every reader:
/// a byte more than the header's 1 MB is damaged, where exactly 1 MB
/// unpacks (and then isn't a program). The default's 256 MB the same.
// describes: "tools/build", "tools/skate-toml/project#buildSize"
#[test]
fn a_program_that_unpacks_past_its_recorded_size_is_refused() {
    use skate_config::{DEFAULT_BUILD_SIZE, LARGEST_BUILD_SIZE};
    use skate_program::{Bundle, ReadError};
    let file = |recorded: u64, bytes: usize| {
        let mut file = write_sized_header(recorded);
        file.extend(pack_zeros(bytes));
        file
    };
    let over = file(1 << 20, (1 << 20) + 1);
    for allowed in [DEFAULT_BUILD_SIZE, LARGEST_BUILD_SIZE] {
        assert_eq!(
            Bundle::from_bytes(&over, allowed).unwrap_err().to_string(),
            "this `.sk8r` is damaged or incomplete (it unpacks to more than the 1MB its header records); run `skate build` again"
        );
        assert_ne!(
            Bundle::from_bytes(&file(1 << 20, 1 << 20), allowed).unwrap_err(),
            ReadError::Damaged("it unpacks to more than the 1MB its header records".to_string())
        );
    }
    let over = file(DEFAULT_BUILD_SIZE, DEFAULT_BUILD_SIZE as usize + 1);
    assert!(over.len() < 64 << 10, "{} bytes", over.len());
    assert_eq!(
        Bundle::from_bytes(&over, LARGEST_BUILD_SIZE).unwrap_err(),
        ReadError::Damaged("it unpacks to more than the 256MB its header records".to_string())
    );
}

/// A header recording more than 4 GB, the most any `.sk8r` may hold, is
/// damaged to every reader, before anything is unpacked: one built with
/// a setting no `skate.toml` can hold. 4 GB itself is read.
// describes: "tools/skate-toml/project#buildSize"
#[test]
fn a_header_recording_more_than_the_ceiling_is_refused_by_every_reader() {
    use skate_config::{DEFAULT_BUILD_SIZE, LARGEST_BUILD_SIZE};
    use skate_program::{Bundle, ReadError};
    let bytes = build_collections().to_bytes(LARGEST_BUILD_SIZE).unwrap();
    let (header, packed) = split_header(&bytes);
    assert_eq!(header, write_sized_header(4 << 30));
    let mut claims = write_sized_header((4 << 30) + (1 << 10));
    claims.extend_from_slice(packed);
    for allowed in [DEFAULT_BUILD_SIZE, 1 << 30, LARGEST_BUILD_SIZE] {
        assert!(Bundle::from_bytes(&bytes, allowed).is_ok());
        assert_eq!(
            Bundle::from_bytes(&claims, allowed).unwrap_err(),
            ReadError::Damaged(
                "its header says it unpacks to as much as 4194305KB, more than the 4GB a `.sk8r` may hold"
                    .to_string()
            )
        );
    }
    // Asked to write more, it writes the most there is.
    assert_eq!(
        split_header(&build_collections().to_bytes(u64::MAX).unwrap()).0,
        write_sized_header(4 << 30)
    );
}

/// A program built with a raised `buildSize` and larger than the default
/// is read by a reader that trusts the size it was built with (a server,
/// `skate run`), and by one allowed exactly its size, and refused by one
/// that keeps the default (`skate check`), naming the size it was built
/// with. The program is the collections case with an embedded file of
/// zeros bringing it one byte past 256 MB.
// describes: "tools/skate-toml/project#buildSize", "tools/check#built"
#[test]
fn a_program_built_larger_than_the_default_is_read_only_where_trusted() {
    use skate_config::{DEFAULT_BUILD_SIZE, LARGEST_BUILD_SIZE};
    use skate_program::{Bundle, ReadError};
    let bundle = pad_past_the_default(build_collections());
    let size = postcard::to_allocvec(&bundle.contents).unwrap().len() as u64;
    assert_eq!(size, DEFAULT_BUILD_SIZE + 1);
    let raised = 512 << 20;
    let bytes = bundle.to_bytes(raised).unwrap();
    assert!(bytes.len() < 1 << 20, "{} bytes", bytes.len());
    for allowed in [LARGEST_BUILD_SIZE, raised, size] {
        let read = Bundle::from_bytes(&bytes, allowed).unwrap();
        assert!(read == bundle, "read back as it was written");
    }
    let refused = Bundle::from_bytes(&bytes, DEFAULT_BUILD_SIZE).unwrap_err();
    assert_eq!(
        refused,
        ReadError::LargerThanAllowed {
            declared: raised,
            allowed: DEFAULT_BUILD_SIZE
        }
    );
    assert_eq!(
        refused.to_string(),
        "this was built with `buildSize = '512MB'` and unpacks to more than the 256MB read here"
    );
    // The default's own build refuses it, by a byte.
    assert_eq!(
        bundle.to_bytes(DEFAULT_BUILD_SIZE).unwrap_err(),
        skate_program::TooLarge {
            bytes: DEFAULT_BUILD_SIZE + 1,
            limit: DEFAULT_BUILD_SIZE
        }
    );
}

/// `bundle` with one more embedded file, of zeros, making it exactly a
/// byte more than the default `buildSize` once encoded.
fn pad_past_the_default(mut bundle: skate_program::Bundle) -> skate_program::Bundle {
    let file = |contents: Vec<u8>| skate_program::bundle::BundledEmbed {
        written: "padding.bin".to_string(),
        path: "padding.bin".to_string(),
        package: None,
        hash: skate_semantics::embed::sha256(&contents),
        contents,
    };
    let target = skate_config::DEFAULT_BUILD_SIZE as usize + 1;
    // The length's own varint grows with it: measure with a first guess,
    // then correct by the difference.
    bundle
        .contents
        .embedded
        .push(file(vec![0; target - (1 << 20)]));
    let measured = postcard::to_allocvec(&bundle.contents).unwrap().len();
    let contents = vec![0; target - (1 << 20) + (target - measured)];
    *bundle.contents.embedded.last_mut().unwrap() = file(contents);
    bundle
}

/// The refusal when a program is larger than its `buildSize`: the size
/// it needs, rounded up to a whole unit, and the line to write; past the
/// most a `.sk8r` holds, only what to do instead.
// describes: "tools/skate-toml/project#buildSize"
#[test]
fn a_program_over_its_build_size_says_the_size_it_needs() {
    use skate_program::TooLarge;
    assert_eq!(
        TooLarge {
            bytes: (300 << 20) + 1,
            limit: 256 << 20
        }
        .to_string(),
        "the program is 300 MB once built, more than `[project] buildSize = '256MB'` allows; to build it, write `buildSize = '301MB'` under `[project]` in `skate.toml`, or embed fewer or smaller files"
    );
    assert_eq!(
        TooLarge {
            bytes: 2500,
            limit: 1 << 10
        }
        .to_string(),
        "the program is 3 KB once built, more than `[project] buildSize = '1KB'` allows; to build it, write `buildSize = '3KB'` under `[project]` in `skate.toml`, or embed fewer or smaller files"
    );
    // Just under the most a `.sk8r` holds, the line is the most.
    assert_eq!(
        TooLarge {
            bytes: (4 << 30) - 1,
            limit: 1 << 30
        }
        .to_string(),
        "the program is 4096 MB once built, more than `[project] buildSize = '1GB'` allows; to build it, write `buildSize = '4GB'` under `[project]` in `skate.toml`, or embed fewer or smaller files"
    );
    assert_eq!(
        TooLarge {
            bytes: (4 << 30) + 1,
            limit: 4 << 30
        }
        .to_string(),
        "the program is 4096 MB once built, more than the 4GB a `.sk8r` may hold; embed fewer or smaller files, and serve the large ones from the disk"
    );
}

/// A file from before the size was recorded, packed as one is now, is
/// refused by its fingerprint with the fix, not read with the start of
/// its frame as a size.
// describes: "tools/build"
#[test]
fn a_file_from_before_the_size_was_recorded_is_refused() {
    use skate_program::{Bundle, ReadError};
    let bytes = build_collections()
        .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
        .unwrap();
    let (_, packed) = split_header(&bytes);
    let version = env!("CARGO_PKG_VERSION");
    let mut old = write_header(skate_program::bundle::FORMAT ^ 0x0f0f, version);
    old.extend_from_slice(packed);
    let refused = Bundle::from_bytes(&old, skate_config::LARGEST_BUILD_SIZE).unwrap_err();
    assert_eq!(
        refused,
        ReadError::OtherFormat {
            version: version.to_string()
        }
    );
    assert_eq!(
        refused.to_string(),
        format!(
            "this was built by another build of Skate {version}, in a form that this one ({version}) can't read; run `skate build` again with this one"
        )
    );
}

/// A compiled program calling natives this runtime lacks (built against
/// another standard library) is refused at load, naming them, rather
/// than failing when one is first called.
#[test]
fn a_program_calling_a_missing_native_is_refused() {
    let config =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/vm/ok/collections");
    let project = Project::load_case(&config).unwrap();
    let (compiled, _) = skate_program::compile_to_run(&project).unwrap();
    let wanted: Vec<String> = compiled
        .code
        .natives
        .iter()
        .map(|n| n.name.clone())
        .collect();
    assert!(!wanted.is_empty(), "the program calls natives");
    let error = skate_program::load_compiled(
        compiled,
        None,
        skate_vm::NativeTable::new(),
        Limits::default().enable_checks(),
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
    // Built as `skate build` builds it, from a `skate.toml` of its own.
    let config = dir.path().join("skate.toml");
    std::fs::write(
        &config,
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let from_source = run(dir.path()).unwrap();
    // Written by hand from the files: `shasum -a 256`, `xxd`.
    assert_eq!(
        from_source,
        "{ emptyLength: 0, oneHash: 'b640e840b19d378660b32fb51ae18d67dccb4a8596a29e7bd72c1b2ae5928f41', oneHex: '66697273740a', oneName: 'one.txt', onePath: 'assets/one.txt', rawHash: 'c933d2fe5a3675b959c287c271739ac2db888cc8c0d68c1c5b58ac5b80f5d735', rawHex: 'ff000a', same: true, twoHash: '3baf320cb9f62723f07edb981e6f77803fd3427ac480775f2baa925055fed116', twoHex: '7365636e640a' }"
    );
    let project = Project::from_config(&config).unwrap();
    let bytes = skate_program::bundle(&project)
        .unwrap()
        .0
        .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
        .unwrap();
    std::fs::remove_dir_all(dir.path().join("assets")).unwrap();

    let compiled =
        skate_program::Bundle::from_bytes(&bytes, skate_config::LARGEST_BUILD_SIZE).unwrap();
    let (compiled, program) = compiled.compile().unwrap();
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
    let damaged = repack(&bytes, |program| {
        let at = program
            .windows(6)
            .position(|w| w == b"secnd\n")
            .expect("the file's bytes are in the program");
        program[at] = b'S';
    });
    assert_eq!(
        skate_program::Bundle::from_bytes(&damaged, skate_config::LARGEST_BUILD_SIZE)
            .unwrap_err()
            .to_string(),
        "this `.sk8r` is damaged or incomplete (the embedded file `assets/two.txt` doesn't match its hash); run `skate build` again"
    );
    let parameters = skate_program::development_parameters(&project).unwrap();
    let loaded = skate_program::load_compiled(
        compiled,
        Some(program),
        skate_std::natives(),
        Limits::default().enable_checks(),
        &parameters,
        project.root.clone(),
    )
    .unwrap();
    let main = loaded.entry_function("main").expect("a `main`");
    let mut running = loaded.run(Limits::default().enable_checks());
    let value = running.call(main, Vec::new()).unwrap();
    assert_eq!(running.render(&value), from_source);

    match skate_program::compile_to_run(&project) {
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
        skate_config::read_current_minor()
    );
    std::fs::write(&config, &written).unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("src/index.sk8"),
        "export constant main = (): integer => 1;\n",
    )
    .unwrap();
    let project = Project::from_config(&config).unwrap();
    let bytes = skate_program::bundle(&project)
        .unwrap()
        .0
        .to_bytes(skate_config::DEFAULT_BUILD_SIZE)
        .unwrap();
    std::fs::write(
        &config,
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();

    let compiled =
        skate_program::Bundle::from_bytes(&bytes, skate_config::LARGEST_BUILD_SIZE).unwrap();
    assert_eq!(compiled.contents.config.text, written);

    let damaged = repack(&bytes, |program| {
        let at = program
            .windows(8)
            .position(|w| w == b"as built")
            .expect("the settings are in the program");
        program[at] = b'A';
    });
    assert_eq!(
        skate_program::Bundle::from_bytes(&damaged, skate_config::LARGEST_BUILD_SIZE)
            .unwrap_err()
            .to_string(),
        "this `.sk8r` is damaged or incomplete (its `skate.toml` doesn't match its hash); run `skate build` again"
    );
}
