//! E0728: a handler, a group or a middleware added to a `Routes` table where
//! its context isn't the one the table's routes are given there.
//!
//! The mistake would otherwise be an E0304 between two function types
//! (or two `Routes<…>`) the reader never wrote. This names the handler
//! and the context, points at the middleware or `Routes.create` that decides
//! the context, and, when middleware in scope makes the one needed, says which
//! to add above the call, in order, with the code.

use super::routes::method_parts;
use super::*;
use crate::check_errors::a_value;
use crate::collect::span;
use skate_diagnostics::{Applicability, Diagnostic, Edit};

/// What was added where its context doesn't fit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Added {
    Handler,
    Group,
    Middleware,
}

/// A middleware in scope that makes one context from another: a top-level
/// function `(request, response, next: Handler<Out>, context: In)`.
#[derive(Clone)]
struct Maker {
    name: String,
    input: TypeId,
    output: TypeId,
}

impl Checker<'_> {
    /// E0728 in place of E0304, for an argument of `Routes`'s `add`,
    /// `addRoutes` or `addMiddleware` whose context doesn't fit the table's.
    pub(super) fn pipeline_mismatch(
        &mut self,
        node: &SyntaxNode,
        found: TypeId,
        expected: TypeId,
    ) -> Option<Diagnostic> {
        let added = match self.frames.last()?.expecting.clone()? {
            (
                ty,
                Origin::Argument {
                    function,
                    param,
                    std: true,
                    owner: Some(owner),
                    ..
                },
            ) if ty == expected && owner == "Routes" => match (function.as_str(), param.as_str()) {
                ("add", "handler") => Added::Handler,
                ("addRoutes", "group") => Added::Group,
                ("addMiddleware", "middleware") => Added::Middleware,
                _ => return None,
            },
            _ => return None,
        };
        // What the routes are given here, and what the argument needs.
        let (given, needs) = match added {
            Added::Group => {
                let TypeKind::Named(_, wanted) = self.sig.types.kind(expected).clone() else {
                    return None;
                };
                let TypeKind::Named(_, has) = self.sig.types.kind(found).clone() else {
                    return None;
                };
                (*wanted.first()?, *has.first()?)
            }
            Added::Handler | Added::Middleware => {
                let TypeKind::Function(wanted) = self.sig.types.kind(expected).clone() else {
                    return None;
                };
                let TypeKind::Function(has) = self.sig.types.kind(found).clone() else {
                    return None;
                };
                // One that leaves off the context can't take the wrong one.
                if wanted.params.len() != has.params.len() || wanted.params.is_empty() {
                    return None;
                }
                // Only the context, last, is wrong: anything else is
                // E0304's.
                let last = wanted.params.len() - 1;
                // A variable still open (a route's `$Params`) is bound
                // from the argument itself.
                let rest_fit = (0..last).all(|i| {
                    !self.sig.types.params_in(wanted.params[i].ty).is_empty()
                        || self.sig.types.fits(wanted.params[i].ty, has.params[i].ty)
                }) && self.sig.types.fits(has.ret, wanted.ret);
                if !rest_fit
                    || self
                        .sig
                        .types
                        .fits(wanted.params[last].ty, has.params[last].ty)
                {
                    return None;
                }
                (wanted.params[last].ty, has.params[last].ty)
            }
        };
        if self.sig.types.involves_error(given) || self.sig.types.involves_error(needs) {
            return None;
        }
        let call = call_of(node)?;
        Some(self.context_refusal(added, node, &call, given, needs))
    }

    fn context_refusal(
        &mut self,
        added: Added,
        node: &SyntaxNode,
        call: &SyntaxNode,
        given: TypeId,
        needs: TypeId,
    ) -> Diagnostic {
        let file = self.file();
        let (given_text, needs_text) =
            (self.sig.types.display(given), self.sig.types.display(needs));
        let written = node.text().to_string().trim().to_string();
        let name = (node.kind() == NAME_REF).then(|| written.clone());
        // The fields the needed context has and the given one lacks.
        let given_fields: Vec<String> = self
            .sig
            .types
            .fields(given)
            .unwrap_or_default()
            .into_iter()
            .map(|f| f.name)
            .collect();
        let missing: Vec<String> = self
            .sig
            .types
            .fields(needs)
            .unwrap_or_default()
            .into_iter()
            .map(|f| f.name)
            .filter(|f| !given_fields.contains(f))
            .map(|f| format!("`{f}`"))
            .collect();
        let also = if missing.is_empty() {
            String::new()
        } else if given_text == "{}" {
            format!(", which has {}", list(&missing))
        } else {
            format!(", which also has {}", list(&missing))
        };
        // A group made for a wider context than it's added where: its
        // handlers would take this one, but the table is made for one.
        let wider = added == Added::Group && self.sig.types.fits(given, needs);
        // Routes made with `Routes.create()` are given `{}`: no context.
        let none = given_text == "{}";
        let said = |text: &str| {
            if text == "{}" {
                "no context".to_string()
            } else {
                a_value(text)
            }
        };
        let (given_said, needs_said) = (said(&given_text), said(&needs_text));
        let headline = match (added, &name) {
            (Added::Handler, Some(name)) => format!(
                "`{name}` needs {}, but the routes added here are given {given_said}",
                a_value(&needs_text),
            ),
            (Added::Handler, None) => format!(
                "this handler needs {}, but the routes added here are given {given_said}",
                a_value(&needs_text),
            ),
            (Added::Group, _) if wider => format!(
                "the routes of {} are given {needs_said}, but it's added where routes are given {given_said}",
                name.as_ref()
                    .map_or("this group".to_string(), |n| format!("`{n}`")),
            ),
            (Added::Group, _) => format!(
                "the routes of {} need {}, but the routes added here are given {given_said}",
                name.as_ref()
                    .map_or("this group".to_string(), |n| format!("`{n}`")),
                a_value(&needs_text),
            ),
            (Added::Middleware, _) => format!(
                "{} needs {}, but a middleware added here is given {given_said}",
                name.as_ref()
                    .map_or("this middleware".to_string(), |n| format!("`{n}`")),
                a_value(&needs_text),
            ),
        };
        let label = match added {
            Added::Group => format!("a group of routes given {needs_said}"),
            Added::Handler | Added::Middleware => format!("takes `context: {needs_text}`{also}"),
        };
        let mut diagnostic =
            Diagnostic::error("E0728", headline).primary(span(file, trimmed_range(node)), label);
        let decided = self.context_decided(call, &given_said);
        if let Some((at, label, _)) = &decided {
            diagnostic = diagnostic.secondary(span(file, at.clone()), label.clone());
        }
        if wider {
            let group = name.map_or("the group".to_string(), |name| format!("`{name}`"));
            let argument = if none {
                String::new()
            } else {
                self.type_argument_text(given)
                    .unwrap_or_else(|| given_text.clone())
            };
            return diagnostic
                .note("A group's routes run inside the middleware above `addRoutes`, so the group is made for the context that middleware passes on. Its handlers may take less, but the table itself is made for exactly one context.")
                .help(format!(
                    "make {group} for {given_said}, and leave its routes' handlers as they are: `Routes.create({argument})`",
                ));
        }
        // A middleware that keeps a context of its own type (`timed` taking and
        // passing on a `Context`) loses what a middleware above it made: it
        // should pass on whatever it's given.
        if let Some((_, _, Some(middleware))) = &decided
            && let Some(kept) = self.kept_context(middleware)
            && kept == given
        {
            let middleware_name = middleware.text().to_string().trim().to_string();
            return diagnostic
                .note(format!(
                    "`{middleware_name}` takes {} and passes on {}, whatever the middleware above it made, so the routes below it are given {}.",
                    a_value(&given_text),
                    a_value(&given_text),
                    a_value(&given_text)
                ))
                .help(format!(
                    "make `{middleware_name}` pass on the context it's given, whatever its type: `(request: Request, response: Response, next: Handler<$Context>, context: $Context)`"
                ));
        }
        let path = self.middleware_between(given, needs, added == Added::Group);
        let what = match added {
            Added::Handler => {
                "A route's handler is given the context the middleware above it passes on."
            }
            Added::Group => {
                "`addRoutes` adds a group's routes inside the middleware above it, so the group is made for the context it passes on."
            }
            Added::Middleware => {
                "A middleware is given the context the middleware above it passes on."
            }
        };
        let made_empty = decided
            .as_ref()
            .and_then(|(at, _, middleware)| middleware.is_none().then_some(at));
        if let Some(at) = made_empty
            && path.is_none()
            && none
        {
            // `Routes.create()` as written, with the type put first:
            // `Routes.create(Context, checkOrigin = false)`.
            let argument = self
                .type_argument_text(needs)
                .unwrap_or_else(|| needs_text.clone());
            let written = self.program.files.get(file).text[at.clone()].to_string();
            let create = match written.strip_suffix("()") {
                Some(bare) => format!("{bare}({argument})"),
                None => written.replacen("create(", &format!("create({argument}, "), 1),
            };
            let leave_off = match (&name, added) {
                (Some(name), Added::Handler | Added::Middleware) if missing.is_empty() => {
                    format!("; or leave the context off `{name}`, which reads nothing from it")
                }
                _ => String::new(),
            };
            return diagnostic
                .note("`Routes.create()`, with no type, makes routes whose handlers are given no context, and whose `dispatch` is given none.")
                .help(format!(
                    "make the routes for {}: `{create}`, and pass the context to `dispatch` last{leave_off}",
                    a_value(&needs_text)
                ));
        }
        let Some(path) = path else {
            let otherwise = match added {
                Added::Group => "above `addRoutes`",
                Added::Handler => "above the route",
                Added::Middleware => "above this one",
            };
            let write = format!(
                "write a middleware that makes {} and add it {otherwise} with `addMiddleware` (`skate explain E0728` shows one)",
                a_value(&needs_text)
            );
            let help = match (&name, missing.is_empty(), added) {
                (Some(name), false, Added::Handler | Added::Middleware) if none => format!(
                    "if `{name}` doesn't read {}, leave its context off; otherwise {write}",
                    list(&missing)
                ),
                (Some(name), false, Added::Handler | Added::Middleware) => format!(
                    "if `{name}` doesn't read {}, take `context: {given_text}`; otherwise {write}",
                    list(&missing)
                ),
                _ => write,
            };
            return diagnostic
                .note(format!("{what} A middleware is a function with a `next`, added with `addMiddleware`, that runs around the routes added after it and calls `next` with the context they need."))
                .help(help);
        };
        let made: Vec<String> = path
            .iter()
            .map(|maker| {
                format!(
                    "`{}` makes {} from {}",
                    maker.name,
                    a_value(&self.sig.types.display(maker.output)),
                    a_value(&self.sig.types.display(maker.input))
                )
            })
            .collect();
        diagnostic = diagnostic.note(format!("{what} {}.", list(&made)));
        let middleware: String = path
            .iter()
            .map(|maker| format!(".addMiddleware({})", maker.name))
            .collect();
        let names: Vec<String> = path.iter().map(|m| format!("`{}`", m.name)).collect();
        let order = if path.len() > 1 {
            ", in this order"
        } else {
            ""
        };
        let message = format!("add {} above it{order}", list(&names));
        match dot_of(call) {
            Some(dot) => {
                let text = &self.program.files.get(file).text;
                let shown = format!("{middleware}{}", &text[dot..trimmed_range(call).end]);
                diagnostic.suggest(
                    format!("{message}: `{shown}`"),
                    [Edit::insert(span(file, dot..dot), middleware)],
                    Applicability::NeedsReview,
                )
            }
            None => diagnostic.help(message),
        }
    }

    /// Where the call's table decides what its routes are given: the
    /// last `addMiddleware` before it in the chain, or the `Routes.create`
    /// argument when there's none, with a label saying so, and the middleware.
    fn context_decided(
        &self,
        call: &SyntaxNode,
        given: &str,
    ) -> Option<(Range<usize>, String, Option<SyntaxNode>)> {
        let mut base = method_base(call)?;
        loop {
            let (next, name) = method_parts(&base)?;
            let args = base
                .children()
                .find(|c| c.kind() == ARG_LIST)?
                .children()
                .collect::<Vec<_>>();
            match name.as_str() {
                "addMiddleware" => {
                    let middleware = args.first()?;
                    return Some((
                        trimmed_range(middleware),
                        format!("the routes added after this middleware are given {given}"),
                        Some(middleware.clone()),
                    ));
                }
                "create" if next.kind() == NAME_REF && name_text(&next) == "Routes" => {
                    // The type, by position or by name; with none, the
                    // call, which makes routes given no context.
                    let context = args.iter().find(|arg| {
                        arg.kind() != NAMED_ARG
                            || arg
                                .children()
                                .find(|c| c.kind() == NAME_REF)
                                .is_some_and(|n| name_text(&n) == "$Context")
                    });
                    let at = context.map_or_else(|| trimmed_range(&base), trimmed_range);
                    return Some((
                        at,
                        format!("routes added before any middleware are given {given}"),
                        None,
                    ));
                }
                "add" | "addFile" | "addRoutes" => base = next,
                _ => return None,
            }
        }
    }

    /// The fewest middleware functions in scope that, added in order, make
    /// `needs` from `given`: each middleware's input fits what the one
    /// before passes on, and the last passes on what's needed (exactly, for
    /// a group, whose table is made for one context).
    fn middleware_between(
        &mut self,
        given: TypeId,
        needs: TypeId,
        exact: bool,
    ) -> Option<Vec<Maker>> {
        let makers = self.makers_in_scope();
        // Breadth first, so the shortest chain wins; three functions deep is
        // as far as a fix should reach.
        let mut frontier: Vec<(TypeId, Vec<usize>)> = vec![(given, Vec::new())];
        for _ in 0..3 {
            let mut next_frontier = Vec::new();
            for (ty, path) in &frontier {
                for (i, maker) in makers.iter().enumerate() {
                    if path.contains(&i) || !self.sig.types.fits(*ty, maker.input) {
                        continue;
                    }
                    let mut path = path.clone();
                    path.push(i);
                    let done = if exact {
                        maker.output == needs
                    } else {
                        self.sig.types.fits(maker.output, needs)
                    };
                    if done {
                        return Some(path.iter().map(|&i| makers[i].clone()).collect());
                    }
                    next_frontier.push((maker.output, path));
                }
            }
            frontier = next_frontier;
        }
        None
    }

    /// The top-level middleware the current file can name (its own, and the
    /// ones it imports) that pass on a context other than the one
    /// they're given.
    fn makers_in_scope(&mut self) -> Vec<Maker> {
        let file = self.file();
        let mut visible: Vec<DefId> = self
            .analysis
            .defs
            .iter()
            .enumerate()
            .filter(|(_, def)| def.file == file && def.kind == DefKind::Function)
            .map(|(i, _)| DefId(i as u32))
            .collect();
        for (at, _, resolution) in self.analysis.resolutions() {
            if let Resolution::Def(id) = resolution
                && at == file
                && !visible.contains(id)
                && self.analysis.def(*id).kind == DefKind::Function
            {
                visible.push(*id);
            }
        }
        visible.sort_by_key(|id| id.0);
        visible
            .into_iter()
            .filter_map(|id| {
                let (input, output) = self.step_contexts(id)?;
                (input != output).then(|| Maker {
                    name: self.analysis.def(id).name.clone(),
                    input,
                    output,
                })
            })
            .collect()
    }

    /// For a top-level middleware that isn't generic, the context it's given
    /// and the one it calls `next` with.
    fn step_contexts(&self, id: DefId) -> Option<(TypeId, TypeId)> {
        let signature = self.sig.functions.get(&id)?;
        if !signature.vars.is_empty() {
            return None;
        }
        let TypeKind::Function(middleware) = self.sig.types.kind(signature.ty) else {
            return None;
        };
        let [_, _, next, context] = middleware.params.as_slice() else {
            return None;
        };
        let TypeKind::Function(next) = self.sig.types.kind(next.ty) else {
            return None;
        };
        if next.params.len() != 3 {
            return None;
        }
        Some((context.ty, next.params[2].ty))
    }

    /// The context a middleware written by name passes on, when it's the one
    /// it takes: a middleware that keeps a type of its own.
    fn kept_context(&self, middleware: &SyntaxNode) -> Option<TypeId> {
        if middleware.kind() != NAME_REF {
            return None;
        }
        let Resolution::Def(id) = self
            .analysis
            .resolution(self.file(), name_range(middleware).start)?
        else {
            return None;
        };
        let (input, output) = self.step_contexts(*id)?;
        (input == output).then_some(output)
    }
}

/// The call an argument is written in.
fn call_of(argument: &SyntaxNode) -> Option<SyntaxNode> {
    let mut list = argument.parent()?;
    if list.kind() == NAMED_ARG {
        list = list.parent()?;
    }
    (list.kind() == ARG_LIST).then(|| list.parent()).flatten()
}

/// The table a method call is made on.
fn method_base(call: &SyntaxNode) -> Option<SyntaxNode> {
    method_parts(call).map(|(base, _)| base)
}

/// Where the `.` of a method call is: middleware goes in just before it.
fn dot_of(call: &SyntaxNode) -> Option<usize> {
    let field = call.children().find(|c| c.kind() == FIELD_EXPR)?;
    let dot = field.children_with_tokens().find(|e| e.kind() == DOT)?;
    Some(usize::from(dot.text_range().start()))
}

/// "`a`", "`a` and `b`", "`a`, `b` and `c`".
fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}
