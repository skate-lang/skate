//! A file the program opens belongs to the run that opened it: what a
//! writer holds back is written when the run ends, a file used after
//! `close` stops the run naming where it was closed, and closing twice
//! does nothing. The rest of `@skate.io`'s files, which a case can
//! show by its result, is `corpus/features/files`; each test's own
//! folder is `corpus/test/folders`.

use skate_semantics::Project;
use skate_vm::Limits;

const SOURCE: &str = r#"import @skate.io [FileReader, FileWriter];

// Writes less than the writer holds back, and neither flushes nor closes.
export constant leaveOpen = (): void => {
    constant file = FileWriter.open('left.txt', 'create') ?? panic('opened');
    file.write(bytes('held back')) ?? panic('written');
};

export constant readAfterClose = (): void => {
    constant file = FileReader.open('left.txt') ?? panic('opened');
    file.close();
    file.close();
    file.readAll() ?? panic('read');
};

export constant writeAfterClose = (): void => {
    constant file = FileWriter.open('left.txt', 'append') ?? panic('opened');
    defer file.close();
    file.close();
    file.write(bytes('more')) ?? panic('written');
};
"#;

const LIMITS: Limits = Limits {
    max_frames: 10_000,
    max_native_depth: 64,
    time: Some(std::time::Duration::from_secs(30)),
    memory: None,
    checked: true,
};

#[test]
fn a_file_belongs_to_the_run_that_opened_it() {
    let project = tempfile::tempdir().expect("a directory");
    std::fs::write(
        project.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n[files]\nwrite = ['left.txt']\n",
            skate_config::read_current_minor()
        ),
    )
    .expect("skate.toml");
    std::fs::create_dir(project.path().join("src")).expect("src");
    std::fs::write(project.path().join("src/index.sk8"), SOURCE).expect("index.sk8");
    let config = project.path().join("skate.toml");
    let left = project.path().join("left.txt");
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let project = Project::from_config(&config).expect("a project");
            skate_std::set_files(
                skate_program::development_files(&project).expect("files"),
                true,
            );
            let loaded = skate_program::load_with(
                &project,
                skate_std::natives(),
                LIMITS,
                &Default::default(),
                skate_program::Tests::LeaveOut,
            )
            .unwrap_or_else(|error| panic!("the program loads: {error}"));
            let function = |name: &str| loaded.entry_function(name).expect(name);

            let mut run = loaded.run(LIMITS);
            run.call(function("leaveOpen"), Vec::new())
                .expect("leaveOpen runs");
            assert_eq!(
                std::fs::read(&left).expect("made"),
                b"",
                "held back while the run goes on"
            );
            drop(run);
            assert_eq!(
                std::fs::read(&left).expect("made"),
                b"held back",
                "written when the run ended"
            );

            // Where `readAll` reads, in the standard library as it is now:
            // the trace names it, and that file's other lines move it.
            let io = include_str!("../../../packages/skate/io.sk8");
            let reads = io
                .lines()
                .position(|line| line.contains("constant chunk = try self.read(limit);"))
                .expect("`readAll` reads")
                + 1;
            let read_after_close = format!(
                "`left.txt` was read after it was closed, at src/index.sk8:11:10: use it before closing it, or open it again\n    at readAll (<@skate.io>:{reads}:35)\n    at readAfterClose (src/index.sk8:13:10)"
            );
            for (name, expected) in [
                ("readAfterClose", read_after_close.as_str()),
                (
                    "writeAfterClose",
                    "`left.txt` was written after it was closed, at src/index.sk8:19:10: use it before closing it, or open it again\n    at writeAfterClose (src/index.sk8:20:10)",
                ),
            ] {
                let trap = loaded
                    .run(LIMITS)
                    .call(function(name), Vec::new())
                    .expect_err(name);
                assert_eq!(trap.to_string(), expected, "{name}");
            }
            assert_eq!(
                std::fs::read(&left).expect("kept"),
                b"held back",
                "nothing written after the close"
            );
        })
        .expect("a thread")
        .join()
        .expect("the runs finished");
}
