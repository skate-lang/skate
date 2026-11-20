//! `embedFile('assets/site.css')` from `@skate.embed`, recognised by
//! which definition it is (as `sql` and `opaque` are), so renaming it on
//! import keeps working. Its path must be written in the call, so the
//! compiler knows which file: the file is read here, through
//! `crate::embed::read`, and the call becomes `ExprKind::EmbeddedFile`.

use super::*;
use crate::collect::span;
use crate::embed::{self, LARGE};
use skate_diagnostics::Diagnostic;

impl Checker<'_> {
    /// Whether `def` is `@skate.embed`'s `embedFile`.
    pub(super) fn is_embed_file(&self, def: DefId) -> bool {
        let def = self.analysis.def(def);
        def.name == "embedFile" && self.program.info(def.file).module == "@skate.embed"
    }

    /// A call to `embedFile`: its one argument must be a string literal.
    /// Any other number of arguments goes the ordinary way, which reports
    /// it.
    pub(super) fn embed_file(
        &mut self,
        node: &SyntaxNode,
        args: &[SyntaxNode],
        ret: TypeId,
    ) -> Option<Expr> {
        let [arg] = args else {
            return None;
        };
        let value = if arg.kind() == NAMED_ARG {
            arg.children().filter(|c| is_expr(c.kind())).last()?
        } else {
            arg.clone()
        };
        let file = self.file();
        let callee = node
            .children()
            .find(|c| is_expr(c.kind()))
            .map(|c| c.text().to_string().trim().to_string())
            .unwrap_or_else(|| "embedFile".to_string());
        let literal = (value.kind() == LITERAL)
            .then(|| string_value(value.text().to_string().trim()))
            .flatten();
        let Some(path) = literal else {
            let diagnostic = self.not_written_out(file, &value, &callee);
            self.analysis.diagnostics.push(diagnostic);
            return Some(self.error_expr(node));
        };
        let at = trimmed_range(&value);
        // The calling file's folder and those above it, for a path
        // written from the wrong place.
        let nearby: Vec<String> = if self.program.info(file).package.is_none() {
            let shown = self.program.files.get(file).name.clone();
            let mut dirs = Vec::new();
            let mut dir = Path::new(&shown).parent();
            while let Some(d) = dir.filter(|d| !d.as_os_str().is_empty()) {
                dirs.push(d.to_string_lossy().replace('\\', "/"));
                dir = d.parent();
            }
            dirs
        } else {
            Vec::new()
        };
        let root = self.program.embed_root(file).map(Path::to_path_buf);
        // One read per file and root: two calls naming it share the
        // entry.
        let index = match self.embedded_at(root.as_deref(), &path) {
            Some(index) => index,
            // A pattern's one match is then read as a path written out,
            // and what's wrong with it is said under its own name.
            None => match embed::find(root.as_deref(), &path).map(|found| {
                let read = embed::read(root.as_deref(), &found, &nearby);
                (found, read)
            }) {
                Err(problem) => {
                    let diagnostic = embed::diagnostic(file, at, &callee, &path, &problem);
                    self.analysis.diagnostics.push(diagnostic);
                    return Some(self.error_expr(node));
                }
                Ok((found, Err(problem))) => {
                    let diagnostic = embed::diagnostic(file, at, &callee, &found, &problem);
                    self.analysis.diagnostics.push(diagnostic);
                    return Some(self.error_expr(node));
                }
                Ok((_, Ok(read))) => {
                    let read = embed::Embedded {
                        written: path.clone(),
                        ..read
                    };
                    let large = read.contents.len() as u64 > LARGE;
                    if large {
                        let size = read.contents.len() as u64;
                        self.analysis
                            .lints
                            .push(embed::large(file, at.clone(), &path, size));
                    }
                    self.module.embedded.push(read);
                    self.embedded_roots.push(root.clone());
                    self.module.embedded.len() as u32 - 1
                }
            },
        };
        Some(self.make(node, ExprKind::EmbeddedFile(index), ret))
    }

    /// The entry already read for `path`, as written, under `root`.
    fn embedded_at(&self, root: Option<&Path>, path: &str) -> Option<u32> {
        self.module
            .embedded
            .iter()
            .zip(&self.embedded_roots)
            .position(|(e, r)| e.written == path && r.as_deref() == root)
            .map(|i| i as u32)
    }

    /// E0650: the argument isn't the path written out. When it's a name
    /// whose value is a literal, the help writes that literal in.
    fn not_written_out(&self, file: FileId, value: &SyntaxNode, callee: &str) -> Diagnostic {
        let at = trimmed_range(value);
        let diagnostic = Diagnostic::error(
            "E0650",
            format!("`{callee}` needs the file's path written here, in quotes"),
        )
        .note("An embedded file is read when the program is compiled and becomes part of it, so the compiler has to see which file in the call itself.");
        if let Some((literal, from)) = self.literal_behind(file, value) {
            return diagnostic
                .primary(span(file, at), "a name, not the path itself")
                .secondary(from, "the path is here")
                .help(format!("write the path in the call: `{callee}({literal})`"));
        }
        diagnostic
            .primary(span(file, at), "not a path written in quotes")
            .help("write the path as text in quotes, starting from the folder that holds `skate.toml`. To choose between files while the program runs, embed each one and choose between the values")
    }

    /// For a name bound to a string literal (`constant path =
    /// 'assets/site.css';`), the literal as written and where.
    fn literal_behind(
        &self,
        file: FileId,
        value: &SyntaxNode,
    ) -> Option<(String, skate_diagnostics::Span)> {
        let (decl_file, literal) = self.bound_value(file, value)?;
        if literal.kind() != LITERAL {
            return None;
        }
        string_value(literal.text().to_string().trim())?;
        Some((
            literal.text().to_string().trim().to_string(),
            span(decl_file, trimmed_range(&literal)),
        ))
    }

    /// For a name declared with a value (`constant path = …;`, here or
    /// at the top of any file), that value's expression and its file.
    pub(super) fn bound_value(
        &self,
        file: FileId,
        value: &SyntaxNode,
    ) -> Option<(FileId, SyntaxNode)> {
        if value.kind() != NAME_REF {
            return None;
        }
        let start = name_range(value).start;
        let (decl_file, range) = match self.analysis.resolution(file, start)? {
            Resolution::Local { file, range } => (*file, range.clone()),
            Resolution::Def(def) => {
                let def = self.analysis.def(*def);
                (def.file, def.name_range.clone())
            }
            Resolution::Builtin => return None,
        };
        let root = if decl_file == file {
            value.ancestors().last()?
        } else {
            skate_syntax::parse(&self.program.files.get(decl_file).text).syntax_node()
        };
        // The declaration whose name is at `range`: `constant path = '…';`.
        let binding = root
            .descendants()
            .filter(|n| n.kind() == BINDING_DECL)
            .find(|b| {
                b.children()
                    .find(|c| c.kind() == IDENT_PAT)
                    .and_then(|p| p.children().find(|c| c.kind() == NAME))
                    .is_some_and(|name| trimmed_range(&name) == range)
            })?;
        Some((
            decl_file,
            binding.children().filter(|c| is_expr(c.kind())).last()?,
        ))
    }

    /// The path an argument was embedded from, when it can be traced: an
    /// `embedFile('…')` call, or a name declared as one. With where that
    /// call is. For a pattern, the path it matches.
    pub(super) fn embedded_path(
        &self,
        arg: &SyntaxNode,
    ) -> Option<(String, skate_diagnostics::Span)> {
        self.embedded_path_in(self.file(), arg)
    }

    /// [`embedded_path`](Self::embedded_path) for an argument in `file`.
    pub(super) fn embedded_path_in(
        &self,
        file: FileId,
        arg: &SyntaxNode,
    ) -> Option<(String, skate_diagnostics::Span)> {
        let (call_file, call) = if arg.kind() == CALL_EXPR {
            (file, arg.clone())
        } else {
            self.bound_value(file, arg)?
        };
        if call.kind() != CALL_EXPR {
            return None;
        }
        let callee = call.children().find(|c| is_expr(c.kind()))?;
        if callee.kind() != NAME_REF {
            return None;
        }
        let Resolution::Def(def) = self
            .analysis
            .resolution(call_file, name_range(&callee).start)?
            .clone()
        else {
            return None;
        };
        if !self.is_embed_file(def) {
            return None;
        }
        let list = call.children().find(|c| c.kind() == ARG_LIST)?;
        let literal = list.children().find(|c| is_expr(c.kind()))?;
        if literal.kind() != LITERAL {
            return None;
        }
        let path = string_value(literal.text().to_string().trim())?;
        // A pattern stands for the file it matches, whose name is the
        // one served. One that matches no single file is reported at
        // the call.
        let path = if embed::is_pattern(&path) {
            let root = self.program.embed_root(call_file);
            embed::find(root, &path).ok()?
        } else {
            path
        };
        Some((path, span(call_file, trimmed_range(&call))))
    }

    /// E0693: `addFile` given a file whose extension isn't in the table,
    /// and no content type. Only when the file traces to its
    /// `embedFile`; otherwise the table refuses it when it's built.
    pub(super) fn check_file_type(&mut self, slots: &[Option<SyntaxNode>]) {
        let given = slots.get(3).and_then(|s| s.as_ref());
        if given.is_some_and(|g| g.kind() != LITERAL || g.text().to_string().trim() != "null") {
            return;
        }
        let Some(Some(file_arg)) = slots.get(2) else {
            return;
        };
        let Some((path, embedded_at)) = self.embedded_path(file_arg) else {
            return;
        };
        if skate_route::content_type::content_type(&path).is_some() {
            return;
        }
        let file = self.file();
        let headline = match skate_route::content_type::extension(&path) {
            Some(extension) => {
                format!("Skate doesn't know the content type of a `.{extension}` file")
            }
            None => {
                format!("Skate can't tell the content type of `{path}`, which has no extension")
            }
        };
        let route = slots
            .get(1)
            .and_then(|s| s.as_ref())
            .map_or("'/…'".to_string(), |p| {
                p.text().to_string().trim().to_string()
            });
        let file_text = file_arg.text().to_string().trim().to_string();
        let given_at = span(file, trimmed_range(file_arg));
        let mut diagnostic =
            Diagnostic::error("E0693", headline).primary(given_at, "no content type given");
        // Pointed at where it's embedded, unless that's the argument itself.
        if embedded_at != given_at {
            diagnostic = diagnostic.secondary(embedded_at, "the file");
        }
        self.analysis.diagnostics.push(
            diagnostic
                .note("`addFile` reads the content type from the file's extension, from a short list (`skate explain E0693` shows it), and doesn't guess for the rest: a browser handed the wrong type can treat a file as something it isn't.")
                .help(format!(
                    "give the type as a third argument. `.addFile({route}, {file_text}, 'application/octet-stream')` sends it as a download; write the file's own type there if a page uses it"
                )),
        );
    }
}

use std::path::Path;
