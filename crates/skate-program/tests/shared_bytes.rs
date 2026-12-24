//! A top-level constant's bytes are the loaded program's: every request
//! shares them rather than copying them in, they aren't charged to a
//! request's memory, and a response hands them to the server as they
//! are. (The bytes themselves, through every stage, are
//! `corpus/features/embedded_files`.)

use skate_program::Loaded;
use skate_semantics::Project;
use skate_vm::{FrozenValue, Limits, TrapKind};

/// Two MiB: twice the memory a request is given below.
const SIZE: usize = 2 * 1024 * 1024;

const PROGRAM: &str = "import @skate.embed [embedFile];
import @skate.html [html];
import @skate.http [Application, Request, Response];

constant big = embedFile('assets/big.bin');

// Reads the constant's bytes.
export constant read = (): { length: integer, start: string } => {
    return { length: big.contents.length, start: big.contents.slice(0, 4).toHex() };
};

// Makes a copy of them, which is the request's own.
export constant copied = (): integer => big.contents.slice(1, big.contents.length).length;

// Serves them.
export constant app = Application.create(onRequest = respond, context = {});

constant respond = (request: Request, response: Response, context: {}): Response =>
    response.setBody(big.contents, 'application/octet-stream');

// Serves a page made by the request.
export constant page = (request: Request, response: Response): Response =>
    response.setHtml(html`<p>made by {request.method}</p>`);
";

fn load(limits: Limits) -> (tempfile::TempDir, Loaded) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), PROGRAM).unwrap();
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    let big: Vec<u8> = (0..SIZE).map(|i| (i % 251) as u8).collect();
    std::fs::write(dir.path().join("assets/big.bin"), big).unwrap();
    let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
    let loaded = skate_program::load_with(
        &project,
        skate_std::natives(),
        limits,
        &Default::default(),
        skate_program::Tests::LeaveOut,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    (dir, loaded)
}

/// Runs `name` (which takes no arguments) in a fresh request.
fn request(loaded: &Loaded, name: &str, limits: Limits) -> Result<String, TrapKind> {
    let function = loaded.entry_function(name).expect(name);
    let mut run = loaded.run(limits);
    let value = run.call(function, Vec::new()).map_err(|trap| trap.kind)?;
    Ok(run.render(&value))
}

/// The frozen buffer of the first `bytes` in the constants.
fn frozen_bytes(loaded: &Loaded) -> *const u8 {
    fn find(value: &FrozenValue) -> Option<*const u8> {
        match value {
            FrozenValue::Bytes(data) => Some(data.as_ptr()),
            FrozenValue::Record { fields: items, .. } | FrozenValue::Array(items) => {
                items.iter().find_map(find)
            }
            _ => None,
        }
    }
    loaded
        .globals
        .iter()
        .find_map(find)
        .expect("a frozen `bytes`")
}

/// Each request reading the constant is charged nothing for its bytes,
/// though they are twice its memory; a copy of them is charged, and
/// stops the request. The next request still reads the bytes as they
/// were, and with memory enough the copy is made: the limit, not
/// something else, stopped it. (`tools/request-lifecycle`, "Workers": what
/// the memory limit counts.)
#[test]
fn a_constants_bytes_are_shared_by_every_request() {
    let small = Limits {
        memory: Some(1024 * 1024),
        ..Limits::default().enable_checks()
    };
    let (_dir, loaded) = load(Limits::default().enable_checks());
    let read = "{ length: 2097152, start: '00010203' }";
    assert_eq!(request(&loaded, "read", small), Ok(read.to_string()));
    assert_eq!(request(&loaded, "read", small), Ok(read.to_string()));
    assert_eq!(
        request(&loaded, "copied", small),
        Err(TrapKind::MemoryLimit)
    );
    assert_eq!(request(&loaded, "read", small), Ok(read.to_string()));
    assert_eq!(
        request(&loaded, "copied", Limits::default().enable_checks()),
        Ok((SIZE - 1).to_string())
    );
}

/// A response's body reaches the server uncopied: a constant's bytes are
/// the loaded program's own buffer, and a page the request made is
/// moved out of the response; both arrive whole.
#[test]
fn a_body_is_handed_to_the_server_without_a_copy() {
    let (_dir, loaded) = load(Limits::default().enable_checks());
    let app = *loaded.app.as_ref().unwrap();
    let mut run = loaded.run(Limits::default().enable_checks());
    let request = skate_std::http::request(
        run.vm(),
        "GET",
        "/",
        &[],
        Vec::new(),
        skate_std::http::Arrival::default(),
    );
    let initial = skate_std::http::initial_response(run.vm());
    let response = run.on_request(app, request, initial).unwrap();
    let sent = skate_std::http::sent(run.vm(), response);
    assert_eq!(sent.body.len(), SIZE);
    assert_eq!(&sent.body[..4], &[0, 1, 2, 3]);
    assert_eq!(sent.body.as_ptr(), frozen_bytes(&loaded));
    drop(run);

    let page = loaded.entry_function("page").unwrap();
    let mut run = loaded.run(Limits::default().enable_checks());
    let request = skate_std::http::request(
        run.vm(),
        "GET",
        "/",
        &[],
        Vec::new(),
        skate_std::http::Arrival::default(),
    );
    let initial = skate_std::http::initial_response(run.vm());
    let response = run.call(page, vec![request, initial]).unwrap();
    let skate_vm::Value::Bytes(body) = run.vm().field(&response, "body") else {
        panic!("a body");
    };
    let made = body.as_ptr();
    drop(body);
    let sent = skate_std::http::sent(run.vm(), response);
    assert_eq!(&sent.body[..], b"<p>made by GET</p>");
    assert_eq!(sent.body.as_ptr(), made);
}
