//! Regex templates: `` regex`(?<year>\d\{4})-(?<month>\d\{2})` ``.
//!
//! The pattern is parsed here, with the `regex` crate's own parser, so a
//! pattern the engine would refuse is a compile error: lookaround and
//! backreferences (the engine runs in linear time and has neither) get
//! their own messages. Its named groups become the type's record, a
//! group that may not take part `string | null`. Interpolations are values:
//! a `string` is escaped and matches only itself, a `Regex` is inserted
//! with its groups. The pattern text is built when the expression runs
//! and compiled then, once per distinct text.
//!
//! Skate's dialect differs from the crate's in one rule: `\d` is
//! `[0-9]` (and `\D` its complement), so a pattern can't accept digits
//! `integer.parse` then refuses. A digit in any script is `\p{Nd}`.

use super::templates::{Source, place, read_interpolation_value, sources};
use super::*;
use crate::ir::TemplatePart;
use regex_syntax::ast::{self, Ast};
use regex_syntax::hir::{Hir, HirKind};
use skate_diagnostics::{Applicability, Diagnostic, Edit};

/// A piece of the pattern as it is built when the expression runs.
enum Piece {
    Text(String),
    /// A `string` interpolation, escaped to match only itself.
    Escaped(Expr),
    /// A `Regex` interpolation, inserted as code.
    Inserted(Expr),
}

/// A `Regex` interpolation: the marker group standing for it while the
/// pattern is parsed, and the groups it brings.
struct Insert {
    marker: String,
    groups: Vec<Field>,
    at: Range<usize>,
}

/// The prefix of the marker groups standing for `Regex` interpolations
/// while the pattern is checked. A pattern's own group can't use it.
const MARKER: &str = "skateInterpolation";

impl Checker<'_> {
    /// Whether a template's label is `@skate.regex`'s `regex`.
    pub(super) fn is_regex_label(&self, label: &SyntaxNode) -> bool {
        let file = self.file();
        match self.analysis.resolution(file, name_range(label).start) {
            Some(Resolution::Def(def)) => {
                let def = self.analysis.def(*def);
                def.name == "regex" && self.program.info(def.file).module == "@skate.regex"
            }
            _ => false,
        }
    }

    /// The declaration of `@skate.regex`'s `Regex`.
    fn regex_decl(&self) -> Option<crate::types::TypeDeclId> {
        self.sig
            .types
            .decls()
            .find(|(_, d)| d.name == "Regex" && self.program.info(d.file).module == "@skate.regex")
            .map(|(id, _)| id)
    }

    /// The groups record of a `Regex<…>` type, if `ty` is one.
    fn regex_groups(&self, ty: TypeId) -> Option<TypeId> {
        let decl = self.regex_decl()?;
        match self.sig.types.kind(ty) {
            TypeKind::Named(d, args) if *d == decl => args.first().copied(),
            _ => None,
        }
    }

    /// One of `@skate.regex`'s own functions, by name.
    fn regex_function(&self, name: &str) -> Option<crate::ir::FunctionId> {
        let (def, _) = self.analysis.defs_named(name).find(|(_, d)| {
            self.program.info(d.file).module == "@skate.regex"
                && matches!(d.kind, DefKind::Function | DefKind::SelfFunction { .. })
        })?;
        self.functions.get(&def).copied()
    }

    pub(super) fn regex_template(&mut self, node: &SyntaxNode) -> Expr {
        let file = self.file();
        // A quantifier written `{4}` was reported by the parser, and
        // `sources` reads it as the `\{4}` meant.
        let sources = sources(node);
        let string = self.sig.types.string;
        let mut pattern = String::new();
        // Where each byte of `pattern` came from: the source and the
        // offset in its text.
        let mut origin: Vec<(usize, usize)> = Vec::new();
        let mut pieces: Vec<Piece> = Vec::new();
        let mut inserts: Vec<Insert> = Vec::new();
        let mut failed = false;
        let mut in_class = 0usize;
        for (index, source) in sources.iter().enumerate() {
            match source {
                Source::Text { text, .. } => {
                    let (rewritten, map, problem) = rewrite(text, &mut in_class);
                    if let Some((at, problem)) = problem {
                        let range = place(&sources, index, &at);
                        self.analysis
                            .diagnostics
                            .push(problem.diagnostic(file, range));
                        failed = true;
                    }
                    for offset in map {
                        origin.push((index, offset));
                    }
                    pattern.push_str(&rewritten);
                    match pieces.last_mut() {
                        Some(Piece::Text(last)) => last.push_str(&rewritten),
                        _ => pieces.push(Piece::Text(rewritten)),
                    }
                }
                Source::Placeholder(child, name) => {
                    self.analysis.diagnostics.push(
                        Diagnostic::error(
                            "E0687",
                            format!("a pattern has no placeholders: `{{${name}}}` can't be filled in"),
                        )
                        .primary(span(file, trimmed_range(child)), "a placeholder")
                        .note("Nothing is filled in later in a `regex` template: its interpolations put their values in when it runs.")
                        .help(format!("put the value in an interpolation, `{{{name}}}`, or write `\\{{` for a literal `{{`")),
                    );
                    failed = true;
                }
                Source::Interpolation(child) => {
                    let Some(value_node) = read_interpolation_value(child) else {
                        failed = true;
                        continue;
                    };
                    let value = self.infer(&value_node);
                    let at = trimmed_range(child);
                    if in_class > 0 {
                        self.analysis.diagnostics.push(
                            Diagnostic::error("E0686", "a pattern can't have an interpolation inside `[…]`")
                                .primary(span(file, at.clone()), "inside a character class")
                                .note("A text in an interpolation is matched as a whole, but inside `[…]` it could only mean \"any of these characters\", which Skate doesn't support yet.")
                                .help("move the interpolation out of the brackets, or write the characters in them"),
                        );
                        failed = true;
                        continue;
                    }
                    if self.sig.types.involves_error(value.ty) {
                        failed = true;
                        continue;
                    }
                    let marker_at = pattern.len();
                    if let Some(groups) = self.regex_groups(value.ty) {
                        let marker = format!("{MARKER}{}", inserts.len());
                        pattern.push_str(&format!("(?<{marker}>x)"));
                        inserts.push(Insert {
                            marker,
                            groups: self.sig.types.fields(groups).unwrap_or_default(),
                            at: at.clone(),
                        });
                        pieces.push(Piece::Inserted(value));
                    } else if self.sig.types.fits(value.ty, string) {
                        pattern.push_str("(?:x)");
                        pieces.push(Piece::Escaped(value));
                    } else {
                        let shown = self.sig.types.display(value.ty);
                        let count = value_node.kind() == LITERAL
                            && value_node
                                .text()
                                .to_string()
                                .chars()
                                .all(|c| c.is_ascii_digit());
                        let mut diagnostic = Diagnostic::error(
                            "E0685",
                            format!("an interpolation in a pattern holds a `string` or a `Regex`, not `{shown}`"),
                        )
                        .primary(span(file, at.clone()), format!("this is `{shown}`"))
                        .note("A `string` is matched exactly as written, and a `Regex` is inserted as part of the pattern. Any other value has to be written as text first, so the code says how it's written.");
                        diagnostic = if count {
                            diagnostic.suggest(
                                "a quantifier escapes its `{`",
                                [Edit::insert(span(file, at.start..at.start), "\\")],
                                Applicability::Mechanical,
                            )
                        } else {
                            let written = value_node.text().to_string();
                            diagnostic.help(format!(
                                "write it as text, in a text template: ``{{`{{{}}}`}}``",
                                written.trim()
                            ))
                        };
                        self.analysis.diagnostics.push(diagnostic);
                        failed = true;
                        continue;
                    }
                    while origin.len() < pattern.len() {
                        origin.push((index, 0));
                    }
                    let _ = marker_at;
                }
            }
        }
        if failed {
            return self.error_expr(node);
        }
        let place_of = |range: regex_syntax::ast::Span| -> Range<usize> {
            let start = range.start.offset.min(origin.len().saturating_sub(1));
            let end = range
                .end
                .offset
                .max(range.start.offset + 1)
                .min(origin.len());
            let (segment, from) = origin.get(start).copied().unwrap_or((0, 0));
            let to = origin
                .get(end.saturating_sub(1))
                .filter(|(s, _)| *s == segment)
                .map_or(from + 1, |(_, offset)| offset + 1);
            place(&sources, segment, &(from..to.max(from + 1)))
        };
        let ast = match ast::parse::ParserBuilder::new().build().parse(&pattern) {
            Ok(ast) => ast,
            Err(error) => {
                let range = place_of(*error.span());
                self.analysis
                    .diagnostics
                    .push(syntax_error(file, range, error.kind()));
                return self.error_expr(node);
            }
        };
        if let Some((range, flag)) = refused_flag(&ast) {
            let range = place_of(range);
            self.analysis.diagnostics.push(
                Diagnostic::error("E0680", format!("a pattern can't use the `{flag}` flag"))
                    .primary(span(file, range), "not one of Skate's flags")
                    .note("A pattern's flags are `i` (ignore case), `m` (`^` and `$` at line breaks), `s` (`.` matches a line break) and `x` (spaces and `#` comments ignored).")
                    .help("remove it; for a lazy repeat, write `*?` or `+?` where it's wanted"),
            );
            return self.error_expr(node);
        }
        let hir = match regex_syntax::hir::translate::TranslatorBuilder::new()
            .build()
            .translate(&pattern, &ast)
        {
            Ok(hir) => hir,
            Err(error) => {
                let range = place_of(*error.span());
                self.analysis.diagnostics.push(
                    Diagnostic::error(
                        "E0680",
                        format!("this isn't a valid pattern: {}", error.kind()),
                    )
                    .primary(span(file, range), error.kind().to_string())
                    .note("`skate explain E0680` lists what a pattern can hold."),
                );
                return self.error_expr(node);
            }
        };
        // The named groups, and whether each may not take part.
        let mut captures: Vec<(String, bool)> = Vec::new();
        collect_captures(&hir, false, &mut captures);
        // A group names a field, so it's read composed like any name.
        for (name, _) in &mut captures {
            if is_field_name(name) {
                *name = skate_syntax::names::normalized(name).into_owned();
            }
        }
        let mut fields: Vec<Field> = Vec::new();
        let mut taken: Vec<String> = Vec::new();
        for (name, optional) in &captures {
            if let Some(insert) = inserts.iter().find(|s| &s.marker == name) {
                for group in &insert.groups {
                    if taken.contains(&group.name) {
                        self.analysis.diagnostics.push(duplicate_group(
                            file,
                            insert.at.clone(),
                            &group.name,
                        ));
                        return self.error_expr(node);
                    }
                    taken.push(group.name.clone());
                    let ty = if *optional {
                        self.sig.types.nullable(group.ty)
                    } else {
                        group.ty
                    };
                    fields.push(Field {
                        name: group.name.clone(),
                        ty,
                        default: None,
                    });
                }
                continue;
            }
            if !is_field_name(name) || name.starts_with(MARKER) {
                let at = group_name_range(&ast, name).map_or(trimmed_range(node), place_of);
                self.analysis.diagnostics.push(
                    Diagnostic::error("E0684", format!("`{name}` can't name a group"))
                        .primary(span(file, at), "not a field name")
                        .note("A group's name is a field of the match's `groups` record, so it's a Skate name: letters from any script, digits, and `_`, not starting with a digit.")
                        .help("rename the group, for example in camelCase: `(?<firstName>…)`"),
                );
                return self.error_expr(node);
            }
            if taken.contains(name) {
                let at = group_name_range(&ast, name).map_or(trimmed_range(node), place_of);
                self.analysis
                    .diagnostics
                    .push(duplicate_group(file, at, name));
                return self.error_expr(node);
            }
            taken.push(name.clone());
            let ty = if *optional {
                self.sig.types.nullable(string)
            } else {
                string
            };
            fields.push(Field {
                name: name.clone(),
                ty,
                default: None,
            });
        }
        if hir.properties().minimum_len() == Some(0) && inserts.is_empty() {
            let has_text_interpolation = pieces.iter().any(|p| matches!(p, Piece::Escaped(_)));
            if !has_text_interpolation {
                self.analysis.lints.push(
                    Diagnostic::warning("L0010", "this pattern can match empty text")
                        .primary(span(file, trimmed_range(node)), "matches `''`")
                        .note("`matchWhole` and `matches` then accept an empty field, and `split` cuts between every character.")
                        .help("require at least one character, for example `+` instead of `*`"),
                );
            }
        }
        fields.sort_by(|a, b| a.name.cmp(&b.name));
        let record = self.sig.types.intern(TypeKind::Record(fields));
        let (Some(decl), Some(literal), Some(escape), Some(source)) = (
            self.regex_decl(),
            self.regex_function("literal"),
            self.regex_function("escapeText"),
            self.regex_function("source"),
        ) else {
            return self.error_expr(node);
        };
        let span = self.span(file, trimmed_range(node));
        let mut parts: Vec<TemplatePart> = Vec::new();
        for piece in pieces {
            match piece {
                Piece::Text(text) => parts.push(TemplatePart::Text(text)),
                Piece::Escaped(value) => {
                    parts.push(TemplatePart::Text("(?:".to_string()));
                    parts.push(TemplatePart::Value(Expr {
                        kind: ExprKind::Call {
                            callee: escape,
                            args: vec![value],
                        },
                        ty: string,
                        span,
                    }));
                    parts.push(TemplatePart::Text(")".to_string()));
                }
                Piece::Inserted(value) => {
                    parts.push(TemplatePart::Text("(?:".to_string()));
                    parts.push(TemplatePart::Value(Expr {
                        kind: ExprKind::Call {
                            callee: source,
                            args: vec![value],
                        },
                        ty: string,
                        span,
                    }));
                    parts.push(TemplatePart::Text(")".to_string()));
                }
            }
        }
        let text = self.joined_text(node, parts, span);
        let ty = self.sig.types.intern(TypeKind::Named(decl, vec![record]));
        let groups = Expr {
            kind: ExprKind::TypeArg(record),
            ty: record,
            span,
        };
        self.make(
            node,
            ExprKind::Call {
                callee: literal,
                args: vec![text, groups],
            },
            ty,
        )
    }
}

/// A problem the text scan finds before the pattern is parsed.
enum Problem {
    /// `(?P<name>…)`, Python's spelling.
    PythonGroup,
    /// `(?<📅>…)`: a field may be an emoji, a group can't.
    EmojiGroup(String),
}

impl Problem {
    fn diagnostic(&self, file: FileId, range: Range<usize>) -> Diagnostic {
        match self {
            Problem::PythonGroup => Diagnostic::error(
                "E0683",
                "a named group is written `(?<name>…)`, without the `P`",
            )
            .primary(span(file, range.clone()), "Python's spelling")
            .note("A pattern has one way to write each thing; `(?<name>…)` is the form JavaScript, .NET and the regex crate share.")
            .suggest(
                "remove the `P`",
                [Edit::replace(span(file, range.end - 2..range.end - 1), "")],
                Applicability::Mechanical,
            ),
            Problem::EmojiGroup(name) => Diagnostic::error(
                "E0684",
                format!("`{name}` can't name a group: a pattern's groups are named with letters"),
            )
            .primary(span(file, range), "an emoji")
            .note("A group's name is a field of the match's `groups` record. A field may be named with emoji, but the pattern engine takes only letters, digits, and `_` in a group's name.")
            .help("name the group with letters, such as `(?<date>…)`, and read it as `found.groups.date`"),
        }
    }
}

/// A fragment's text rewritten for the engine, where each of its bytes
/// came from in the fragment, and the first problem found there.
type Rewritten = (String, Vec<usize>, Option<(Range<usize>, Problem)>);

/// A fragment's text with `\d` and `\D` written as their ASCII classes.
/// `in_class` carries across interpolations: an interpolation can't sit
/// inside `[…]`.
fn rewrite(text: &str, in_class: &mut usize) -> Rewritten {
    let mut out = String::with_capacity(text.len());
    let mut map: Vec<usize> = Vec::with_capacity(text.len());
    let mut problem = None;
    let push = |out: &mut String, map: &mut Vec<usize>, s: &str, at: usize| {
        out.push_str(s);
        map.extend(std::iter::repeat_n(at, s.len()));
    };
    let mut chars = text.char_indices().peekable();
    // Just after `[` or `[^`, where a `]` is literal.
    let mut class_start = false;
    while let Some((at, c)) = chars.next() {
        let was_class_start = std::mem::replace(&mut class_start, false);
        match c {
            '\\' => {
                let Some(&(_, next)) = chars.peek() else {
                    push(&mut out, &mut map, "\\", at);
                    continue;
                };
                chars.next();
                match (next, *in_class > 0) {
                    ('d', false) => push(&mut out, &mut map, "[0-9]", at),
                    ('d', true) => push(&mut out, &mut map, "0-9", at),
                    ('D', _) => push(&mut out, &mut map, "[^0-9]", at),
                    _ => {
                        push(&mut out, &mut map, "\\", at);
                        let mut buffer = [0; 4];
                        push(&mut out, &mut map, next.encode_utf8(&mut buffer), at + 1);
                    }
                }
            }
            '[' => {
                *in_class += 1;
                class_start = true;
                push(&mut out, &mut map, "[", at);
                if let Some(&(_, '^')) = chars.peek() {
                    let (caret, _) = chars.next().expect("peeked");
                    push(&mut out, &mut map, "^", caret);
                    class_start = true;
                }
            }
            ']' if *in_class > 0 && !was_class_start => {
                *in_class -= 1;
                push(&mut out, &mut map, "]", at);
            }
            '(' if *in_class == 0 && text[at..].starts_with("(?P<") => {
                if problem.is_none() {
                    problem = Some((at..at + 4, Problem::PythonGroup));
                }
                push(&mut out, &mut map, "(", at);
            }
            // A group's name is a field's, so it's composed like any
            // name: `(?<anne\u{301}e>` is the group `année`.
            '(' if *in_class == 0
                && text[at..].starts_with("(?<")
                && !text[at..].starts_with("(?<=")
                && !text[at..].starts_with("(?<!") =>
            {
                let name_at = at + 3;
                let len = text[name_at..].find('>').unwrap_or(0);
                let name = &text[name_at..name_at + len];
                if problem.is_none() && skate_syntax::names::is_emoji_name(name) {
                    let name = skate_syntax::names::normalized(name).into_owned();
                    problem = Some((name_at..name_at + len, Problem::EmojiGroup(name)));
                }
                push(&mut out, &mut map, "(?<", at);
                push(
                    &mut out,
                    &mut map,
                    &skate_syntax::names::normalized(name),
                    name_at,
                );
                for _ in 0..2 + name.chars().count() {
                    chars.next();
                }
            }
            _ => {
                let mut buffer = [0; 4];
                push(&mut out, &mut map, c.encode_utf8(&mut buffer), at);
            }
        }
    }
    (out, map, problem)
}

/// A parse error from the pattern, in Skate's words where it's a common
/// one.
fn syntax_error(file: FileId, range: Range<usize>, kind: &ast::ErrorKind) -> Diagnostic {
    match kind {
        ast::ErrorKind::UnsupportedLookAround => Diagnostic::error(
            "E0681",
            "a pattern can't look ahead or behind",
        )
        .primary(span(file, range), "a lookaround")
        .note("A pattern always runs in time proportional to the length of the text, so no input can make it hang. A pattern that looks ahead or behind without consuming text couldn't promise that.")
        .help("check each requirement with a pattern of its own, for example `` regex`[0-9]`.matchFirst(text) != null `` for \"has a digit\""),
        ast::ErrorKind::UnsupportedBackreference => Diagnostic::error(
            "E0682",
            "a pattern can't refer back to a group",
        )
        .primary(span(file, range), "a backreference")
        .note("A pattern always runs in time proportional to the length of the text. A pattern that matches what a group matched earlier couldn't promise that.")
        .help("match the parts with groups, then compare them in code: `found.groups.first == found.groups.second`"),
        ast::ErrorKind::GroupNameDuplicate { .. } => Diagnostic::error(
            "E0684",
            "two groups in a pattern have the same name",
        )
        .primary(span(file, range), "named again here")
        .note("A group's name is a field of the match's `groups` record, so each names one group.")
        .help("rename one of them"),
        ast::ErrorKind::GroupNameInvalid | ast::ErrorKind::GroupNameEmpty => Diagnostic::error(
            "E0684",
            "this can't name a group",
        )
        .primary(span(file, range), "not a field name")
        .note("A group's name is a field of the match's `groups` record, so it's a Skate name: letters, digits, and `_`, not starting with a digit.")
        .help("rename the group, for example in camelCase: `(?<firstName>…)`"),
        other => Diagnostic::error("E0680", format!("this isn't a valid pattern: {other}"))
            .primary(span(file, range), other.to_string())
            .note("`skate explain E0680` lists what a pattern can hold."),
    }
}

fn duplicate_group(file: FileId, at: Range<usize>, name: &str) -> Diagnostic {
    Diagnostic::error("E0684", format!("two groups in a pattern are named `{name}`"))
        .primary(span(file, at), "named again here")
        .note("A group's name is a field of the match's `groups` record, so each name belongs to one group, including the groups of patterns in interpolations.")
        .help("rename one of them")
}

/// A flag Skate's patterns don't have (`U`, `R`, `u`), and where.
fn refused_flag(ast: &Ast) -> Option<(ast::Span, char)> {
    struct Finder(Option<(ast::Span, char)>);
    impl ast::Visitor for Finder {
        type Output = Option<(ast::Span, char)>;
        type Err = ();
        fn finish(self) -> Result<Self::Output, ()> {
            Ok(self.0)
        }
        fn visit_pre(&mut self, ast: &Ast) -> Result<(), ()> {
            let flags = match ast {
                Ast::Flags(set) => Some(&set.flags),
                Ast::Group(group) => match &group.kind {
                    ast::GroupKind::NonCapturing(flags) => Some(flags),
                    _ => None,
                },
                _ => None,
            };
            for item in flags.map(|f| f.items.as_slice()).unwrap_or_default() {
                let refused = match item.kind {
                    ast::FlagsItemKind::Flag(ast::Flag::SwapGreed) => Some('U'),
                    ast::FlagsItemKind::Flag(ast::Flag::CRLF) => Some('R'),
                    ast::FlagsItemKind::Flag(ast::Flag::Unicode) => Some('u'),
                    _ => None,
                };
                if let (Some(flag), None) = (refused, &self.0) {
                    self.0 = Some((item.span, flag));
                }
            }
            Ok(())
        }
    }
    ast::visit(ast, Finder(None)).ok().flatten()
}

/// Where the group named `name` is named, in the pattern.
fn group_name_range(ast: &Ast, name: &str) -> Option<ast::Span> {
    struct Finder<'a>(&'a str, Option<ast::Span>);
    impl ast::Visitor for Finder<'_> {
        type Output = Option<ast::Span>;
        type Err = ();
        fn finish(self) -> Result<Self::Output, ()> {
            Ok(self.1)
        }
        fn visit_pre(&mut self, ast: &Ast) -> Result<(), ()> {
            if let Ast::Group(group) = ast
                && let ast::GroupKind::CaptureName { name, .. } = &group.kind
                && name.name == self.0
                && self.1.is_none()
            {
                self.1 = Some(name.span);
            }
            Ok(())
        }
    }
    ast::visit(ast, Finder(name, None)).ok().flatten()
}

/// The named groups, in order, with whether each may not take part: one
/// under a repeat that may run zero times, or in one branch of an
/// alternation.
fn collect_captures(hir: &Hir, optional: bool, out: &mut Vec<(String, bool)>) {
    match hir.kind() {
        HirKind::Capture(capture) => {
            if let Some(name) = &capture.name {
                out.push((name.to_string(), optional));
            }
            collect_captures(&capture.sub, optional, out);
        }
        HirKind::Repetition(repetition) => {
            collect_captures(&repetition.sub, optional || repetition.min == 0, out);
        }
        HirKind::Concat(all) => {
            for sub in all {
                collect_captures(sub, optional, out);
            }
        }
        HirKind::Alternation(branches) => {
            for sub in branches {
                collect_captures(sub, true, out);
            }
        }
        _ => {}
    }
}

fn span(file: FileId, range: Range<usize>) -> skate_diagnostics::Span {
    skate_diagnostics::Span {
        file,
        start: range.start,
        end: range.end,
    }
}

/// Whether `name` is a Skate name a record field can have.
fn is_field_name(name: &str) -> bool {
    skate_syntax::names::is_name(name)
}
