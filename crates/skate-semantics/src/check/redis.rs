//! Redis commands: `` redis`SET page:{path} {body} EX 300` ``.
//!
//! A command is split into words here, at whitespace: Redis's own
//! words, the first the command's name. An interpolation on its own is one
//! argument whatever it holds (an array one per item, a `RedisCommand`
//! inserted as code); an interpolation inside a word joins its text, so it
//! takes text or a whole number. Quotes make one argument of literal text
//! with spaces, and hold no interpolation. The name must be written out, so
//! a command that would change the connection is refused here, with what to
//! write instead.
//!
//! The command is built when the expression runs, by `@skate.redis`'s
//! natives: `words` for the words written in the template (interpolations joined
//! into them already), `argument` for an interpolation's value, given its
//! type so a number is written by its own width, and `joined` to put the
//! parts together.

use super::templates::{Source, place, read_interpolation_value, sources};
use super::*;
use crate::types::Lit;
use skate_diagnostics::{Applicability, Diagnostic, Edit};

/// One piece of a word: text as written, or an interpolation.
enum Bit {
    Text(String),
    Interpolation(SyntaxNode),
}

/// A word of a command, and where it is in the source.
struct Word {
    bits: Vec<Bit>,
    /// The quote it's written in, for a quoted word.
    quote: Option<char>,
    /// Whether its closing quote has been read.
    closed: bool,
    /// An interpolation read inside its quotes.
    interpolation_inside: bool,
    /// Where something follows its closing quote, with no space.
    after_quote: Option<Range<usize>>,
    /// Where a quote is inside it, not starting it.
    quote_inside: Option<Range<usize>>,
    start: usize,
    end: usize,
}

impl Word {
    fn new(start: usize, quote: Option<char>) -> Word {
        Word {
            bits: Vec::new(),
            quote,
            closed: false,
            interpolation_inside: false,
            after_quote: None,
            quote_inside: None,
            start,
            end: start,
        }
    }

    fn push_text(&mut self, c: char) {
        match self.bits.last_mut() {
            Some(Bit::Text(text)) => text.push(c),
            _ => self.bits.push(Bit::Text(c.to_string())),
        }
    }

    /// The word's text, when no interpolation is in it.
    fn literal(&self) -> Option<String> {
        match self.bits.as_slice() {
            [] => Some(String::new()),
            [Bit::Text(text)] => Some(text.clone()),
            _ => None,
        }
    }

    /// The interpolation that is the whole word, if it is one.
    fn find_lone_interpolation(&self) -> Option<&SyntaxNode> {
        match (self.quote, self.bits.as_slice()) {
            (None, [Bit::Interpolation(interpolation)]) => Some(interpolation),
            _ => None,
        }
    }
}

/// What an interpolation's type is to a command.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    Text,
    Whole,
    /// `float` or `decimal`.
    Fraction,
    Bytes,
    Secret,
    /// An array of values a command can send.
    Array,
    Command,
    Refused(Refusal),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Refusal {
    Boolean,
    Null,
    Duration,
    Timestamp,
    Record,
    Map,
    Other,
}

/// Commands `call` can't send, because each changes what the connection
/// is, and the connection goes back to a pool other requests share: the
/// name, and what to say about it.
fn connection_command(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "SUBSCRIBE" | "PSUBSCRIBE" | "SSUBSCRIBE" | "UNSUBSCRIBE" | "PUNSUBSCRIBE"
        | "SUNSUBSCRIBE" => (
            "it turns the connection into one that only receives messages",
            "subscribe with `Channel.subscribe` from `@skate.channel` instead: `try Channel.configure(cache, 'news')` describes the channel, and its `subscribe(context, onMessage, onMissed)` runs `onMessage` for each message, as a run of its own",
        ),
        "MONITOR" => (
            "it turns the connection into one that only receives the server's log of commands",
            "watch the server's commands from `redis-cli MONITOR` instead",
        ),
        "SYNC" | "PSYNC" => (
            "it turns the connection into a replica's, receiving the server's data",
            "replication is set up on the servers, not sent from a program",
        ),
        "MULTI" | "EXEC" | "DISCARD" => (
            "a transaction spans several commands, and a connection that's left inside one would run the next request's commands in it",
            "send the commands together with `cache.sendPipeline(…, atomic = true)`, which wraps them in `MULTI` and `EXEC` itself, or run them as one script with `EVAL`",
        ),
        "WATCH" => (
            "it marks keys on the connection until a transaction ends, and the connection goes on to other requests",
            "watching keys isn't built yet; a script run with `EVAL` reads and writes as one step",
        ),
        "SELECT" => (
            "it changes the database for every later command on the connection, other requests' included",
            "put the database number in the URL: `Redis.configure('redis://cache.internal/2')`",
        ),
        "AUTH" | "HELLO" => (
            "the password and the protocol are set when the connection opens, from what `Redis.configure` was given",
            "give the password to `Redis.configure`: `Redis.configure(url, password = settings.redisPassword)`",
        ),
        "RESET" | "QUIT" => (
            "the connection belongs to the request, and goes back when the request ends",
            "leave it out: nothing needs to end the connection",
        ),
        _ => return None,
    })
}

/// `CLIENT`'s subcommands that `call` can't send.
fn client_subcommand(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "REPLY" => (
            "the server would stop replying, or skip replies, and every later reply would be read as the answer to another command",
            "leave it out: every command's reply is read",
        ),
        "TRACKING" | "CACHING" => (
            "it turns on client-side caching, which sends messages the connection doesn't expect",
            "client-side caching isn't built yet; leave it out",
        ),
        _ => return None,
    })
}

impl Checker<'_> {
    /// Whether a template's label is `@skate.redis`'s `redis`.
    pub(super) fn is_redis_label(&self, label: &SyntaxNode) -> bool {
        let file = self.file();
        match self.analysis.resolution(file, name_range(label).start) {
            Some(Resolution::Def(def)) => {
                let def = self.analysis.def(*def);
                def.name == "redis" && self.program.info(def.file).module == "@skate.redis"
            }
            _ => false,
        }
    }

    /// The declaration of `@skate.redis`'s `RedisCommand`.
    fn redis_command_decl(&self) -> Option<crate::types::TypeDeclId> {
        self.sig
            .types
            .decls()
            .find(|(_, d)| {
                d.name == "RedisCommand" && self.program.info(d.file).module == "@skate.redis"
            })
            .map(|(id, _)| id)
    }

    /// One of `@skate.redis`'s own functions, by name.
    pub(super) fn redis_function(&self, name: &str) -> Option<crate::ir::FunctionId> {
        let (def, _) = self.analysis.defs_named(name).find(|(_, d)| {
            self.program.info(d.file).module == "@skate.redis"
                && matches!(d.kind, DefKind::Function | DefKind::SelfFunction { .. })
        })?;
        self.functions.get(&def).copied()
    }

    /// What a value of type `ty` is to a command.
    fn held(&mut self, ty: TypeId) -> Held {
        let string = self.sig.types.string;
        if self.sig.types.fits(ty, string) {
            return Held::Text;
        }
        let members = self.sig.types.members(ty);
        let null = self.sig.types.null;
        if members.len() > 1 {
            if members.contains(&null) {
                return Held::Refused(Refusal::Null);
            }
            let whole = members.iter().all(|&m| {
                matches!(
                    self.sig.types.kind(m),
                    TypeKind::Int(_) | TypeKind::Literal(Lit::Int { .. })
                )
            });
            if whole {
                return Held::Whole;
            }
            let boolean = members.iter().all(|&m| {
                matches!(
                    self.sig.types.kind(m),
                    TypeKind::Bool | TypeKind::Literal(Lit::Bool(_))
                )
            });
            return Held::Refused(if boolean {
                Refusal::Boolean
            } else {
                Refusal::Other
            });
        }
        let types = &self.sig.types;
        match types.kind(ty).clone() {
            TypeKind::Int(_) | TypeKind::Literal(Lit::Int { .. }) => Held::Whole,
            TypeKind::Float(_) | TypeKind::Decimal => Held::Fraction,
            TypeKind::Bytes => Held::Bytes,
            TypeKind::Bool | TypeKind::Literal(Lit::Bool(_)) => Held::Refused(Refusal::Boolean),
            TypeKind::Null => Held::Refused(Refusal::Null),
            TypeKind::Record(_) => Held::Refused(Refusal::Record),
            TypeKind::Map(..) => Held::Refused(Refusal::Map),
            TypeKind::Named(decl, args) => {
                if Some(decl) == types.secret_decl {
                    let inner = args.first().copied().unwrap_or(types.error);
                    return match self.held(inner) {
                        Held::Text | Held::Whole | Held::Fraction | Held::Bytes => Held::Secret,
                        _ => Held::Refused(Refusal::Other),
                    };
                }
                if Some(decl) == types.duration_decl {
                    return Held::Refused(Refusal::Duration);
                }
                if Some(decl) == types.timestamp_decl {
                    return Held::Refused(Refusal::Timestamp);
                }
                if Some(decl) == self.redis_command_decl() {
                    return Held::Command;
                }
                if self.sig.types.fields(ty).is_some() {
                    return Held::Refused(Refusal::Record);
                }
                Held::Refused(Refusal::Other)
            }
            TypeKind::Array(item) => match self.held(item) {
                Held::Text | Held::Whole | Held::Fraction | Held::Bytes | Held::Secret => {
                    Held::Array
                }
                _ => Held::Refused(Refusal::Other),
            },
            _ => Held::Refused(Refusal::Other),
        }
    }

    pub(super) fn redis_template(&mut self, node: &SyntaxNode) -> Expr {
        let file = self.file();
        let sources = sources(node);
        let base = usize::from(node.text_range().start());
        let written = node.text().to_string();
        let source_of =
            |range: Range<usize>| written[range.start - base..range.end - base].to_string();
        let mut words: Vec<Word> = Vec::new();
        let mut current: Option<Word> = None;
        let mut failed = false;
        let mut problems: Vec<Diagnostic> = Vec::new();
        let finish = |word: Word, words: &mut Vec<Word>, problems: &mut Vec<Diagnostic>| -> bool {
            if word.quote.is_some() && !word.closed {
                let quote = word.quote.unwrap_or('"');
                problems.push(
                    Diagnostic::error("E0695", format!("this `{quote}` is never closed"))
                        .primary(span(file, word.start..word.start + 1), "opens an argument")
                        .note("Quotes make the text between them one argument, so each opening quote needs a closing one.")
                        .suggest(
                            "close it where the argument ends: here, at the end of the command",
                            [Edit::insert(span(file, word.end..word.end), quote.to_string())],
                            Applicability::NeedsReview,
                        ),
                );
                return false;
            }
            if word.interpolation_inside {
                problems.push(report_interpolation_in_quotes(file, &word, &source_of));
                return false;
            }
            if let Some(at) = word.after_quote.clone() {
                problems.push(after_quote(file, at));
                return false;
            }
            if let Some(at) = word.quote_inside.clone() {
                problems.push(quote_in_word(file, &word, at, &source_of));
                return false;
            }
            words.push(word);
            true
        };
        for (index, source) in sources.iter().enumerate() {
            match source {
                Source::Text { text, .. } => {
                    for (offset, c) in text.char_indices() {
                        let at = place(&sources, index, &(offset..offset + c.len_utf8()));
                        let quoting = current
                            .as_ref()
                            .is_some_and(|word| word.quote.is_some() && !word.closed);
                        if quoting {
                            let word = current.as_mut().expect("a quoted word");
                            word.end = at.end;
                            if Some(c) == word.quote {
                                word.closed = true;
                            } else {
                                word.push_text(c);
                            }
                            continue;
                        }
                        if c.is_whitespace() {
                            if let Some(word) = current.take() {
                                failed |= !finish(word, &mut words, &mut problems);
                            }
                            continue;
                        }
                        let quote = c == '"' || c == '\'';
                        let Some(word) = current.as_mut() else {
                            let mut word = Word::new(at.start, quote.then_some(c));
                            if !quote {
                                word.push_text(c);
                            }
                            word.end = at.end;
                            current = Some(word);
                            continue;
                        };
                        if word.closed {
                            word.after_quote.get_or_insert(at.clone());
                        } else if quote {
                            word.quote_inside.get_or_insert(at.clone());
                        }
                        word.push_text(c);
                        word.end = at.end;
                    }
                }
                Source::Interpolation(child) => {
                    let at = trimmed_range(child);
                    let Some(word) = current.as_mut() else {
                        let mut word = Word::new(at.start, None);
                        word.bits.push(Bit::Interpolation(child.clone()));
                        word.end = at.end;
                        current = Some(word);
                        continue;
                    };
                    if word.quote.is_some() && !word.closed {
                        word.interpolation_inside = true;
                    } else if word.closed {
                        word.after_quote.get_or_insert(at.clone());
                        word.end = at.end;
                    } else {
                        word.end = at.end;
                    }
                    word.bits.push(Bit::Interpolation(child.clone()));
                }
                Source::Placeholder(child, name) => {
                    problems.push(
                        Diagnostic::error(
                            "E0699",
                            format!("a command has no placeholders: `{{${name}}}` can't be filled in"),
                        )
                        .primary(span(file, trimmed_range(child)), "a placeholder")
                        .note("Nothing is filled in later in a `redis` template: its interpolations put their values in when it runs.")
                        .suggest(
                            format!("put the value in an interpolation, `{{{name}}}`"),
                            [Edit::replace(span(file, trimmed_range(child)), format!("{{{name}}}"))],
                            Applicability::NeedsReview,
                        ),
                    );
                    failed = true;
                }
            }
        }
        if let Some(word) = current.take() {
            failed |= !finish(word, &mut words, &mut problems);
        }
        // Every interpolation is checked, whatever else is wrong, for
        // what's wrong inside it.
        let mut values: Vec<(SyntaxNode, Expr)> = Vec::new();
        for word in &words {
            for bit in &word.bits {
                if let Bit::Interpolation(interpolation) = bit {
                    match read_interpolation_value(interpolation) {
                        Some(value_node) => {
                            let value = self.infer(&value_node);
                            values.push((interpolation.clone(), value));
                        }
                        None => failed = true,
                    }
                }
            }
        }
        self.analysis.diagnostics.extend(problems);
        if failed {
            return self.error_expr(node);
        }
        let value_of = |interpolation: &SyntaxNode| -> Expr {
            values
                .iter()
                .find(|(h, _)| h == interpolation)
                .map(|(_, v)| v.clone())
                .expect("every interpolation was checked")
        };
        // The name, written out.
        let Some(first) = words.first() else {
            self.analysis.diagnostics.push(
                Diagnostic::error("E0697", "a command needs its name")
                    .primary(span(file, trimmed_range(node)), "an empty command")
                    .note("A command starts with its name, as in Redis's documentation.")
                    .help("write the command, such as `` redis`PING` ``"),
            );
            return self.error_expr(node);
        };
        let Some(name) = first.literal() else {
            self.analysis.diagnostics.push(name_not_written(
                file,
                first.start..first.end,
                "the command's name",
            ));
            return self.error_expr(node);
        };
        let upper = name.to_ascii_uppercase();
        if let Some((why, what)) = connection_command(&upper) {
            self.analysis.diagnostics.push(connection_changed(
                file,
                first.start..first.end,
                &name,
                why,
                what,
            ));
            return self.error_expr(node);
        }
        if upper == "CLIENT"
            && let Some(second) = words.get(1)
        {
            let Some(sub) = second.literal() else {
                self.analysis.diagnostics.push(name_not_written(
                    file,
                    second.start..second.end,
                    "`CLIENT`'s subcommand",
                ));
                return self.error_expr(node);
            };
            if let Some((why, what)) = client_subcommand(&sub.to_ascii_uppercase()) {
                self.analysis.diagnostics.push(connection_changed(
                    file,
                    first.start..second.end,
                    &format!("{name} {sub}"),
                    why,
                    what,
                ));
                return self.error_expr(node);
            }
        }
        // Each interpolation's type, for its place.
        let mut ok = true;
        for (index, word) in words.iter().enumerate() {
            let before = index
                .checked_sub(1)
                .and_then(|i| words[i].literal())
                .map(|w| w.to_ascii_uppercase());
            if let Some(interpolation) = word.find_lone_interpolation() {
                let value = value_of(interpolation);
                if self.sig.types.involves_error(value.ty) {
                    ok = false;
                    continue;
                }
                if let Held::Refused(refusal) = self.held(value.ty) {
                    let diagnostic = self.report_refused_interpolation(
                        interpolation,
                        &value,
                        refusal,
                        before.as_deref(),
                    );
                    self.analysis.diagnostics.push(diagnostic);
                    ok = false;
                }
                continue;
            }
            for bit in &word.bits {
                let Bit::Interpolation(interpolation) = bit else {
                    continue;
                };
                let value = value_of(interpolation);
                if self.sig.types.involves_error(value.ty) {
                    ok = false;
                    continue;
                }
                let held = self.held(value.ty);
                if !matches!(held, Held::Text | Held::Whole) {
                    let diagnostic = self.refused_in_word(interpolation, &value, held);
                    self.analysis.diagnostics.push(diagnostic);
                    ok = false;
                }
            }
        }
        if !ok {
            return self.error_expr(node);
        }
        let (Some(decl), Some(words_fn), Some(argument), Some(command)) = (
            self.redis_command_decl(),
            self.redis_function("words"),
            self.redis_function("argument"),
            self.redis_function("joined"),
        ) else {
            return self.error_expr(node);
        };
        let ty = self.sig.types.intern(TypeKind::Named(decl, Vec::new()));
        let string = self.sig.types.string;
        let span = self.span(file, trimmed_range(node));
        let mut parts: Vec<Expr> = Vec::new();
        // Words written in the template, gathered until an interpolation
        // stands on its own: their values and how they show.
        let mut run: Vec<Expr> = Vec::new();
        let mut shown: Vec<String> = Vec::new();
        let flush = |run: &mut Vec<Expr>,
                     shown: &mut Vec<String>,
                     parts: &mut Vec<Expr>,
                     this: &mut Self| {
            if run.is_empty() {
                return;
            }
            let texts = std::mem::take(run);
            let array = this.sig.types.intern(TypeKind::Array(string));
            parts.push(Expr {
                kind: ExprKind::Call {
                    callee: words_fn,
                    args: vec![
                        Expr {
                            kind: ExprKind::MakeArray(texts),
                            ty: array,
                            span,
                        },
                        this.string_const(std::mem::take(shown).join(" "), span),
                    ],
                },
                ty,
                span,
            });
        };
        for word in &words {
            if let Some(interpolation) = word.find_lone_interpolation() {
                flush(&mut run, &mut shown, &mut parts, self);
                let value = value_of(interpolation);
                if self.held(value.ty) == Held::Command {
                    parts.push(value);
                    continue;
                }
                let value_ty = value.ty;
                parts.push(Expr {
                    kind: ExprKind::Call {
                        callee: argument,
                        args: vec![
                            value,
                            Expr {
                                kind: ExprKind::TypeArg(value_ty),
                                ty: value_ty,
                                span,
                            },
                        ],
                    },
                    ty,
                    span,
                });
                continue;
            }
            let mut text: Option<Expr> = None;
            let mut show = String::new();
            if let Some(quote) = word.quote {
                show.push(quote);
            }
            for bit in &word.bits {
                let piece = match bit {
                    Bit::Text(t) => {
                        show.push_str(t);
                        self.string_const(t.clone(), span)
                    }
                    Bit::Interpolation(interpolation) => {
                        show.push('?');
                        let value = value_of(interpolation);
                        if self.held(value.ty) == Held::Whole {
                            Expr {
                                kind: ExprKind::PrimOp(PrimOp::ToText, vec![value]),
                                ty: string,
                                span,
                            }
                        } else {
                            value
                        }
                    }
                };
                text = Some(match text {
                    None => piece,
                    Some(left) => Expr {
                        kind: ExprKind::PrimOp(PrimOp::Add, vec![left, piece]),
                        ty: string,
                        span,
                    },
                });
            }
            if let Some(quote) = word.quote {
                show.push(quote);
            }
            run.push(text.unwrap_or_else(|| self.string_const(String::new(), span)));
            shown.push(show);
        }
        flush(&mut run, &mut shown, &mut parts, self);
        let built = if parts.len() == 1 {
            parts.pop().expect("one part").kind
        } else {
            let array = self.sig.types.intern(TypeKind::Array(ty));
            ExprKind::Call {
                callee: command,
                args: vec![Expr {
                    kind: ExprKind::MakeArray(parts),
                    ty: array,
                    span,
                }],
            }
        };
        self.make(node, built, ty)
    }

    /// E0698: an interpolation on its own holding a type Redis has no form
    /// for.
    fn report_refused_interpolation(
        &mut self,
        interpolation: &SyntaxNode,
        value: &Expr,
        refusal: Refusal,
        before: Option<&str>,
    ) -> Diagnostic {
        let file = self.file();
        let at = trimmed_range(interpolation);
        let written = read_interpolation_value(interpolation)
            .map_or_else(String::new, |v| v.text().to_string().trim().to_string());
        let shown = self.sig.types.display(value.ty);
        let headline =
            |what: &str| format!("a command has no form for {what}: `{written}` is `{shown}`");
        let label = format!("this is `{shown}`");
        match refusal {
            Refusal::Boolean => Diagnostic::error("E0698", headline("a `boolean`"))
                .primary(span(file, at.clone()), label)
                .note("A command's arguments are text, numbers, and bytes. Redis says yes or no with `1` and `0`, or with a word such as `NX`. The command's page in Redis's documentation says which one it takes.")
                .suggest(
                    "send `1` or `0`",
                    [Edit::replace(span(file, at), format!("{{({written}) ? 1 : 0}}"))],
                    Applicability::NeedsReview,
                ),
            Refusal::Null => {
                let null = self.sig.types.null;
                let rest: Vec<TypeId> = self
                    .sig
                    .types
                    .members(value.ty)
                    .into_iter()
                    .filter(|&m| m != null)
                    .collect();
                let rest = self.sig.types.union(rest);
                let diagnostic = Diagnostic::error("E0698", headline("`null`"))
                    .primary(span(file, at.clone()), label)
                    .note("Every argument is sent, and Redis has no way to write a missing one. So when there's nothing to send, the command is written without this argument.");
                let instead = match self.held(rest) {
                    Held::Text => Some("''"),
                    Held::Whole => Some("0"),
                    _ => None,
                };
                match instead {
                    Some(instead) => diagnostic.suggest(
                        format!("send `{instead}` when it's `null`, or write the command without it then"),
                        [Edit::replace(span(file, at), format!("{{{written} ?? {instead}}}"))],
                        Applicability::NeedsReview,
                    ),
                    None => diagnostic.help("write the command without this argument when it's `null`, and with it otherwise"),
                }
            }
            Refusal::Duration | Refusal::Timestamp => {
                let duration = refusal == Refusal::Duration;
                let (unit, method) = match (duration, before) {
                    (true, Some("EX")) | (false, Some("EXAT")) => (Some("seconds"), "toSeconds"),
                    (true, Some("PX")) | (false, Some("PXAT")) => (Some("milliseconds"), "toMilliseconds"),
                    _ => (None, "toSeconds"),
                };
                let what = if duration { "a `Duration`" } else { "a `Timestamp`" };
                let diagnostic = Diagnostic::error("E0698", headline(what))
                    .primary(span(file, at.clone()), label)
                    .note(if duration {
                        "Redis reads a time as a number, and the word before it says the unit: `EX` takes seconds, `PX` milliseconds."
                    } else {
                        "Redis reads an instant as a number since 1970, and the word before it says the unit: `EXAT` takes seconds, `PXAT` milliseconds."
                    });
                match unit {
                    Some(unit) => diagnostic.suggest(
                        format!("send it in {unit}, as `{}` asks", before.unwrap_or_default()),
                        [Edit::replace(span(file, at), format!("{{{written}.{method}()}}"))],
                        Applicability::Mechanical,
                    ),
                    None => diagnostic.help(if duration {
                        format!("write it in the unit the command asks for: `{{{written}.toSeconds()}}` after `EX`, `{{{written}.toMilliseconds()}}` after `PX`")
                    } else {
                        format!("write it in the unit the command asks for: `{{{written}.toSeconds()}}` after `EXAT`, `{{{written}.toMilliseconds()}}` after `PXAT`")
                    }),
                }
            }
            Refusal::Record => {
                let diagnostic = Diagnostic::error("E0698", headline("a record"))
                    .primary(span(file, at.clone()), label)
                    .note("A command's arguments are text, numbers, and bytes, so a record is sent field by field, each after its name, as `HSET` takes them.");
                let fields = self.sig.types.fields(value.ty).unwrap_or_default();
                let simple = !fields.is_empty()
                    && written.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
                    && fields.iter().all(|f| matches!(self.held(f.ty), Held::Text | Held::Whole | Held::Fraction | Held::Bytes));
                if simple {
                    let each: Vec<String> = fields
                        .iter()
                        .map(|f| format!("{} {{{written}.{}}}", f.name, f.name))
                        .collect();
                    diagnostic.suggest(
                        "send each field after its name",
                        [Edit::replace(span(file, at), each.join(" "))],
                        Applicability::NeedsReview,
                    )
                } else {
                    diagnostic.help(format!("send each field after its name: `name {{{written}.name}}`"))
                }
            }
            Refusal::Map => Diagnostic::error("E0698", headline("a `Map`"))
                .primary(span(file, at), label)
                .note("A command's arguments are text, numbers, and bytes, so a map is sent entry by entry, each key before its value, as `HSET` takes them.")
                .help(format!("send each entry you mean as a key and its value, as `` redis`HSET counts {{key}} {{value}}` `` sends one, with `{written}`'s key and value in those interpolations")),
            Refusal::Other => Diagnostic::error("E0698", format!("a command has no form for `{shown}`"))
                .primary(span(file, at), label)
                .note("An interpolation in a command holds text, a number, `bytes`, a `Secret` of one of those, an array of them (one argument for each item), or a `RedisCommand`, whose words are inserted as code.")
                .help(format!("turn `{written}` into one of those first, or send its parts in interpolations of their own")),
        }
    }

    /// E0698: an interpolation joined into a word holding something other
    /// than text or a whole number.
    fn refused_in_word(
        &mut self,
        interpolation: &SyntaxNode,
        value: &Expr,
        held: Held,
    ) -> Diagnostic {
        let file = self.file();
        let at = trimmed_range(interpolation);
        let written = read_interpolation_value(interpolation)
            .map_or_else(String::new, |v| v.text().to_string().trim().to_string());
        let shown = self.sig.types.display(value.ty);
        let diagnostic = Diagnostic::error(
            "E0698",
            format!("an interpolation inside a word joins text or a whole number, not `{shown}`"),
        )
        .primary(span(file, at.clone()), format!("this is `{shown}`, inside a word"))
        .note("An interpolation inside a word, as in `page:{id}`, becomes part of that word's text. On its own, with a space before and after it, an interpolation is a whole argument.");
        match held {
            Held::Fraction => diagnostic.suggest(
                "write it as text, in a text template",
                [Edit::replace(span(file, at), format!("{{`{{{written}}}`}}"))],
                Applicability::NeedsReview,
            ),
            Held::Secret => diagnostic.help(format!(
                "send it as an argument of its own, `{{{written}}}`, with a space before it: a `Secret` is never joined into text"
            )),
            Held::Bytes | Held::Array | Held::Command => diagnostic.help(format!(
                "send it as an argument of its own, `{{{written}}}`, with a space before it"
            )),
            _ => diagnostic.help(format!(
                "join text or a whole number made from `{written}`, or send it as an argument of its own"
            )),
        }
    }

    /// Named commands for `sendPipeline`, written in the call: `{ count:
    /// redis`INCR …`, remaining: redis`PTTL …` }`. Each value is checked as
    /// a `RedisCommand`, and the record becomes the commands in the order
    /// they're written, with their names beside them, since a record value
    /// keeps its fields by name and that order would be lost. A spread
    /// doesn't show the order of its fields in the call, so it is E0762.
    pub(super) fn named_commands(
        &mut self,
        literal: &SyntaxNode,
        replies: Option<TypeId>,
    ) -> (Expr, NamedCommands) {
        let file = self.file();
        let command_ty = match self.redis_command_decl() {
            Some(decl) => self.sig.types.intern(TypeKind::Named(decl, Vec::new())),
            None => self.sig.types.error,
        };
        let mut commands = Vec::new();
        let mut named = NamedCommands {
            literal: trimmed_range(literal),
            names: Vec::new(),
        };
        for field in literal.children() {
            let spread = match field.kind() {
                SPREAD_EXPR => Some(field.clone()),
                OBJECT_FIELD => field.children().find(|c| c.kind() == SPREAD_EXPR),
                _ => None,
            };
            if let Some(spread) = spread {
                let written = self.written_commands(replies);
                self.analysis.diagnostics.push(named_commands_elsewhere(
                    file,
                    trimmed_range(&spread),
                    None,
                    true,
                    &written,
                ));
                named.names.clear();
                return (self.error_expr(literal), named);
            }
            if field.kind() != OBJECT_FIELD {
                continue;
            }
            let Some((name, key_range)) = object_key(&field) else {
                continue;
            };
            let shorthand = !field.children_with_tokens().any(|e| e.kind() == COLON);
            let value = if shorthand {
                match field.children().find(|c| c.kind() == NAME_REF) {
                    Some(key) => {
                        let value = self.name(&key, Some(command_ty));
                        self.coerce(value, command_ty, &key)
                    }
                    None => self.error_expr(&field),
                }
            } else {
                match field.children().filter(|c| is_expr(c.kind())).last() {
                    Some(value) => self.check(&value, command_ty),
                    None => self.error_expr(&field),
                }
            };
            if let Some((_, first)) = named.names.iter().find(|(n, _)| *n == name) {
                let first = first.clone();
                self.analysis.diagnostics.push(errors::duplicate_argument(
                    file,
                    key_range.clone(),
                    &name,
                    first,
                ));
            }
            named.names.push((name, key_range));
            commands.push(value);
        }
        let array = self.sig.types.intern(TypeKind::Array(command_ty));
        let value = self.make(literal, ExprKind::MakeArray(commands), array);
        (value, named)
    }

    /// The commands of `sendPipeline` given as a value that is a record:
    /// E0762, since a stored record has forgotten the order its fields
    /// were written in.
    pub(super) fn named_commands_stored(
        &mut self,
        value: &SyntaxNode,
        ty: TypeId,
        replies: Option<TypeId>,
    ) -> bool {
        let record = match self.sig.types.kind(ty).clone() {
            TypeKind::Record(_) => true,
            TypeKind::Named(decl, _) => {
                let decl = self.sig.types.decl(decl);
                !decl.native && decl.opaque.is_none() && decl.name != "RedisCommand"
            }
            _ => false,
        };
        if !record {
            return false;
        }
        let file = self.file();
        let made = (value.kind() == NAME_REF)
            .then(|| self.analysis.resolution(file, name_range(value).start))
            .flatten()
            .and_then(|resolution| match resolution {
                crate::Resolution::Local { file: at, range } if *at == file => Some(range.clone()),
                _ => None,
            });
        let written = self.written_commands(replies);
        self.analysis.diagnostics.push(named_commands_elsewhere(
            file,
            trimmed_range(value),
            made,
            false,
            &written,
        ));
        true
    }

    /// How the reader's own call would look with its commands written
    /// in it: `sendPipeline(Window, { count: …, remaining: … })`, from
    /// the record its replies are read as.
    fn written_commands(&mut self, replies: Option<TypeId>) -> String {
        let Some(replies) = replies.filter(|&r| !self.sig.types.involves_error(r)) else {
            return "sendPipeline(Type, { name: command, … })".to_string();
        };
        let shown = self.sig.types.display(replies);
        match self.sig.types.fields(replies) {
            Some(fields) if !fields.is_empty() => {
                let named: Vec<String> = fields.iter().map(|f| format!("{}: …", f.name)).collect();
                format!("sendPipeline({shown}, {{ {} }})", named.join(", "))
            }
            _ => format!("sendPipeline({shown}, {{ name: command, … }})"),
        }
    }

    /// The shape of `sendPipeline`'s commands against the type its
    /// replies are read as: named commands fill a record's fields by
    /// name, and an array of commands fills an array (E0761 otherwise).
    /// A record and its named commands have to agree on the names
    /// (E0721).
    pub(super) fn check_pipeline_call(
        &mut self,
        slots: &[Option<SyntaxNode>],
        replies: Option<TypeId>,
        named: Option<&NamedCommands>,
    ) {
        let (Some(Some(type_arg)), Some(Some(commands)), Some(replies)) =
            (slots.get(1), slots.get(2), replies)
        else {
            return;
        };
        if self.sig.types.involves_error(replies) {
            return;
        }
        let file = self.file();
        let shown = self.sig.types.display(replies);
        let fields = match self.sig.types.kind(replies).clone() {
            TypeKind::Record(_) => self.sig.types.fields(replies),
            TypeKind::Named(decl, _) => {
                let decl = self.sig.types.decl(decl);
                if !decl.native && decl.opaque.is_none() {
                    self.sig.types.fields(replies)
                } else {
                    None
                }
            }
            _ => None,
        };
        let type_at = trimmed_range(type_arg);
        match (named, fields) {
            (Some(named), Some(fields)) => {
                let has = listed(&fields.iter().map(|f| f.name.clone()).collect::<Vec<_>>());
                for (name, at) in &named.names {
                    if fields.iter().any(|f| f.name == *name) {
                        continue;
                    }
                    self.analysis.diagnostics.push(
                        Diagnostic::error(
                            "E0721",
                            format!("`{shown}` has no field named `{name}` for this command's reply"),
                        )
                        .primary(span(file, at.clone()), format!("no field of `{shown}` has this name"))
                        .secondary(span(file, type_at.clone()), format!("has {has}"))
                        .note(format!("Each command's reply is read into the field of `{shown}` with the command's name, so every command needs a field, and every field needs a command."))
                        .help(format!("add a field named `{name}` to `{shown}`, with the type to read this command's reply as, or remove this command")),
                    );
                }
                for field in fields.iter() {
                    if named.names.iter().any(|(name, _)| *name == field.name) {
                        continue;
                    }
                    let given = listed(
                        &named
                            .names
                            .iter()
                            .map(|(n, _)| n.clone())
                            .collect::<Vec<_>>(),
                    );
                    self.analysis.diagnostics.push(
                        Diagnostic::error(
                            "E0721",
                            format!("no command is named `{}`, so nothing fills that field of `{shown}`", field.name),
                        )
                        .primary(span(file, named.literal.clone()), format!("names only {given}"))
                        .secondary(span(file, type_at.clone()), format!("has {has}"))
                        .note(format!("Each command's reply is read into the field of `{shown}` with the command's name, so every command needs a field, and every field needs a command."))
                        .help(format!("add a command named `{}`, or remove `{}` from `{shown}`", field.name, field.name)),
                    );
                }
            }
            (Some(named), None) => {
                let array = matches!(self.sig.types.kind(replies), TypeKind::Array(_));
                let what = if array { "an array" } else { "not a record" };
                let commands_text: Vec<String> = commands
                    .children()
                    .filter(|f| f.kind() == OBJECT_FIELD)
                    .filter_map(|f| f.children().filter(|c| is_expr(c.kind())).last())
                    .map(|value| value.text().to_string().trim().to_string())
                    .collect();
                let mut diagnostic = Diagnostic::error(
                    "E0761",
                    format!("`sendPipeline` reads these replies into `{shown}`, {what}, but the commands have names"),
                )
                .primary(span(file, named.literal.clone()), "named commands")
                .secondary(span(file, type_at.clone()), what)
                .note("The replies have the same shape as the commands: named commands fill a record's fields, and an array of commands fills an array.");
                diagnostic = if commands_text.len() == named.names.len()
                    && !commands_text.is_empty()
                {
                    let fields: Vec<String> = named.names.iter().map(|(n, _)| n.clone()).collect();
                    diagnostic.help(format!(
                        "send them as an array: `[{}]`, or name a record type to read them into, with a field for each: {}",
                        commands_text.join(", "),
                        listed(&fields),
                    ))
                } else {
                    diagnostic.help("send them as an array, or name a record type to read them into, with a field for each command")
                };
                self.analysis.diagnostics.push(diagnostic);
            }
            (None, Some(fields)) => {
                let mut diagnostic = Diagnostic::error(
                    "E0761",
                    format!("`sendPipeline` reads these replies into `{shown}`, a record, but the commands have no names"),
                )
                .primary(span(file, trimmed_range(commands)), if commands.kind() == ARRAY_EXPR { "an array of commands" } else { "commands with no names" })
                .secondary(span(file, type_at.clone()), "a record")
                .note("A record's fields are found by name, so each command says which field its reply fills. An array of commands is read as an array type, such as `integer[]`.");
                let elements: Vec<SyntaxNode> =
                    commands.children().filter(|c| is_expr(c.kind())).collect();
                let literal = commands.kind() == ARRAY_EXPR
                    && !elements.iter().any(|e| e.kind() == SPREAD_EXPR)
                    && elements.len() == fields.len();
                diagnostic = if literal {
                    // The replies were matched to the commands by position.
                    // Naming the commands after the record's fields, in the
                    // order it declares them, keeps that match.
                    let named: Vec<String> = fields
                        .iter()
                        .zip(&elements)
                        .map(|(field, command)| {
                            format!("{}: {}", field.name, command.text().to_string().trim())
                        })
                        .collect();
                    let text = format!("{{ {} }}", named.join(", "));
                    diagnostic.suggest(
                        format!("name each command: `{text}`"),
                        [Edit::replace(
                            span(file, trimmed_range(commands)),
                            text.clone(),
                        )],
                        Applicability::NeedsReview,
                    )
                } else {
                    diagnostic.help("read the replies as an array type, such as `integer[]`, or write the commands in the call with a name each: `{ count: redis`INCR …`, remaining: redis`PTTL …` }`")
                };
                self.analysis.diagnostics.push(diagnostic);
            }
            (None, None) => {}
        }
    }
}

/// The names `sendPipeline`'s commands were given in the call, in the
/// order they're written, and where the record of them is.
pub(super) struct NamedCommands {
    pub(super) literal: Range<usize>,
    pub(super) names: Vec<(String, Range<usize>)>,
}

/// `a`, `a` and `b`, `a`, `b` and `c`, each in backticks.
fn listed(names: &[String]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    match quoted.as_slice() {
        [] => "nothing".to_string(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// E0762: `sendPipeline`'s named commands as a record that isn't written in
/// the call, or that a spread fills: the call doesn't show their order.
fn named_commands_elsewhere(
    file: FileId,
    at: Range<usize>,
    made: Option<Range<usize>>,
    spread: bool,
    written: &str,
) -> Diagnostic {
    let (message, label) = if spread {
        (
            "the named commands of `sendPipeline` have to be written in the call, not spread into it",
            "spread in",
        )
    } else {
        (
            "the named commands of `sendPipeline` have to be written in the call",
            "a record that isn't written here",
        )
    };
    let mut diagnostic = Diagnostic::error("E0762", message).primary(span(file, at), label);
    if let Some(made) = made {
        diagnostic = diagnostic.secondary(span(file, made), "the record is made here");
    }
    diagnostic
        .note("Commands are sent in the order they're written. A record that has been stored keeps its fields by name, not in the order they were written, so `sendPipeline` couldn't tell which to send first.")
        .help(format!("write the record in the call, a command for each field: `{written}`"))
}

/// E0695: an interpolation inside quotes, with the fix that takes them
/// away.
fn report_interpolation_in_quotes(
    file: FileId,
    word: &Word,
    source_of: &dyn Fn(Range<usize>) -> String,
) -> Diagnostic {
    let quote = word.quote.unwrap_or('"');
    let inner = source_of(word.start + 1..word.end - 1);
    let whole = source_of(word.start..word.end);
    let diagnostic = Diagnostic::error(
        "E0695",
        format!("`{whole}` puts an interpolation inside quotes"),
    )
    .primary(span(file, word.start..word.end), "an interpolation in quotes")
    .note(format!("An interpolation is already one argument, whatever it holds, so it needs no quotes. `{quote}…{quote}` is for literal text with spaces."));
    let lone = matches!(word.bits.as_slice(), [Bit::Interpolation(_)]);
    if lone {
        diagnostic.suggest(
            format!("remove the quotes: `{inner}`"),
            [Edit::replace(span(file, word.start..word.end), inner)],
            Applicability::Mechanical,
        )
    } else if !inner.contains('`') {
        diagnostic.suggest(
            "make the text one argument with a text template",
            [Edit::replace(
                span(file, word.start..word.end),
                format!("{{`{inner}`}}"),
            )],
            Applicability::Mechanical,
        )
    } else {
        diagnostic
            .help("make the text one argument with a text template in an interpolation: ``{`…`}``")
    }
}

/// E0695: text straight after a closing quote.
fn after_quote(file: FileId, at: Range<usize>) -> Diagnostic {
    Diagnostic::error("E0695", "a quoted argument ends at its closing quote")
        .primary(span(file, at.clone()), "straight after the quote")
        .note("Quotes make one whole argument, so the closing quote ends it, and the next argument starts after a space.")
        .suggest(
            "put a space before it for another argument, or move it inside the quotes",
            [Edit::insert(span(file, at.start..at.start), " ")],
            Applicability::NeedsReview,
        )
}

/// E0695: a quote inside a word, with the fix that makes the whole word
/// one argument.
fn quote_in_word(
    file: FileId,
    word: &Word,
    at: Range<usize>,
    source_of: &dyn Fn(Range<usize>) -> String,
) -> Diagnostic {
    let diagnostic = Diagnostic::error("E0695", "a quote inside a word")
        .primary(span(file, at), "not at the start of an argument")
        .note("A quote starts a whole argument of literal text, so it can only open a word. Inside a word, it would be part of the word's text.");
    let whole = source_of(word.start..word.end);
    let interpolations = word.bits.iter().any(|b| matches!(b, Bit::Interpolation(_)));
    let other = if whole.contains('"') { '\'' } else { '"' };
    let edit = |text: String| [Edit::replace(span(file, word.start..word.end), text)];
    if !interpolations && !(whole.contains('"') && whole.contains('\'')) {
        diagnostic.suggest(
            format!("quote the whole argument with `{other}`"),
            edit(format!("{other}{whole}{other}")),
            Applicability::Mechanical,
        )
    } else if !whole.contains('`') {
        diagnostic.suggest(
            "make the word one argument with a text template",
            edit(format!("{{`{whole}`}}")),
            Applicability::Mechanical,
        )
    } else {
        diagnostic
            .help("make the word one argument with a text template in an interpolation: ``{`…`}``")
    }
}

/// E0697: a command's name, or `CLIENT`'s subcommand, given by an
/// interpolation.
fn name_not_written(file: FileId, at: Range<usize>, what: &str) -> Diagnostic {
    Diagnostic::error("E0697", format!("{what} must be written out"))
        .primary(span(file, at), "an interpolation, not a name")
        .note("The name says what the command does, so it's checked here: a command that would change the connection for other requests is refused before it runs.")
        .help("write the name, as in `` redis`GET {key}` ``. To choose between commands, write a template for each and choose between those")
}

/// E0696: a command that changes the connection.
fn connection_changed(
    file: FileId,
    at: Range<usize>,
    name: &str,
    why: &str,
    what: &str,
) -> Diagnostic {
    Diagnostic::error("E0696", format!("`{name}` can't be sent as a command: {why}"))
        .primary(span(file, at), "changes the connection")
        .note("A connection serves one request, then goes back to a pool that other requests use. So a command must not leave the connection changed.")
        .help(what.to_string())
}

fn span(file: FileId, range: Range<usize>) -> skate_diagnostics::Span {
    skate_diagnostics::Span {
        file,
        start: range.start,
        end: range.end,
    }
}
