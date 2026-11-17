//! Event streams through `@skate.test`'s client (decisions: *WebSockets
//! and pub/sub*, 30), where the corpus can't go: the exact edge of the
//! state's cap, `websockets.state`, a context holding a `Lock` the
//! answering run holds, which stops the run, and a response whose body
//! is set again after `setEventStream`. What runs is
//! `corpus/features/event_stream`; a real server's streams are
//! `skate-runtime`'s and `skate-serve`'s `event_stream.rs`.

use skate_semantics::Project;
use skate_vm::Limits;

/// A project whose `skate.toml` adds `config` and whose `src/index.sk8`
/// is `index`.
fn project(config: &str, index: &str) -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n{config}",
            skate_config::toolchain()
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), index).unwrap();
    let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
    (dir, project)
}

/// Calls `function` of the entrypoint as `skate test` would, on a thread
/// of its own; `then` sees the result before the run ends.
fn run_with<T: Send + 'static>(
    config: &str,
    index: &str,
    function: &str,
    then: impl FnOnce(&mut skate_program::Run<'_>, Result<skate_vm::Value, skate_vm::Trap>) -> T
    + Send
    + 'static,
) -> T {
    let (config, index, function) = (config.to_string(), index.to_string(), function.to_string());
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let (_dir, project) = project(&config, &index);
            let loaded = skate_program::load(&project).unwrap_or_else(|e| panic!("{e}"));
            let called = loaded.entry_function(&function).expect("the function");
            let mut run = loaded.run(Limits::default());
            run.vm_mut()
                .set_logging(skate_vm::Logging::Capture(Vec::new()));
            let result = run.call(called, Vec::new());
            then(&mut run, result)
        })
        .unwrap()
        .join()
        .unwrap()
}

fn run(config: &str, index: &str) -> Result<String, String> {
    run_with(config, index, "main", |run, result| match result {
        Ok(value) => Ok(run.render(&value)),
        Err(trap) => Err(trap.to_string()),
    })
}

const KEEPS: &str = "import @skate.http [Application, EventStream, EventStreamHandler, Request, Response];
import @skate.test [connectEventStream];

type Kept = { kept: string };

constant keep = (context: {}, stream: EventStream, state: Kept): Result<Kept, Error> =>
    ok(Kept({ kept: 'ten bytes!' }));

constant respond = (context: {}, request: Request, response: Response): Response =>
    response.setEventStream(request, EventStreamHandler.create(onOpen = keep), context, Kept({ kept: '' }));

export constant app = Application.create(context = {}, onRequest = respond);

// The state `onOpen` returns.
export constant sample = (): Kept => Kept({ kept: 'ten bytes!' });

export constant main = (): boolean => connectEventStream(app, Request.create('GET', '/')).closed;
";

/// A state exactly at `websockets.state` is kept and the stream stays
/// open; the same state with the limit one byte lower ends it, logged
/// naming the setting (decisions: *WebSockets and pub/sub*, 4 and 30).
#[test]
fn a_state_at_the_limit_is_kept_and_one_byte_over_ends_the_stream() {
    let size = run_with("", KEEPS, "sample", |_, value| {
        skate_std::websocket::state_size(&value.unwrap()).unwrap()
    });
    let at = format!("[profiles.development.websockets]\nstate = '{size}B'\n");
    assert_eq!(run(&at, KEEPS), Ok("false".to_string()));
    let under = format!(
        "[profiles.development.websockets]\nstate = '{}B'\n",
        size - 1
    );
    assert_eq!(run(&under, KEEPS), Ok("true".to_string()));
    let logged = run_with(&under, KEEPS, "main", |run, _| {
        run.vm_mut()
            .take_logged()
            .into_iter()
            .map(|entry| format!("{}: {}", entry.level.name(), entry.message))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        logged,
        [format!(
            "error: the event stream's `onOpen` returned a state of {size}B, more than `websockets.state` allows ({}B): keep less in it (what must outlive the connection belongs in a database), or raise `state` under `[profiles.development.websockets]` in `skate.toml`",
            size - 1
        )]
    );
}

const LOCKED: &str =
    "import @skate.http [Application, EventStream, EventStreamHandler, Request, Response];
import @skate.lock [Lock];
import @skate.test [connectEventStream];
import @skate.timestamp [Duration];

type Holding = { guard: Lock };

constant nothing: EventStreamHandler<Holding, {}> = EventStreamHandler.create();

constant respond = (context: {}, request: Request, response: Response): Response => {
    constant guard = Lock.acquire('stream', Duration.fromSeconds(1)) ?? panic('free');
    return response.setEventStream(request, nothing, Holding({ guard }));
};

export constant app = Application.create(context = {}, onRequest = respond);

export constant main = (): boolean => connectEventStream(app, Request.create('GET', '/')).closed;
";

/// A context holding a `Lock` the answering run holds can't be kept with
/// the stream: the run panics, naming where it is.
#[test]
fn a_context_holding_a_held_lock_panics_naming_it() {
    let result = run("", LOCKED);
    let stopped = result.unwrap_err();
    assert!(
        stopped.contains("an event stream can't keep `context.guard`, a `Lock` this run holds"),
        "{stopped}"
    );
}

const REPLACED: &str = "import @skate.http [Application, EventStreamHandler, Request, Response];
import @skate.test [connectEventStream];

// Answers with a stream, then sets the body again: an ordinary response.
constant nothing: EventStreamHandler<{}, {}> = EventStreamHandler.create();

constant respond = (context: {}, request: Request, response: Response): Response =>
    response.setEventStream(request, nothing, context).setText('not a stream');

export constant app = Application.create(context = {}, onRequest = respond);

export constant main = (): string => {
    constant client = connectEventStream(app, Request.create('GET', '/'));
    return `{client.response.status} {client.response.headers.get('content-type') ?? ''} {client.closed}`;
};

export constant reads = (): integer =>
    connectEventStream(app, Request.create('GET', '/')).received().length;
";

/// A response whose body is set again after `setEventStream` is the
/// response it now is, and no stream: reading one panics, saying what
/// the app answered.
#[test]
fn a_body_set_again_is_an_ordinary_response() {
    assert_eq!(
        run("", REPLACED),
        Ok("'200 text/plain; charset=utf-8 false'".to_string())
    );
    let stopped = run_with("", REPLACED, "reads", |_, result| {
        result.map(|_| ()).unwrap_err().message
    });
    assert_eq!(
        stopped,
        "the app answered with 200, not an event stream, so there's nothing to read: `client.response` is what it answered"
    );
}
