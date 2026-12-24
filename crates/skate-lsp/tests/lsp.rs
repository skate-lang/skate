//! Drives the `skate-lsp` binary over stdin and stdout the way an editor
//! does.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};

struct Client {
    child: Child,
    stdin: ChildStdin,
    messages: Receiver<Value>,
    next_id: i64,
}

impl Client {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_skate-lsp"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (sender, messages) = channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let line = line.trim_end();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(value) = line.strip_prefix("Content-Length: ") {
                        length = value.parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                if sender.send(serde_json::from_slice(&body).unwrap()).is_err() {
                    return;
                }
            }
        });
        Client {
            child,
            stdin,
            messages,
            next_id: 1,
        }
    }

    fn send(&mut self, message: Value) {
        let body = message.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let message = self.receive();
            if message["id"] == id {
                return message["result"].clone();
            }
        }
    }

    fn receive(&self) -> Value {
        self.messages
            .recv_timeout(Duration::from_secs(10))
            .expect("the server should answer within 10 seconds")
    }

    /// The next diagnostics published for `uri`.
    fn diagnostics_for(&self, uri: &str) -> Vec<Value> {
        loop {
            let message = self.receive();
            if message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == uri
            {
                return message["params"]["diagnostics"].as_array().unwrap().clone();
            }
        }
    }
}

fn file_uri(path: &std::path::Path) -> String {
    format!("file://{}", path.canonicalize().unwrap().display())
}

/// A panicking test would otherwise leave the server running: closing
/// its stdin usually stops it, but not if it's wedged, and a `Child`
/// isn't killed when it's dropped.
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn diagnostics_formatting_definition_and_symbols() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src/lib")).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("src/lib/helpers.sk8"),
        "export constant helper = (): integer => 1;\n",
    )
    .unwrap();
    let index = root.join("src/index.sk8");
    std::fs::write(&index, "").unwrap();
    let uri = file_uri(&index);
    let helpers_uri = file_uri(&root.join("src/lib/helpers.sk8"));

    let mut client = Client::start();
    let init = client.request("initialize", json!({ "capabilities": {} }));
    assert_eq!(init["capabilities"]["documentFormattingProvider"], true);
    client.notify("initialized", json!({}));

    // An unknown name, in an unsaved buffer.
    let text = "import lib.helpers [helper];\n\nexport constant   a = helper() + missing;\n";
    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": uri, "languageId": "skate", "version": 1, "text": text } }),
    );
    let diagnostics = client.diagnostics_for(&uri);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert_eq!(diagnostics[0]["code"], "E0206");
    assert_eq!(
        diagnostics[0]["range"]["start"],
        json!({ "line": 2, "character": 33 })
    );

    // Fixing it clears the diagnostics.
    let fixed = "import lib.helpers [helper];\n\nexport constant   a = helper() + 1;\n";
    client.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": uri, "version": 2 }, "contentChanges": [{ "text": fixed }] }),
    );
    assert!(client.diagnostics_for(&uri).is_empty());

    // Formatting returns one edit with the canonical text.
    let edits = client.request(
        "textDocument/formatting",
        json!({ "textDocument": { "uri": uri }, "options": { "tabSize": 4, "insertSpaces": true } }),
    );
    assert_eq!(
        edits[0]["newText"],
        "import lib.helpers [helper];\n\nexport constant a = helper() + 1;\n"
    );

    // Go to definition on `helper(` jumps to the other file.
    let definition = client.request(
        "textDocument/definition",
        json!({ "textDocument": { "uri": uri }, "position": { "line": 2, "character": 23 } }),
    );
    assert_eq!(definition["uri"], helpers_uri);
    assert_eq!(
        definition["range"]["start"],
        json!({ "line": 0, "character": 16 })
    );

    // Hover shows the signature of what a name declares or names, here
    // a function in another file and a constant declared here.
    let hover = client.request(
        "textDocument/hover",
        json!({ "textDocument": { "uri": uri }, "position": { "line": 2, "character": 23 } }),
    );
    assert_eq!(
        hover["contents"]["value"],
        "```skate\nconstant helper = (): integer\n```"
    );
    let hover = client.request(
        "textDocument/hover",
        json!({ "textDocument": { "uri": uri }, "position": { "line": 2, "character": 18 } }),
    );
    assert_eq!(
        hover["contents"]["value"],
        "```skate\nconstant a: integer\n```"
    );
    // On anything else, its type: the `+`'s operand `1`.
    let hover = client.request(
        "textDocument/hover",
        json!({ "textDocument": { "uri": uri }, "position": { "line": 2, "character": 33 } }),
    );
    assert_eq!(hover["contents"]["value"], "```skate\ninteger\n```");

    // Lint warnings show too, once the file has no errors: an unused
    // import.
    let unused = "import lib.helpers [helper];\n\nexport constant a = 1;\n";
    client.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": uri, "version": 3 }, "contentChanges": [{ "text": unused }] }),
    );
    let diagnostics = client.diagnostics_for(&uri);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert_eq!(diagnostics[0]["code"], "L0001");
    assert_eq!(diagnostics[0]["severity"], 2);
    client.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": uri, "version": 4 }, "contentChanges": [{ "text": fixed }] }),
    );
    assert!(client.diagnostics_for(&uri).is_empty());

    // The outline lists the declaration.
    let symbols = client.request(
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": uri } }),
    );
    assert_eq!(symbols[0]["name"], "a");

    // HTML templates are parsed: an error inside one lands in the file.
    let html = "import @skate.html [html, Html];\n\nconstant b = (x: string): Html => html`<script>{x}</script>`;\n";
    client.notify(
        "textDocument/didChange",
        json!({ "textDocument": { "uri": uri, "version": 5 }, "contentChanges": [{ "text": html }] }),
    );
    let diagnostics = client.diagnostics_for(&uri);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert_eq!(diagnostics[0]["code"], "E0635");
    assert_eq!(
        diagnostics[0]["range"]["start"],
        json!({ "line": 2, "character": 47 })
    );

    let _ = client.request("shutdown", Value::Null);
    client.notify("exit", Value::Null);
    let status = client.child.wait().unwrap();
    assert!(status.success());
}

/// A file outside its nearest project's `source` belongs to no project,
/// so the editor checks it on its own, as a file with no `skate.toml`
/// above it: a corpus case beside a repository's root project of tools
/// gets its syntax error shown, where the root project, which doesn't
/// load it, would have shown nothing. A file under `tools/` is checked
/// with the project, names and all.
// describes: "tools/skate-toml#which-project"
#[test]
fn a_file_outside_the_source_folder_is_checked_on_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("tools")).unwrap();
    std::fs::create_dir_all(root.join("corpus")).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\nsource = 'tools'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let case = root.join("corpus/case.sk8");
    std::fs::write(&case, "").unwrap();
    let tool = root.join("tools/index.sk8");
    std::fs::write(&tool, "").unwrap();

    let mut client = Client::start();
    client.request("initialize", json!({ "capabilities": {} }));
    client.notify("initialized", json!({}));
    let uri = file_uri(&case);
    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": uri, "languageId": "skate", "version": 1, "text": "constant a = ;\n" } }),
    );
    let diagnostics = client.diagnostics_for(&uri);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert_eq!(
        diagnostics[0]["range"]["start"],
        json!({ "line": 0, "character": 13 })
    );
    let uri = file_uri(&tool);
    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": uri, "languageId": "skate", "version": 1, "text": "export constant a = missing;\n" } }),
    );
    let diagnostics = client.diagnostics_for(&uri);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert_eq!(diagnostics[0]["code"], "E0206");
}

/// Hover shows an item's doc comment under its signature: on its
/// declaration's name, on a use of it in another file, and on a member read
/// from a value. The nearest wrong answers: no doc on a use (the
/// resolution not followed), the field's doc missing on `amount.cents` (the
/// receiver's type not followed), the type's doc shown for its field.
#[test]
fn hover_shows_doc_comments() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src/lib")).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let money = "/// An amount of money.\nexport type Money = {\n    /// How many cents.\n    cents: integer,\n};\n";
    std::fs::write(root.join("src/lib/money.sk8"), money).unwrap();
    let index = root.join("src/index.sk8");
    let text = "import lib.money [Money];\n\nexport constant main = (): integer => {\n    constant amount = Money({ cents: 1 });\n    return amount.cents;\n};\n";
    std::fs::write(&index, text).unwrap();
    let uri = file_uri(&index);
    let money_uri = file_uri(&root.join("src/lib/money.sk8"));

    let mut client = Client::start();
    client.request("initialize", json!({ "capabilities": {} }));
    client.notify("initialized", json!({}));
    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": uri, "languageId": "skate", "version": 1, "text": text } }),
    );
    assert!(client.diagnostics_for(&uri).is_empty());
    let mut hover = |uri: &str, line: u32, character: u32| {
        client.request(
            "textDocument/hover",
            json!({ "textDocument": { "uri": uri }, "position": { "line": line, "character": character } }),
        )["contents"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    // `Money` where it's used, and where it's declared.
    assert_eq!(
        hover(&uri, 3, 23),
        "```skate\ntype Money = { … }\n```\n\n---\n\nAn amount of money."
    );
    assert_eq!(
        hover(&money_uri, 1, 13),
        "```skate\ntype Money = { … }\n```\n\n---\n\nAn amount of money."
    );
    // `.cents` read from a `Money`: the field, then its doc.
    assert_eq!(
        hover(&uri, 4, 19),
        "```skate\ncents: integer\n```\n\n---\n\nHow many cents."
    );

    let _ = client.request("shutdown", Value::Null);
    client.notify("exit", Value::Null);
}

/// Hover on a value of a union type shows the union as the program wrote
/// it. The nearest wrong answer: the standard library's type first, the
/// order the types were made in.
#[test]
fn hover_shows_a_union_as_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let index = root.join("src/index.sk8");
    let text = "import @skate.errors [SimpleError];\n\ntype NotFound extends Error = {\n    id: integer,\n    getter message: string = (self) => `no {self.id}`,\n};\n\nconstant pick = (missing: boolean): NotFound | SimpleError =>\n    (missing) ? NotFound({ id: 1 }) : SimpleError({ reason: 'broken' });\n\nexport constant main = (): string => {\n    constant picked = pick(true);\n    return picked.message;\n};\n";
    std::fs::write(&index, text).unwrap();
    let uri = file_uri(&index);

    let mut client = Client::start();
    client.request("initialize", json!({ "capabilities": {} }));
    client.notify("initialized", json!({}));
    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": uri, "languageId": "skate", "version": 1, "text": text } }),
    );
    assert!(client.diagnostics_for(&uri).is_empty());
    let hover = client.request(
        "textDocument/hover",
        json!({ "textDocument": { "uri": uri }, "position": { "line": 11, "character": 15 } }),
    )["contents"]["value"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_eq!(hover, "```skate\nNotFound | SimpleError\n```");

    let _ = client.request("shutdown", Value::Null);
    client.notify("exit", Value::Null);
}

/// Hover on a value whose type is an alias shows the alias as the
/// definition around it wrote it, then what it stands for, and
/// go-to-definition on the alias's name reaches its declaration. The
/// nearest wrong answers: the other alias for the same type, written
/// first (`Step<string>` for `act`), the function type alone, or no
/// definition for a name in a type.
#[test]
fn hover_shows_an_alias_as_written_and_what_it_stands_for() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    let index = root.join("src/index.sk8");
    let text = "type Step<$Context> = (context: $Context, count: integer) => integer;\ntype Action<$Context> = (context: $Context, count: integer) => integer;\n\nconstant runStep = (step: Step<string>): integer => step('a', 1);\n\nexport constant main = (): integer => {\n    constant act: Action<string> = (context: string, count: integer) => count;\n    return runStep(act);\n};\n";
    std::fs::write(&index, text).unwrap();
    let uri = file_uri(&index);

    let mut client = Client::start();
    client.request("initialize", json!({ "capabilities": {} }));
    client.notify("initialized", json!({}));
    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": uri, "languageId": "skate", "version": 1, "text": text } }),
    );
    assert!(client.diagnostics_for(&uri).is_empty());
    let mut hover = |line: u32, character: u32| {
        client.request(
            "textDocument/hover",
            json!({ "textDocument": { "uri": uri }, "position": { "line": line, "character": character } }),
        )["contents"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let shown = |alias: &str| {
        format!(
            "```skate\n{alias}\n```\n\n---\n\n`{alias}` is\n\n```skate\n(context: string, count: integer) => integer\n```"
        )
    };
    // `act`, in `main`, which writes `Action<string>`.
    assert_eq!(hover(6, 14), shown("Action<string>"));
    // `step`, in `runStep`, which writes `Step<string>`.
    assert_eq!(hover(3, 53), shown("Step<string>"));
    let definition = client.request(
        "textDocument/definition",
        json!({ "textDocument": { "uri": uri }, "position": { "line": 6, "character": 20 } }),
    );
    assert_eq!(definition["uri"], uri);
    assert_eq!(
        definition["range"]["start"],
        json!({ "line": 1, "character": 5 })
    );

    let _ = client.request("shutdown", Value::Null);
    client.notify("exit", Value::Null);
}

/// Hover on a translated message shows the default message file's text and
/// translator's note, then where else it stands; go-to-definition lands
/// on its key in the default message file. The nearest wrong answers: the
/// message's type (the field's generic hover), another language's text,
/// or a definition in the `.sk8` file.
#[test]
fn a_message_shows_its_text_and_leads_to_its_message_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("i18n")).unwrap();
    std::fs::write(
        root.join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("i18n/pages.en.mf2"),
        "@locale en\n---\n\n# Greets a visitor who has signed before.\nwelcome-back = Welcome back, {$name}!\n",
    )
    .unwrap();
    std::fs::write(
        root.join("i18n/pages.fr.mf2"),
        "@locale fr\n---\n\nwelcome-back = Bon retour, {$name} !\n",
    )
    .unwrap();
    std::fs::write(root.join("i18n/pages.it.mf2"), "@locale it\n---\n").unwrap();
    let index = root.join("src/index.sk8");
    let text = "import @skate.i18n [Translator];\n\nconstant translator = Translator.create('en', ['en', 'fr']).addMessages('i18n/pages');\n\nexport constant main = (): string => translator.matchLocale().welcomeBack.fill({ name: 'Ada' });\n";
    std::fs::write(&index, text).unwrap();
    let uri = file_uri(&index);

    let mut client = Client::start();
    client.request("initialize", json!({ "capabilities": {} }));
    client.notify("initialized", json!({}));
    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": uri, "languageId": "skate", "version": 1, "text": text } }),
    );
    // `welcomeBack` starts at column 62 of line 4.
    let position =
        json!({ "textDocument": { "uri": uri }, "position": { "line": 4, "character": 64 } });
    let hover = client.request("textDocument/hover", position.clone());
    assert_eq!(
        hover["contents"]["value"],
        "`welcome-back` in i18n/pages.en.mf2 (en)\n\n```mf2\nWelcome back, {$name}!\n```\n\nGreets a visitor who has signed before.\n\nAlso in fr; missing in it"
    );
    let definition = client.request("textDocument/definition", position);
    assert_eq!(definition["uri"], file_uri(&root.join("i18n/pages.en.mf2")));
    assert_eq!(
        definition["range"]["start"],
        json!({ "line": 4, "character": 0 })
    );

    let _ = client.request("shutdown", Value::Null);
    client.notify("exit", Value::Null);
}
