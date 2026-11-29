//! WebSockets through `@skate.test`'s client (decisions: *WebSockets and
//! pub/sub*, 4 and 15), where the corpus can't go: the exact edge of
//! `websockets.state`, a close's reason one byte over, and a context
//! holding a `Lock` the accepting run holds, which stops the run. What
//! runs is `corpus/features/websocket`; a real server's connections are
//! `skate-serve`'s `websocket.rs`.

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
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), index).unwrap();
    let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
    (dir, project)
}

/// Calls `function` of the entrypoint as `skate test` would, on a thread
/// of its own, and gives back its result rendered, or what stopped it;
/// `then` sees the result before the run ends.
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
            let mut run = loaded.run(Limits::default().enable_checks());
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

const KEEPS: &str = "import @skate.http [Application, Request, Response];
import @skate.http.websocket [WebSocket, WebSocketHandler];
import @skate.test [connectWebSocket];

type Kept = { kept: string };

constant keep = (socket: WebSocket, state: Kept, text: string, context: {}): Result<Kept, Error> =>
    ok(Kept({ kept: text }));

constant respond = (request: Request, response: Response, context: {}): Response =>
    response
        .upgrade(request, WebSocketHandler.create(onTextMessage = keep), context, Kept({ kept: '' }))
        .catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond, context = {});

// The state the message below leaves.
export constant sample = (): Kept => Kept({ kept: 'ten bytes!' });

export constant main = (): integer => {
    constant client = connectWebSocket(app, Request.create('GET', '/'));
    client.sendText('ten bytes!');
    return client.closed?.code ?? 0;
};
";

/// A state exactly at `websockets.state` is kept, and the same state
/// with the limit one byte lower closes the connection with 1011
/// (decisions: *WebSockets and pub/sub*, 4 and 14).
#[test]
fn a_state_at_the_limit_is_kept_and_one_byte_over_closes_1011() {
    let size = run_with("", KEEPS, "sample", |_, value| {
        skate_std::websocket::state_size(&value.unwrap()).unwrap()
    });
    let at = format!("[profiles.development.websockets]\nstate = '{size}B'\n");
    assert_eq!(run(&at, KEEPS), Ok("0".to_string()));
    let under = format!(
        "[profiles.development.websockets]\nstate = '{}B'\n",
        size - 1
    );
    assert_eq!(run(&under, KEEPS), Ok("1011".to_string()));
}

/// Over the limit, the failure is logged naming the setting, where it's
/// written, and how much the state took.
#[test]
fn a_state_over_the_limit_is_logged_naming_the_setting() {
    let size = run_with("", KEEPS, "sample", |_, value| {
        skate_std::websocket::state_size(&value.unwrap()).unwrap()
    });
    let under = format!(
        "[profiles.development.websockets]\nstate = '{}B'\n",
        size - 1
    );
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
            "error: the WebSocket's `onTextMessage` returned a state of {size}B, more than `websockets.state` allows ({}B): keep less in it (what must outlive the connection belongs in a database), or raise `state` under `[profiles.development.websockets]` in `skate.toml`",
            size - 1
        )]
    );
}

const REASONS: &str = "import @skate.http [Application, Request, Response];
import @skate.http.websocket [WebSocket, WebSocketHandler];
import @skate.test [connectWebSocket, readLog];

// Closes with 41 `€` (three bytes each, 123 in all), or 42 when told.
constant closing = (socket: WebSocket, state: {}, text: string, context: {}): Result<{}, Error> => {
    socket.close(4000, ''.padEnd((text == '42') ? 42 : 41, '€'));
    return ok(state);
};

constant respond = (request: Request, response: Response, context: {}): Response =>
    response
        .upgrade(request, WebSocketHandler.create(onTextMessage = closing), context)
        .catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond, context = {});

constant closedWith = (signs: string): string => {
    constant client = connectWebSocket(app, Request.create('GET', '/'));
    client.sendText(signs);
    return `{client.closed?.code ?? 0} {(client.closed?.reason ?? '').length}`;
};

export constant main = (): string => {
    constant fits = closedWith('41');
    constant over = closedWith('42');
    constant entry = readLog().find((entry) => entry.level == 'error') ?? panic('logged');
    return `{fits} / {over} / {entry.message}`;
};

// The test client's own close is held to the same rule.
export constant fromTheClient = (): string => {
    constant client = connectWebSocket(app, Request.create('GET', '/'));
    client.close(4000, ''.padEnd(42, '€'));
    return 'closed';
};
";

/// A reason is counted in bytes, not characters: 41 `€` (123 bytes) is
/// sent, and 42 (126) panics in the function that closed, which fails
/// like any panic there, closing 1011 (decisions: *WebSockets and
/// pub/sub*, 15).
#[test]
fn a_reason_over_123_bytes_panics_counting_bytes() {
    assert_eq!(
        run("", REASONS),
        Ok("'4000 41 / 1011 0 / the WebSocket\\'s `onTextMessage` failed: a close\\'s reason is at most 123 bytes of UTF-8, and this one takes 126: shorten it, and send the detail as a message before closing'".to_string())
    );
    let stopped = run_with("", REASONS, "fromTheClient", |_, result| {
        result.map(|_| ()).unwrap_err().message
    });
    assert_eq!(
        stopped,
        "a close's reason is at most 123 bytes of UTF-8, and this one takes 126: shorten it, and send the detail as a message before closing"
    );
}

const LIMITS: &str = "import @skate.http [Application, Request, Response];
import @skate.http.websocket [WebSocket, WebSocketHandler];
import @skate.test [connectWebSocket];

// Answers `flood` with ten messages of ten bytes, anything else with
// itself.
constant answer = (socket: WebSocket, state: {}, text: string, context: {}): Result<{}, Error> => {
    if (text == 'flood') {
        for (constant i in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]) {
            try socket.sendText('0123456789');
        }
        return ok(state);
    }
    try socket.sendText(text);
    return ok(state);
};

constant respond = (request: Request, response: Response, context: {}): Response =>
    response
        .upgrade(request, WebSocketHandler.create(onTextMessage = answer), context)
        .catch((error) => ok(response.answer(error)));

export constant app = Application.create(onRequest = respond, context = {});

// How a connection given `text` ended, and how many messages came back.
constant after = (text: string): string => {
    constant client = connectWebSocket(app, Request.create('GET', '/'));
    client.sendText(text);
    return `{client.closed?.code ?? 0}/{client.received.length}`;
};

export constant main = (): string =>
    [after('0123456789'), after('0123456789!'), after('flood')].join(' ');
";

/// The test client holds a connection to the profile's limits, with the
/// server's codes: a message of exactly `websockets.message` arrives and
/// one byte more closes 1009 unread; a run that sends more than
/// `websockets.buffer` before the client reads closes 1013, with nothing
/// of what was waiting delivered (decisions: *WebSockets and pub/sub*,
/// 13, 14 and 35).
#[test]
fn the_test_client_holds_a_connection_to_the_profiles_limits() {
    // 99 bytes of buffer: nine of the flood's ten messages fit.
    let limits = "[profiles.development.websockets]\nmessage = '10B'\nbuffer = '99B'\n";
    assert_eq!(run(limits, LIMITS), Ok("'0/1 1009/0 1013/0'".to_string()));
    // With room for all ten, the flood arrives whole.
    let roomy = "[profiles.development.websockets]\nmessage = '10B'\nbuffer = '100B'\n";
    assert_eq!(run(roomy, LIMITS), Ok("'0/1 1009/0 0/10'".to_string()));
}

const HOLDING: &str = "import @skate.http [Application, Request, Response];
import @skate.http.websocket [WebSocket, WebSocketHandler];
import @skate.lock [Lock];
import @skate.test [connectWebSocket];
import @skate.timestamp [Duration];

type Holding = { name: string, guard: Lock };

constant echo = (socket: WebSocket, state: {}, text: string, context: Holding): Result<{}, Error> =>
    ok(state);

constant respond = (request: Request, response: Response, context: {}): Response => {
    constant guard = Lock.acquire('room', Duration.fromSeconds(1)) ?? panic('free');
    constant holding = Holding({ name: 'room', guard });
    return response
        .upgrade(request, WebSocketHandler.create(onTextMessage = echo), holding)
        .catch((error) => ok(response.answer(error)));
};

export constant app = Application.create(onRequest = respond, context = {});

export constant main = (): integer => connectWebSocket(app, Request.create('GET', '/')).response.status;
";

/// A context holding a `Lock` the accepting run holds can't be kept: the
/// lock goes back as that run ends, before the first message. `upgrade`
/// panics naming where it is (decisions: *WebSockets and pub/sub*, 2).
#[test]
fn a_context_holding_a_held_lock_panics_naming_it() {
    let stopped = run("", HOLDING).unwrap_err();
    assert!(
        stopped.starts_with(
            "a WebSocket can't keep `context.guard`, a `Lock` this run holds: take the lock in the handler's function instead, since this run gives it back as it ends, before the connection's first message\n"
        ),
        "{stopped}"
    );
}
