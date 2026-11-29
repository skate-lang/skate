//! `ConnectionGroups` through `@skate.test`'s client (decisions:
//! *WebSockets and pub/sub*, 29), where the corpus can't go: a group's
//! name of 256 bytes and a close's reason of 124, built while the
//! program runs, each stop the run. What runs is
//! `corpus/features/connection_groups`; a real server's groups are
//! `skate-serve`'s `connection_groups.rs`.

use skate_semantics::Project;
use skate_vm::Limits;

/// A project whose `src/index.sk8` is `index`.
fn project(index: &str) -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), index).unwrap();
    let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
    (dir, project)
}

/// Calls `function` of the entrypoint as `skate test` would, on a thread
/// of its own: its result rendered, or the message of what stopped it.
fn run(index: &str, function: &str) -> Result<String, String> {
    let (index, function) = (index.to_string(), function.to_string());
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let (_dir, project) = project(&index);
            let loaded = skate_program::load(&project).unwrap_or_else(|e| panic!("{e}"));
            let called = loaded.entry_function(&function).expect("the function");
            let mut run = loaded.run(Limits::default().enable_checks());
            run.vm_mut()
                .set_logging(skate_vm::Logging::Capture(Vec::new()));
            match run.call(called, Vec::new()) {
                Ok(value) => Ok(run.render(&value)),
                Err(trap) => Err(trap.message),
            }
        })
        .unwrap()
        .join()
        .unwrap()
}

/// The groups are made inside the app's context, not as a constant of
/// their own: kept with it, as every top-level handle is, so each
/// connection's runs reach the same ones.
const GROUPS: &str = "import @skate.http [Application, Request, Response];
import @skate.http.groups [ConnectionGroups];
import @skate.http.websocket [WebSocket, WebSocketHandler];
import @skate.test [connectWebSocket, WebSocketClient];

type Context = { groups: ConnectionGroups };

// Joins the group the message names.
constant join = (socket: WebSocket, state: {}, text: string, context: Context): Result<{}, Error> => {
    context.groups.add(socket, text);
    return ok(state);
};

constant respond = (request: Request, response: Response, context: Context): Response =>
    response
        .upgrade(request, WebSocketHandler.create(onTextMessage = join), context)
        .catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    onRequest = respond,
    context = Context({ groups: ConnectionGroups.create() }),
);

constant joined = (name: string): WebSocketClient => {
    constant client = connectWebSocket(app, Request.create('GET', '/'));
    client.sendText(name);
    return client;
};

// 85 `€`s take 255 bytes, and one more `x` 256.
constant longest = ''.padEnd(85, '€');

export constant fits = (): string => {
    constant client = joined(longest);
    app.context.groups.sendText(longest, 'in');
    return `{client.received.join(',')} {app.context.groups.count(longest)}`;
};

// The connection's function panics adding it: it fails as any panic in
// one does, and the connection is closed 1011.
export constant addOver = (): string => {
    constant client = joined(`{longest}x`);
    return `{client.closed?.code ?? 0}`;
};

export constant sendOver = (): void => app.context.groups.sendText(`{longest}x`, 'hello');

export constant countOver = (): integer => app.context.groups.count(`{longest}x`);

// 41 `€`s take 123 bytes, and 42 take 126.
export constant reasonFits = (): string => {
    constant client = joined('room');
    app.context.groups.close('room', 4000, ''.padEnd(41, '€'));
    return `{client.closed?.code ?? 0} {(client.closed?.reason ?? '').byteLength}`;
};

export constant reasonOver = (): void => app.context.groups.close('room', 4000, ''.padEnd(42, '€'));

export constant closeAllOver = (): void => app.context.groups.closeAll(4000, ''.padEnd(42, '€'));

export constant codeOver = (): void => app.context.groups.closeAll(1000 + 6);
";

const NAME_OVER: &str = "a group's name is at most 255 bytes of UTF-8, and this one takes 256: name the group by an id (`user:{id}`) rather than by what it's about";

/// A name is counted in bytes, not characters: 85 `€` (255 bytes) is a
/// group, and one byte more panics in every function that takes a name
/// (decisions: *WebSockets and pub/sub*, 29).
#[test]
fn a_name_over_255_bytes_panics_counting_bytes() {
    assert_eq!(run(GROUPS, "fits"), Ok("'in 1'".to_string()));
    assert_eq!(run(GROUPS, "addOver"), Ok("'1011'".to_string()));
    for function in ["sendOver", "countOver"] {
        assert_eq!(
            run(GROUPS, function),
            Err(NAME_OVER.to_string()),
            "{function}"
        );
    }
}

/// A group's close holds its reason and code to `socket.close`'s rules:
/// 123 bytes of reason is sent whole, 126 panics, in `close` and
/// `closeAll` alike, and so does a code that can't be sent (decisions:
/// *WebSockets and pub/sub*, 15 and 29).
#[test]
fn a_groups_close_holds_to_the_close_frames_limits() {
    assert_eq!(run(GROUPS, "reasonFits"), Ok("'4000 123'".to_string()));
    let over = "a close's reason is at most 123 bytes of UTF-8, and this one takes 126: shorten it, and send the detail as a message before closing";
    for function in ["reasonOver", "closeAllOver"] {
        assert_eq!(run(GROUPS, function), Err(over.to_string()), "{function}");
    }
    assert_eq!(
        run(GROUPS, "codeOver"),
        Err("1006 can't be sent as a close code: 1006 means the connection dropped without a close, so it's only ever read. Use a `CloseCode`, such as `CloseCode.normal` (1000), or one of your own from 4000 to 4999".to_string())
    );
}
