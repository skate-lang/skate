//! `embedFile('assets/site.css')` from `@skate.embed`, recognised by
//! which definition it is (as `sql` and `opaque` are), so renaming it on
//! import keeps working. Its path must be written in the call, so the
//! compiler knows which file: the file is read here, through
//! `crate::embed::read`, and the call becomes `ExprKind::EmbeddedFile`.
//! `embedFiles('pages/**/*.md')` is recognised the same way, its files
//! found by `crate::embed::find_all` and each read as `embedFile` reads
//! one, and the call becomes an array of `ExprKind::EmbeddedFile`.

use super::*;
use crate::collect::span;
use crate::embed::{self, LARGE, Wanted};
use crate::types::TypeKind;
use skate_diagnostics::Diagnostic;
use std::ops::Range;

impl Checker<'_> {
    /// Whether `def` is `@skate.embed`'s `embedFile`.
    pub(super) fn is_embed_file(&self, def: DefId) -> bool {
        self.is_embed(def, "embedFile")
    }

    /// Whether `def` is `@skate.embed`'s `embedFiles`.
    pub(super) fn is_embed_files(&self, def: DefId) -> bool {
        self.is_embed(def, "embedFiles")
    }

    fn is_embed(&self, def: DefId, name: &str) -> bool {
        let def = self.analysis.def(def);
        def.name == name && self.program.info(def.file).module == "@skate.embed"
    }

    /// The path written in quotes as a call's one argument, where it is
    /// and the name the call uses; `None` for any other number of
    /// arguments, which goes the ordinary way and is reported there.
    /// Anything but a string literal is E0650, and the call's value an
    /// error.
    fn read_written_path(
        &mut self,
        node: &SyntaxNode,
        args: &[SyntaxNode],
        wanted: Wanted,
    ) -> Option<Result<Written, Expr>> {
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
            let diagnostic = self.not_written_out(file, &value, &callee, wanted);
            self.analysis.diagnostics.push(diagnostic);
            return Some(Err(self.error_expr(node)));
        };
        Some(Ok(Written {
            path,
            at: trimmed_range(&value),
            callee,
        }))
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
        let Written { path, at, callee } = match self.read_written_path(node, args, Wanted::File)? {
            Ok(written) => written,
            Err(error) => return Some(error),
        };
        let file = self.file();
        let nearby = self.nearby_folders(file);
        let root = self.program.embed_root(file).map(Path::to_path_buf);
        let package = self.program.info(file).package.clone();
        // One read per file and package: two calls naming it share the
        // entry. A pattern `embedFiles` read into several is looked for
        // again, and refused as matching more than one.
        let index = match self.embedded_in(package.as_deref(), &path)[..] {
            [index] => index,
            // A pattern's one match is then read as a path written out,
            // and what's wrong with it is said under its own name.
            _ => match embed::find(root.as_deref(), &path).map(|found| {
                let read = embed::read(root.as_deref(), &found, &nearby);
                (found, read)
            }) {
                Err(problem) => {
                    let diagnostic =
                        embed::diagnostic(file, at, &callee, &path, Wanted::File, &problem);
                    self.analysis.diagnostics.push(diagnostic);
                    return Some(self.error_expr(node));
                }
                Ok((found, Err(problem))) => {
                    let diagnostic =
                        embed::diagnostic(file, at, &callee, &found, Wanted::File, &problem);
                    self.analysis.diagnostics.push(diagnostic);
                    return Some(self.error_expr(node));
                }
                Ok((_, Ok(read))) => {
                    let read = embed::Embedded {
                        written: path.clone(),
                        package,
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
                    self.module.embedded.len() as u32 - 1
                }
            },
        };
        Some(self.make(node, ExprKind::EmbeddedFile(index), ret))
    }

    /// The calling file's folder and those above it, for a path written
    /// from the wrong place; none for a package's file.
    fn nearby_folders(&self, file: FileId) -> Vec<String> {
        if self.program.info(file).package.is_some() {
            return Vec::new();
        }
        let shown = self.program.files.get(file).name.clone();
        let mut dirs = Vec::new();
        let mut dir = Path::new(&shown).parent();
        while let Some(d) = dir.filter(|d| !d.as_os_str().is_empty()) {
            dirs.push(d.to_string_lossy().replace('\\', "/"));
            dir = d.parent();
        }
        dirs
    }

    /// A call to `embedFiles`: its one argument must be a string
    /// literal, a pattern (or a path). Each file it matches is read as
    /// `embedFile` reads one and stored with the pattern as its written
    /// path, so two calls with one pattern share the files; the call is
    /// the array of them, by path.
    pub(super) fn embed_files(
        &mut self,
        node: &SyntaxNode,
        args: &[SyntaxNode],
        ret: TypeId,
    ) -> Option<Expr> {
        let Written {
            path: pattern,
            at,
            callee,
        } = match self.read_written_path(node, args, Wanted::Files)? {
            Ok(written) => written,
            Err(error) => return Some(error),
        };
        let file = self.file();
        let root = self.program.embed_root(file).map(Path::to_path_buf);
        let package = self.program.info(file).package.clone();
        let mut indices = self.embedded_in(package.as_deref(), &pattern);
        if indices.is_empty() {
            let found = match embed::find_all(root.as_deref(), &pattern) {
                Ok(found) => found,
                Err(problem) => {
                    let diagnostic =
                        embed::diagnostic(file, at, &callee, &pattern, Wanted::Files, &problem);
                    self.analysis.diagnostics.push(diagnostic);
                    return Some(self.error_expr(node));
                }
            };
            // A path written out may have been meant from elsewhere.
            let nearby = if embed::is_pattern(&pattern) {
                Vec::new()
            } else {
                self.nearby_folders(file)
            };
            let mut read = Vec::new();
            for path in &found {
                match embed::read(root.as_deref(), path, &nearby) {
                    Ok(one) => read.push(one),
                    Err(problem) => {
                        let diagnostic =
                            embed::diagnostic(file, at, &callee, path, Wanted::Files, &problem);
                        self.analysis.diagnostics.push(diagnostic);
                        return Some(self.error_expr(node));
                    }
                }
            }
            for one in read {
                let size = one.contents.len() as u64;
                if size > LARGE {
                    self.analysis
                        .lints
                        .push(embed::large(file, at.clone(), &one.path, size));
                }
                self.module.embedded.push(embed::Embedded {
                    written: pattern.clone(),
                    package: package.clone(),
                    ..one
                });
                indices.push(self.module.embedded.len() as u32 - 1);
            }
        }
        let item = match self.sig.types.kind(ret) {
            TypeKind::Array(item) => *item,
            _ => ret,
        };
        let span = self.span(file, trimmed_range(node));
        let items = indices
            .into_iter()
            .map(|index| Expr {
                kind: ExprKind::EmbeddedFile(index),
                ty: item,
                span,
            })
            .collect();
        Some(self.make(node, ExprKind::MakeArray(items), ret))
    }

    /// The entries already read for `written`, a path or pattern as
    /// written, by `package`'s files (`None`: the project's), in order.
    fn embedded_in(&self, package: Option<&str>, written: &str) -> Vec<u32> {
        self.module
            .embedded
            .iter()
            .enumerate()
            .filter(|(_, e)| e.written == written && e.package.as_deref() == package)
            .map(|(i, _)| i as u32)
            .collect()
    }

    /// E0650: the argument isn't the path written out. When it's a name
    /// whose value is a literal, the help writes that literal in.
    fn not_written_out(
        &self,
        file: FileId,
        value: &SyntaxNode,
        callee: &str,
        wanted: Wanted,
    ) -> Diagnostic {
        let at = trimmed_range(value);
        let (headline, note, help) = match wanted {
            Wanted::File => (
                format!("`{callee}` needs the file's path written here, in quotes"),
                "An embedded file is read when the program is compiled and becomes part of it, so the compiler has to see which file in the call itself.",
                "write the path as text in quotes, starting from the folder that holds `skate.toml`. To choose between files while the program runs, embed each one and choose between the values".to_string(),
            ),
            Wanted::Files => (
                format!("`{callee}` needs its pattern written here, in quotes"),
                "Embedded files are read when the program is compiled and become part of it, so the compiler has to see which files in the call itself.",
                format!("write the pattern as text in quotes, starting from the folder that holds `skate.toml`: `{callee}('pages/**/*.md')`. To choose between files while the program runs, embed them all and choose by their `path`"),
            ),
        };
        let what = match wanted {
            Wanted::File => "path",
            Wanted::Files => "pattern",
        };
        let diagnostic = Diagnostic::error("E0650", headline).note(note);
        if let Some((literal, from)) = self.literal_behind(file, value) {
            return diagnostic
                .primary(span(file, at), format!("a name, not the {what} itself"))
                .secondary(from, format!("the {what} is here"))
                .help(format!(
                    "write the {what} in the call: `{callee}({literal})`"
                ));
        }
        diagnostic
            .primary(span(file, at), format!("not a {what} written in quotes"))
            .help(help)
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

    /// The SHA-256 of the file at `path` that a call in `call_file`
    /// embeds: from the files already embedded, or read again when the
    /// call hasn't been checked yet.
    fn embedded_hash(&self, call_file: FileId, path: &str) -> Option<[u8; 32]> {
        let package = self.program.info(call_file).package.clone();
        if let Some(found) = self
            .module
            .embedded
            .iter()
            .find(|e| e.path == path && e.package == package)
        {
            return Some(found.hash);
        }
        let root = self.program.embed_root(call_file);
        embed::read(root, path, &[]).ok().map(|read| read.hash)
    }

    /// `file.toHashedPath(prefix)` in `file`, read as the checker can
    /// read it: the receiver and the prefix's value, `/` when it's left
    /// out and `None` when it isn't written in quotes.
    fn read_hashed_call(&self, call: &SyntaxNode) -> Option<(SyntaxNode, Option<String>)> {
        let field = call.children().find(|c| c.kind() == FIELD_EXPR)?;
        let name = field.children().filter(|c| c.kind() == NAME_REF).last()?;
        if name_text(&name) != "toHashedPath" {
            return None;
        }
        let base = field.children().find(|c| is_expr(c.kind()))?;
        let list = call.children().find(|c| c.kind() == ARG_LIST)?;
        let args: Vec<SyntaxNode> = list
            .children()
            .filter(|c| is_expr(c.kind()) || c.kind() == NAMED_ARG)
            .collect();
        let prefix = match args.as_slice() {
            [] => Some("/".to_string()),
            [arg] => {
                let value = if arg.kind() == NAMED_ARG {
                    let key = arg.children().find(|c| c.kind() == NAME_REF)?;
                    if name_text(&key) != "prefix" {
                        return None;
                    }
                    arg.children().filter(|c| is_expr(c.kind())).last()?
                } else {
                    arg.clone()
                };
                (value.kind() == LITERAL)
                    .then(|| string_value(value.text().to_string().trim()))
                    .flatten()
            }
            _ => return None,
        };
        Some((base, prefix))
    }

    /// The path `` `{css.toHashedPath()}` `` folds to in a route's path:
    /// for a receiver traced to its `embedFile` and a prefix in quotes
    /// that are both right, the path the call gives as the program runs.
    pub(super) fn hashed_path(&self, file: FileId, call: &SyntaxNode) -> Option<String> {
        let (base, prefix) = self.read_hashed_call(call)?;
        let prefix = prefix?;
        let (path, at) = self.embedded_path_in(file, &base)?;
        let name = path.rsplit('/').next().unwrap_or(&path);
        let hash = self.embedded_hash(at.file, &path)?;
        skate_route::files::make_hashed_path(&prefix, name, &hash).ok()
    }

    /// `file.toHashedPath(prefix)`: a prefix written in quotes that isn't
    /// `/` or folders between `/`s (E0784), and a file traced to its
    /// `embedFile` whose name a route can't hold or ends with `.`
    /// (E0785), in the words
    /// the panic uses for the rest as the program runs.
    pub(super) fn check_hashed_path_call(
        &mut self,
        receiver: &SyntaxNode,
        slots: &[Option<SyntaxNode>],
    ) {
        let file = self.file();
        let written = slots.get(1).and_then(Option::as_ref);
        let literal = written.and_then(|value| {
            (value.kind() == LITERAL)
                .then(|| string_value(value.text().to_string().trim()))
                .flatten()
        });
        let traced = self.embedded_path(receiver);
        let name = traced
            .as_ref()
            .map(|(path, _)| path.rsplit('/').next().unwrap_or(path).to_string());
        if let (Some(prefix), Some(value)) = (&literal, written)
            && let Err(problem) = skate_route::files::check_hashed_prefix(prefix)
        {
            let problem = skate_route::files::HashedPathProblem::Prefix(problem);
            let shown = name.as_deref().unwrap_or("site.css");
            let (reason, help) = problem.describe(prefix, shown);
            self.analysis.diagnostics.push(
                Diagnostic::error("E0784", problem.headline(prefix, shown))
                    .primary(span(file, trimmed_range(value)), reason)
                    .note("The prefix is the folders the file is served under: `/`, or folders that start and end with `/`, such as `'/fonts/'`.")
                    .help(help),
            );
            return;
        }
        let (Some((_, embedded_at)), Some(name)) = (traced, name) else {
            return;
        };
        let Err(problem) = skate_route::files::check_hashed_name(&name) else {
            return;
        };
        let prefix = literal.unwrap_or_else(|| "/".to_string());
        let (reason, help) = problem.describe(&prefix, &name);
        let given_at = span(file, trimmed_range(receiver));
        let mut diagnostic =
            Diagnostic::error("E0785", problem.headline(&prefix, &name)).primary(given_at, reason);
        if embedded_at != given_at {
            diagnostic = diagnostic.secondary(embedded_at, "the file");
        }
        self.analysis.diagnostics.push(
            diagnostic
                .note("A hashed path is written as a route's path, with the hash before the last `.` of the name. So the name can't end with `.`, and it holds only characters that a URL path never escapes and that have no meaning in a route pattern.")
                .help(help),
        );
    }

    /// E0693: `addFile` or `setFile` given a file whose extension isn't
    /// in the table, and no content type. Only when the file traces to
    /// its `embedFile`; otherwise `addFile`'s table refuses it when it's
    /// built, and `setFile` sends it as `application/octet-stream`.
    pub(super) fn check_file_type(&mut self, callee: &str, slots: &[Option<SyntaxNode>]) {
        // `routes.addFile(path, file, …)`, `response.setFile(file, request, …)`:
        // the content type is the third argument of each.
        let file_at = if callee == "setFile" { 1 } else { 2 };
        let given = slots.get(3).and_then(|s| s.as_ref());
        if given.is_some_and(|g| g.kind() != LITERAL || g.text().to_string().trim() != "null") {
            return;
        }
        let Some(Some(file_arg)) = slots.get(file_at) else {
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
        let written = |at: usize, otherwise: &str| {
            slots
                .get(at)
                .and_then(|s| s.as_ref())
                .map_or(otherwise.to_string(), |p| {
                    p.text().to_string().trim().to_string()
                })
        };
        let file_text = file_arg.text().to_string().trim().to_string();
        let fixed = if callee == "setFile" {
            format!(
                ".setFile({file_text}, {}, 'application/octet-stream')",
                written(2, "request")
            )
        } else {
            format!(
                ".addFile({}, {file_text}, 'application/octet-stream')",
                written(1, "'/…'")
            )
        };
        let given_at = span(file, trimmed_range(file_arg));
        let mut diagnostic =
            Diagnostic::error("E0693", headline).primary(given_at, "no content type given");
        // Pointed at where it's embedded, unless that's the argument itself.
        if embedded_at != given_at {
            diagnostic = diagnostic.secondary(embedded_at, "the file");
        }
        self.analysis.diagnostics.push(
            diagnostic
                .note(format!("`{callee}` reads the content type from the file's extension, from a short list (`skate explain E0693` shows it), and doesn't guess for the rest. A browser that gets the wrong type can treat a file as something it isn't."))
                .help(format!(
                    "give the type as a third argument. `{fixed}` sends it as a download; write the file's own type there if a page uses it"
                )),
        );
    }
}

use std::path::Path;

/// A path written in quotes in a call: the text inside them, where the
/// literal is, and the name the call uses.
struct Written {
    path: String,
    at: Range<usize>,
    callee: String,
}
