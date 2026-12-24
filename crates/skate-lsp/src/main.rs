//! The `skate lsp` program: the Skate language server.
//!
//! Editors start it as `skate lsp` and talk to it over stdin and stdout.
//! It keeps the open documents, re-analyses on every change (the whole
//! project, with unsaved buffers in place of the files on disk), and
//! answers: diagnostics, formatting, go to definition, references and the
//! document outline. Logs go to stderr, since stdout is the protocol.

mod convert;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use lsp_server::{Connection, Message, Notification, Request, Response};
use lsp_types::notification::{
    DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument, Notification as _,
    PublishDiagnostics,
};
use lsp_types::request::{
    DocumentSymbolRequest, Formatting, GotoDefinition, References, Request as _,
};
use lsp_types::{
    DocumentSymbol, DocumentSymbolResponse, GotoDefinitionResponse, InitializeParams, Location,
    OneOf, PublishDiagnosticsParams, ServerCapabilities, SymbolKind, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextEdit, Uri,
};
use skate_diagnostics::{Diagnostic, FileId, Level};
use skate_semantics::{Analysis, DefKind, Program, Project};

use crate::convert::LineIndex;

/// Run the Skate language server over stdin and stdout
///
/// Editors start this themselves; it isn't meant to be run by hand.
#[derive(Parser)]
#[command(
    name = "skate lsp",
    bin_name = "skate lsp",
    version,
    disable_help_flag = true
)]
struct Args {
    /// Print help
    #[arg(short = 'h', long, action = clap::ArgAction::HelpLong)]
    help: Option<bool>,
}

fn main() -> ExitCode {
    let _args = Args::parse();
    let (connection, io_threads) = Connection::stdio();
    let result = run(&connection);
    drop(connection);
    let joined = io_threads.join();
    let error = match (result, joined) {
        (Ok(()), Ok(())) => return ExitCode::SUCCESS,
        (Err(error), _) => error.to_string(),
        (_, Err(error)) => error.to_string(),
    };
    eprintln!("skate lsp: {error}");
    ExitCode::FAILURE
}

fn capabilities() -> ServerCapabilities {
    ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        document_formatting_provider: Some(OneOf::Left(true)),
        definition_provider: Some(OneOf::Left(true)),
        hover_provider: Some(lsp_types::HoverProviderCapability::Simple(true)),
        references_provider: Some(OneOf::Left(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        ..ServerCapabilities::default()
    }
}

fn run(connection: &Connection) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let capabilities = serde_json::to_value(capabilities())?;
    let params = connection.initialize(capabilities)?;
    let _params: InitializeParams = serde_json::from_value(params)?;
    let mut server = Server {
        documents: HashMap::new(),
    };
    for message in &connection.receiver {
        match message {
            Message::Request(request) => {
                if connection.handle_shutdown(&request)? {
                    return Ok(());
                }
                let response = server.request(request);
                connection.sender.send(Message::Response(response))?;
            }
            Message::Notification(notification) => {
                for message in server.notification(notification) {
                    connection.sender.send(message)?;
                }
            }
            Message::Response(_) => {}
        }
    }
    Ok(())
}

struct Server {
    /// Open documents: canonical path → text.
    documents: HashMap<PathBuf, String>,
}

/// One analysis of the project (or lone file) a document belongs to.
struct Snapshot {
    program: Program,
    /// Where each file in `program` lives on disk (std files have none).
    paths: HashMap<FileId, PathBuf>,
    /// The analysed document's file.
    file: FileId,
    analysis: Analysis,
    diagnostics: Vec<Diagnostic>,
}

impl Server {
    fn snapshot(&self, path: &Path) -> Option<Snapshot> {
        let text = self
            .documents
            .get(path)
            .cloned()
            .or_else(|| std::fs::read_to_string(path).ok())?;
        let project = Project::discover(path).ok().flatten();
        let program = match &project {
            Some(project) => Program::load_with_overlays(project, &self.documents).ok()?,
            None => {
                let mut program = Program::new();
                program.add_file("index", &path.display().to_string(), text.clone());
                program
            }
        };
        let mut paths = HashMap::new();
        let mut file = None;
        for info in program.infos.iter().filter(|info| !info.is_std) {
            let name = &program.files.get(info.id).name;
            let on_disk = match &project {
                Some(project) => project.root.join(name),
                None => PathBuf::from(name),
            };
            let on_disk = on_disk.canonicalize().unwrap_or(on_disk);
            if on_disk == path {
                file = Some(info.id);
            }
            paths.insert(info.id, on_disk);
        }
        // Message files, for go-to-definition to land in.
        for message_file in &program.message_files {
            let on_disk = message_file
                .root
                .join(&program.files.get(message_file.id).name);
            paths.insert(message_file.id, on_disk.canonicalize().unwrap_or(on_disk));
        }
        let file = file?;
        let analysis = skate_semantics::analyze(&program);
        let mut diagnostics =
            skate_syntax::parse(&program.files.get(file).text).to_diagnostics(file);
        if project.is_some() {
            let here = |d: &&Diagnostic| d.primary_span().is_some_and(|span| span.file == file);
            diagnostics.extend(analysis.diagnostics.iter().filter(here).cloned());
            // Lints read a valid program, as `skate check` does.
            let valid = !diagnostics
                .iter()
                .chain(&analysis.diagnostics)
                .any(|d| d.level == Level::Error);
            if valid {
                let lints = skate_lint::lint(&program, &analysis);
                diagnostics.extend(lints.iter().filter(here).cloned());
            }
        }
        Some(Snapshot {
            program,
            paths,
            file,
            analysis,
            diagnostics,
        })
    }

    fn notification(&mut self, notification: Notification) -> Vec<Message> {
        let path = match notification.method.as_str() {
            DidOpenTextDocument::METHOD => {
                let Ok(params) = serde_json::from_value::<lsp_types::DidOpenTextDocumentParams>(
                    notification.params,
                ) else {
                    return Vec::new();
                };
                let Some(path) = convert::path(&params.text_document.uri) else {
                    return Vec::new();
                };
                self.documents
                    .insert(path.clone(), params.text_document.text);
                path
            }
            DidChangeTextDocument::METHOD => {
                let Ok(params) = serde_json::from_value::<lsp_types::DidChangeTextDocumentParams>(
                    notification.params,
                ) else {
                    return Vec::new();
                };
                let Some(path) = convert::path(&params.text_document.uri) else {
                    return Vec::new();
                };
                // Full sync: the last change holds the whole text.
                if let Some(change) = params.content_changes.into_iter().last() {
                    self.documents.insert(path.clone(), change.text);
                }
                path
            }
            DidCloseTextDocument::METHOD => {
                if let Ok(params) = serde_json::from_value::<lsp_types::DidCloseTextDocumentParams>(
                    notification.params,
                ) && let Some(path) = convert::path(&params.text_document.uri)
                {
                    self.documents.remove(&path);
                }
                return Vec::new();
            }
            _ => return Vec::new(),
        };
        // Re-publish diagnostics for every open document: a change in one
        // file can affect names in another.
        let mut messages = Vec::new();
        let mut open: Vec<PathBuf> = self.documents.keys().cloned().collect();
        open.sort();
        if !open.contains(&path) {
            open.push(path);
        }
        for path in open {
            if let Some(message) = self.publish(&path) {
                messages.push(message);
            }
        }
        messages
    }

    fn publish(&self, path: &Path) -> Option<Message> {
        let snapshot = self.snapshot(path)?;
        let source = snapshot.program.files.get(snapshot.file);
        let index = LineIndex::new(&source.text);
        let diagnostics = snapshot
            .diagnostics
            .iter()
            .map(|diagnostic| {
                convert::diagnostic(diagnostic, &index, &snapshot.program.files, &snapshot.paths)
            })
            .collect();
        let params = PublishDiagnosticsParams {
            uri: convert::uri(path)?,
            diagnostics,
            version: None,
        };
        Some(Message::Notification(Notification::new(
            PublishDiagnostics::METHOD.to_string(),
            params,
        )))
    }

    fn request(&mut self, request: Request) -> Response {
        let id = request.id.clone();
        let result = match request.method.as_str() {
            Formatting::METHOD => self.formatting(request.params),
            GotoDefinition::METHOD => self.definition(request.params),
            lsp_types::request::HoverRequest::METHOD => self.hover(request.params),
            References::METHOD => self.references(request.params),
            DocumentSymbolRequest::METHOD => self.symbols(request.params),
            _ => {
                return Response::new_err(
                    id,
                    lsp_server::ErrorCode::MethodNotFound as i32,
                    format!("unsupported request {}", request.method),
                );
            }
        };
        Response::new_ok(id, result)
    }

    fn formatting(&self, params: serde_json::Value) -> serde_json::Value {
        let Ok(params) = serde_json::from_value::<lsp_types::DocumentFormattingParams>(params)
        else {
            return serde_json::Value::Null;
        };
        let Some(path) = convert::path(&params.text_document.uri) else {
            return serde_json::Value::Null;
        };
        let Some(text) = self.documents.get(&path) else {
            return serde_json::Value::Null;
        };
        // Files with syntax errors aren't formatted.
        let Ok(formatted) = skate_format::format(text) else {
            return serde_json::Value::Null;
        };
        if formatted == *text {
            return serde_json::json!([]);
        }
        let index = LineIndex::new(text);
        let edit = TextEdit {
            range: index.range(0..text.len()),
            new_text: formatted,
        };
        serde_json::to_value(vec![edit]).unwrap_or_default()
    }

    /// The snapshot and byte offset for a position in a document.
    fn locate(&self, uri: &Uri, position: lsp_types::Position) -> Option<(Snapshot, usize)> {
        let path = convert::path(uri)?;
        let snapshot = self.snapshot(&path)?;
        let index = LineIndex::new(&snapshot.program.files.get(snapshot.file).text);
        let offset = index.offset(position);
        Some((snapshot, offset))
    }

    fn location(
        snapshot: &Snapshot,
        file: FileId,
        range: std::ops::Range<usize>,
    ) -> Option<Location> {
        let path = snapshot.paths.get(&file)?;
        let index = LineIndex::new(&snapshot.program.files.get(file).text);
        Some(Location {
            uri: convert::uri(path)?,
            range: index.range(range),
        })
    }

    fn definition(&self, params: serde_json::Value) -> serde_json::Value {
        let Ok(params) = serde_json::from_value::<lsp_types::GotoDefinitionParams>(params) else {
            return serde_json::Value::Null;
        };
        let position = params.text_document_position_params;
        let Some((snapshot, offset)) = self.locate(&position.text_document.uri, position.position)
        else {
            return serde_json::Value::Null;
        };
        snapshot
            .analysis
            .definition_at(snapshot.file, offset)
            .and_then(|(file, range)| Self::location(&snapshot, file, range))
            .map(GotoDefinitionResponse::Scalar)
            .and_then(|response| serde_json::to_value(response).ok())
            .unwrap_or_default()
    }

    /// The type of the expression or name under the cursor.
    fn hover(&self, params: serde_json::Value) -> serde_json::Value {
        let Ok(params) = serde_json::from_value::<lsp_types::HoverParams>(params) else {
            return serde_json::Value::Null;
        };
        let position = params.text_document_position_params;
        let Some((snapshot, offset)) = self.locate(&position.text_document.uri, position.position)
        else {
            return serde_json::Value::Null;
        };
        // A name that is or names a declaration: its signature, then its
        // doc comment when it has one. Anything else: its type.
        let item = snapshot
            .analysis
            .item_at(&snapshot.program, snapshot.file, offset);
        let message = snapshot.analysis.message_at(snapshot.file, offset);
        let (range, value) = match (message, item) {
            (Some(message), _) => (message.range.clone(), message.hover.clone()),
            (None, item) => match item {
                Some((range, item)) => {
                    let mut value = format!("```skate\n{}\n```", item.signature);
                    if let Some(doc) = &item.doc {
                        value.push_str("\n\n---\n\n");
                        value.push_str(&doc.markdown);
                    }
                    (range, value)
                }
                None => match snapshot.analysis.type_at(snapshot.file, offset) {
                    Some((range, ty, None)) => (range, format!("```skate\n{ty}\n```")),
                    // An alias's name, then what it stands for.
                    Some((range, ty, Some(expanded))) => (
                        range,
                        format!(
                            "```skate\n{ty}\n```\n\n---\n\n`{ty}` is\n\n```skate\n{expanded}\n```"
                        ),
                    ),
                    None => return serde_json::Value::Null,
                },
            },
        };
        let index = LineIndex::new(&snapshot.program.files.get(snapshot.file).text);
        let hover = lsp_types::Hover {
            contents: lsp_types::HoverContents::Markup(lsp_types::MarkupContent {
                kind: lsp_types::MarkupKind::Markdown,
                value,
            }),
            range: Some(index.range(range)),
        };
        serde_json::to_value(hover).unwrap_or_default()
    }

    fn references(&self, params: serde_json::Value) -> serde_json::Value {
        let Ok(params) = serde_json::from_value::<lsp_types::ReferenceParams>(params) else {
            return serde_json::Value::Null;
        };
        let position = params.text_document_position;
        let Some((snapshot, offset)) = self.locate(&position.text_document.uri, position.position)
        else {
            return serde_json::Value::Null;
        };
        let locations: Vec<Location> = snapshot
            .analysis
            .references(snapshot.file, offset)
            .into_iter()
            .filter_map(|(file, range)| Self::location(&snapshot, file, range))
            .collect();
        serde_json::to_value(locations).unwrap_or_default()
    }

    fn symbols(&self, params: serde_json::Value) -> serde_json::Value {
        let Ok(params) = serde_json::from_value::<lsp_types::DocumentSymbolParams>(params) else {
            return serde_json::Value::Null;
        };
        let Some(path) = convert::path(&params.text_document.uri) else {
            return serde_json::Value::Null;
        };
        let Some(snapshot) = self.snapshot(&path) else {
            return serde_json::Value::Null;
        };
        let index = LineIndex::new(&snapshot.program.files.get(snapshot.file).text);
        #[allow(deprecated)] // `deprecated` is a required field in lsp-types
        let symbols: Vec<DocumentSymbol> = snapshot
            .analysis
            .symbols(snapshot.file)
            .into_iter()
            .map(|def| DocumentSymbol {
                name: def.name.clone(),
                detail: None,
                kind: match def.kind {
                    DefKind::Function => SymbolKind::FUNCTION,
                    DefKind::Value => SymbolKind::CONSTANT,
                    DefKind::Type => SymbolKind::STRUCT,
                    DefKind::SelfFunction { .. } => SymbolKind::METHOD,
                    DefKind::Associated { .. } => SymbolKind::FUNCTION,
                    DefKind::Hook => SymbolKind::OPERATOR,
                    DefKind::Setter { .. } => SymbolKind::PROPERTY,
                },
                tags: None,
                deprecated: None,
                range: index.range(def.range.clone()),
                selection_range: index.range(def.name_range.clone()),
                children: None,
            })
            .collect();
        serde_json::to_value(DocumentSymbolResponse::Nested(symbols)).unwrap_or_default()
    }
}
