//! Field defaults, `theme: string = 'light'`: what a field has when a
//! value of its record type is built or decoded without it. Each is
//! lowered to a function of no parameters, as a parameter's default is,
//! and called by every construction that leaves the field out and, from
//! the table `fill_defaults` writes, by every decoder.

use skate_diagnostics::{Applicability, Diagnostic, Edit, FileId};

use super::*;
use crate::collect::span;
use crate::types::DefaultAt;

impl Checker<'_> {
    /// Warns about each field default in the files of `parsed` that
    /// nothing can use.
    pub(super) fn collect_field_defaults(&mut self, parsed: &[(FileId, Parse)]) {
        for (file, parse) in parsed {
            for default in parse.syntax_node().descendants().filter(|n| {
                n.kind() == DEFAULT && n.parent().is_some_and(|p| p.kind() == RECORD_TYPE_FIELD)
            }) {
                if let Some(lint) = unused_default(*file, &default) {
                    self.analysis.lints.push(lint);
                }
            }
        }
    }

    /// The value of the field default written at `at`.
    fn default_value_at(&self, at: DefaultAt) -> Option<SyntaxNode> {
        let offset = at.offset as usize;
        let default = crate::collect::find_node(self.parsed, at.file, offset, |node| {
            node.kind() == DEFAULT
                && node.parent().is_some_and(|p| p.kind() == RECORD_TYPE_FIELD)
                && trimmed_range(node).start == offset
        })?;
        default.children().find(|c| is_expr(c.kind()))
    }

    /// The function computing the default written at `at`, lowered the
    /// first time it's needed, in the declaring file's top level: it
    /// runs wherever a value is built, so it sees nothing local to any
    /// of those places, nor the record's other fields.
    pub(super) fn field_default(&mut self, at: DefaultAt) -> Option<FunctionId> {
        if let Some(&id) = self.field_defaults.get(&at) {
            return Some(id);
        }
        let field = self.sig.field_defaults.get(&at)?.clone();
        let value = self.default_value_at(at)?;
        let saved = std::mem::take(&mut self.frames);
        // Another body: what tests narrowed where it was reached from
        // doesn't hold in it.
        let outer_narrowing = std::mem::take(&mut self.narrowed);
        self.frames.push(Frame {
            file: at.file,
            name: format!("{}#default.{}", field.owner, field.name),
            locals: Vec::new(),
            by_decl: HashMap::new(),
            handler_request: None,
            captures: Vec::new(),
            ret: Some(field.ty),
            returned: Vec::new(),
            vars: TypeVars {
                names: HashMap::new(),
                open: false,
                owner: None,
            },
            prelude: Vec::new(),
            errors: Vec::new(),
            top_level: false,
            def: None,
            poisoned: false,
            lambdas: 0,
            ret_at: None,
            expecting: None,
        });
        let lowered = self.expecting(
            field.ty,
            Origin::Annotation(field.annotation.clone()),
            |c| c.check(&value, field.ty),
        );
        let frame = self.frames.pop().expect("pushed above");
        self.narrowed = outer_narrowing;
        self.frames = saved;
        let id = self.add_function(Function {
            name: frame.name,
            file: at.file,
            def: None,
            params: Vec::new(),
            locals: frame.locals,
            captures: Vec::new(),
            ret: field.ty,
            body: Block {
                stmts: vec![Stmt::Return(Some(lowered))],
            },
            native: false,
            poisoned: frame.poisoned,
        });
        self.field_defaults.insert(at, id);
        Some(id)
    }

    /// The field or parameter whose default is being checked, by name.
    pub(super) fn defaulted_name(&self) -> Option<String> {
        let name = &self.frames.last()?.name;
        name.split_once("#default.")
            .map(|(_, field)| field.to_string())
    }

    /// E0304 for a field's default that fits only some of a generic
    /// record's type arguments: `meta: $Meta = {}`.
    pub(super) fn generic_default_mismatch(
        &mut self,
        node: &SyntaxNode,
        found: TypeId,
        expected: TypeId,
    ) -> Option<Diagnostic> {
        let field = self.defaulted_name()?;
        let frame = self.frames.last()?;
        let (wanted, Origin::Annotation(at)) = frame.expecting.clone()? else {
            return None;
        };
        let variables = self.sig.types.params_in(wanted);
        if wanted != expected || variables.is_empty() {
            return None;
        }
        let file = self.file();
        let shown = self.sig.types.display(expected);
        let variable = self.sig.types.intern(TypeKind::Param(variables[0]));
        let variable = self.sig.types.display(variable);
        let value = node.text().to_string().trim().to_string();
        let found = self.sig.types.display(found);
        let nullable = if shown.ends_with("| null") {
            None
        } else {
            Some(format!("{field}: {shown} | null = null"))
        };
        let diagnostic = Diagnostic::error(
            "E0304",
            format!("the default for `{field}` has to fit every `{variable}`, and `{value}` fits only one"),
        )
        .primary(span(file, trimmed_range(node)), format!("fits only where `{variable}` is `{found}`"))
        .secondary(span(file, at), format!("declared as `{shown}` here"))
        .note(format!("A record built without `{field}` gets this value, whatever type `{variable}` is. So the value has to be a `{shown}` for every such type."));
        Some(match nullable {
            Some(nullable) => diagnostic.help(format!(
                "let the field be empty instead: `{nullable}`, or leave the default off"
            )),
            None => diagnostic
                .help("leave the default off, and give the field where the record is built"),
        })
    }

    /// The value of a field left out of a value being built: a call to
    /// its default, typed as the field is where it's built (`Page<User>`'s
    /// `items` is a `User[]`).
    pub(super) fn default_value(&mut self, field: &Field, span: SpanId) -> Expr {
        let callee = field.default.and_then(|at| self.field_default(at));
        let kind = match callee {
            Some(callee) => ExprKind::Call {
                callee,
                args: Vec::new(),
            },
            None => ExprKind::Error,
        };
        Expr {
            kind,
            ty: field.ty,
            span,
        }
    }

    /// Lowers every default not yet needed by a construction, and hands
    /// the decoders the table of them: a decoded value takes a default
    /// wherever its key is absent, as a built one does.
    pub(super) fn fill_defaults(&mut self) {
        let mut every: Vec<DefaultAt> = self.sig.field_defaults.keys().copied().collect();
        every.sort();
        for at in every {
            self.field_default(at);
        }
        let mut table: Vec<(DefaultAt, FunctionId)> = self
            .field_defaults
            .iter()
            .map(|(&at, &f)| (at, f))
            .collect();
        table.sort();
        self.module.field_defaults = table;
    }
}

/// L0020: a default in a record type that a type test reads, where
/// nothing is built or decoded, so no field is ever left out. `None`
/// for a default anywhere else.
fn unused_default(file: FileId, default: &SyntaxNode) -> Option<Diagnostic> {
    let field = default.parent()?;
    let test = field
        .ancestors()
        .skip(1)
        .find(|a| is_expr(a.kind()) || matches!(a.kind(), TYPE_PAT | BINDING_PAT))
        .filter(|a| matches!(a.kind(), IS_EXPR | TYPE_PAT | BINDING_PAT))?;
    let name = field
        .children()
        .find(|c| c.kind() == NAME)
        .map(|n| name_text(&n))
        .unwrap_or_default();
    let what = if test.kind() == IS_EXPR {
        "an `is` test"
    } else {
        "a `match` arm"
    };
    let from = field
        .children()
        .filter(|c| matches!(c.kind(), NAME | TYPE_ANNOTATION))
        .last()
        .map_or_else(|| trimmed_range(default).start, |c| trimmed_range(&c).end);
    Some(
        Diagnostic::warning("L0020", format!("the default for `{name}` does nothing in {what}"))
            .primary(span(file, trimmed_range(default)), "never used")
            .note("A type test asks what a value already is. It builds nothing, so it never uses a default. Defaults belong to a type that values are built or decoded as.")
            .suggest(
                "remove the default",
                [Edit::delete(span(file, from..trimmed_range(default).end))],
                Applicability::Mechanical,
            ),
    )
}

/// E0232: a subtype declaring a field it inherits other than with the
/// same type and a new default. `from` is the type that declares it,
/// and where.
#[allow(clippy::too_many_arguments)]
pub(crate) fn redeclared_field(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    field: &str,
    inherited: &str,
    declared: &str,
    same_type: bool,
    from: Option<(String, FileId, Range<usize>)>,
) -> Diagnostic {
    let parent = from.as_ref().map_or_else(
        || "a type it extends".to_string(),
        |(p, _, _)| format!("`{p}`"),
    );
    let headline = if same_type {
        format!("`{type_name}` already has the field `{field}`, from {parent}")
    } else {
        format!(
            "`{type_name}` can't declare `{field}` as {}: it has `{field}` from {parent}, as {}",
            crate::check_errors::a_value(declared),
            crate::check_errors::a_value(inherited)
        )
    };
    let mut diagnostic =
        Diagnostic::error("E0232", headline).primary(span(file, at), "declared again here");
    if let Some((_, parent_file, parent_at)) = from {
        diagnostic = diagnostic.secondary(span(parent_file, parent_at), "declared here");
    }
    diagnostic = diagnostic.note(format!("A type has every field of the types it extends, with the same type, so a `{type_name}` can be used wherever its parent is. Declaring `{field}` again may only give it a new default."));
    if same_type {
        diagnostic.help(format!("remove `{field}` from `{type_name}`, or give it the default a `{type_name}` should have, after its type"))
    } else {
        diagnostic.help(format!(
            "give `{type_name}`'s field another name, or remove it and use the inherited `{field}`"
        ))
    }
}

/// E0321 again: two parents give a field the same type but different
/// defaults, and the type doesn't say which it takes.
pub(crate) fn two_defaults(
    file: FileId,
    at: Range<usize>,
    type_name: &str,
    field: &str,
    ty: &str,
) -> Diagnostic {
    Diagnostic::error(
        "E0321",
        format!("`{type_name}` inherits two different defaults for `{field}`"),
    )
    .primary(span(file, at), format!("`{field}` has a different default in each parent"))
    .note("A type with several parents has all their fields. A field left out can take only one default, and Skate doesn't choose one parent's silently.")
    .help(format!("declare `{field}: {ty}` in `{type_name}`'s body with the default it should have"))
}

/// E0229: `label: string = (self) => …`, a getter written without
/// `getter`. `None` when the default isn't a function taking `self`.
pub(crate) fn getter_without_keyword(
    file: FileId,
    field: &SyntaxNode,
    default: &SyntaxNode,
    type_name: &str,
) -> Option<Diagnostic> {
    let lambda = default.children().find(|c| c.kind() == LAMBDA_EXPR)?;
    let takes_self = lambda
        .children()
        .find(|c| c.kind() == PARAM_LIST)
        .and_then(|list| list.children().find(|c| c.kind() == PARAM))
        .is_some_and(|param| param.text().to_string().trim_start().starts_with("self"));
    if !takes_self {
        return None;
    }
    let name = field
        .children()
        .find(|c| c.kind() == NAME)
        .map(|n| name_text(&n))
        .unwrap_or_default();
    let ty = field
        .children()
        .find(|c| c.kind() == TYPE_ANNOTATION)
        .and_then(|a| a.children().find(|c| c.kind().is_type()))
        .map(|t| t.text().to_string().trim().to_string())
        .unwrap_or_default();
    // After `private`, where there is one: `private getter …` reads as
    // the member's privacy, then its kind.
    let start = field
        .children()
        .find(|c| c.kind() == NAME)
        .map_or_else(|| trimmed_range(field).start, |n| trimmed_range(&n).start);
    Some(
        Diagnostic::error(
            "E0229",
            format!("`{name}` is a field, so `(self) => …` can't be its default"),
        )
        .primary(
            span(file, trimmed_range(&lambda)),
            format!("a function, where {} is expected", crate::check_errors::a_value(&ty)),
        )
        .note(format!("A field's default is the value it has when it's left out. To compute a member of `{type_name}` from its other members each time it's read, use a getter."))
        .suggest(
            "add `getter`",
            [Edit::insert(span(file, start..start), "getter ")],
            Applicability::Mechanical,
        ),
    )
}

/// The default `node` is in, and the other fields of its record type,
/// when `name` is one of them: a read the default can't make.
fn field_read(node: &SyntaxNode, name: &str) -> Option<(SyntaxNode, SyntaxNode, Vec<String>)> {
    let default = node.ancestors().find(|a| {
        a.kind() == DEFAULT && a.parent().is_some_and(|p| p.kind() == RECORD_TYPE_FIELD)
    })?;
    let field = default.parent()?;
    let body = field.parent()?;
    let siblings: Vec<String> = body
        .children()
        .filter(|c| c.kind() == RECORD_TYPE_FIELD && c != &field)
        .filter_map(|c| {
            c.children()
                .find(|c| c.kind() == NAME)
                .map(|n| name_text(&n))
        })
        .collect();
    siblings
        .iter()
        .any(|s| s == name)
        .then_some((default, field, siblings))
}

/// Whether `name` at `node` is a default reading another field of its
/// record type, which it can't: reported once per default, by
/// [`default_reads_field`].
pub(crate) fn reads_field(node: &SyntaxNode, name: &str) -> bool {
    field_read(node, name).is_some()
}

/// E0230: a default naming another field of its record type, which it
/// can't read. Reported at the first such name in the default; `None`
/// for the others, and when `name` isn't one.
pub(crate) fn default_reads_field(
    file: FileId,
    node: &SyntaxNode,
    name: &str,
) -> Option<Diagnostic> {
    let (default, field, siblings) = field_read(node, name)?;
    let first = default
        .descendants()
        .find(|n| n.kind() == NAME_REF && siblings.contains(&name_text(n)) && is_plain_read(n))?;
    if &first != node {
        return None;
    }
    let field_name = |entry: &SyntaxNode| {
        entry
            .children()
            .find(|c| c.kind() == NAME)
            .map(|n| name_text(&n))
    };
    let body = field.parent()?;
    let this = field_name(&field).unwrap_or_default();
    let decl = body.parent().filter(|p| p.kind() == TYPE_DECL);
    let type_name = decl
        .as_ref()
        .and_then(|d| d.children().find(|c| c.kind() == NAME))
        .map(|n| name_text(&n));
    let mut diagnostic = Diagnostic::error(
        "E0230",
        format!("the default for `{this}` can't read the field `{name}`"),
    )
    .primary(
        span(file, name_range(node)),
        match &type_name {
            Some(type_name) => format!("a field of `{type_name}`, not a value in scope"),
            None => "a field of this record, not a value in scope".to_string(),
        },
    )
    .note("A default is worked out before the record exists, so it can use the file's constants and functions, not the other fields.");
    // A named type can compute the member from the others each time
    // it's read: a getter, with each field read through `self`.
    let ty = field
        .children()
        .find(|c| c.kind() == TYPE_ANNOTATION)
        .and_then(|a| a.children().find(|c| c.kind().is_type()));
    let value = default.children().find(|c| is_expr(c.kind()));
    diagnostic = match (type_name, ty, value) {
        (Some(_), Some(ty), Some(value)) => {
            let start = trimmed_range(&value).start;
            let mut text = value.text().to_string().trim().to_string();
            let mut reads: Vec<Range<usize>> = value
                .descendants()
                .filter(|n| {
                    n.kind() == NAME_REF && siblings.contains(&name_text(n)) && is_plain_read(n)
                })
                .map(|n| name_range(&n))
                .collect();
            reads.sort_by_key(|r| std::cmp::Reverse(r.start));
            for read in reads {
                let (from, to) = (read.start - start, read.end - start);
                let field = text[from..to].to_string();
                text.replace_range(from..to, &format!("self.{field}"));
            }
            let getter = format!(
                "getter {this}: {} = (self) => {text}",
                ty.text().to_string().trim()
            );
            let entry = trimmed_range(&field);
            diagnostic.suggest(
                format!("compute `{this}` from the record each time it's read, with a getter: `{getter}`"),
                [Edit::replace(span(file, entry), getter.clone())],
                Applicability::NeedsReview,
            )
        }
        _ => diagnostic.help(format!(
            "leave the default off, and give `{this}` where the record is built"
        )),
    };
    Some(diagnostic)
}

/// E0230 again: a default naming something local to where its type is
/// written. A default runs wherever a value is built, so it sees only
/// the file's top level.
pub(crate) fn default_reads_local(
    file: FileId,
    node: &SyntaxNode,
    name: &str,
    declared: Range<usize>,
) -> Diagnostic {
    let field = node
        .ancestors()
        .find(|a| a.kind() == RECORD_TYPE_FIELD)
        .and_then(|f| f.children().find(|c| c.kind() == NAME))
        .map(|n| name_text(&n))
        .unwrap_or_default();
    Diagnostic::error(
        "E0230",
        format!("the default for `{field}` can't read `{name}`, which is local to where the type is written"),
    )
    .primary(span(file, name_range(node)), "not visible to a default")
    .secondary(span(file, declared), "declared here")
    .note("A default runs wherever a value of the type is built or decoded, so it sees the file's top level and nothing local to one place.")
    .help(format!("declare `{name}` at the file's top level, or leave the default off and give `{field}` where the record is built"))
}

/// A name read as a value, not the member name after a `.`.
fn is_plain_read(name: &SyntaxNode) -> bool {
    name.parent()
        .is_none_or(|p| p.kind() != FIELD_EXPR || p.first_child().as_ref() == Some(name))
}

/// E0231: a default on a member each subtype implements (an abstract function)
/// or on a hook a type variable asks for, neither of which is stored.
pub(crate) fn default_on_requirement(
    file: FileId,
    field: &SyntaxNode,
    default: &SyntaxNode,
    name: &str,
    type_name: Option<&str>,
) -> Diagnostic {
    let whose = type_name.map_or_else(|| "the type".to_string(), |t| format!("`{t}`"));
    let (headline, note) = if name.starts_with('@') {
        (
            format!("`{name}` is a hook the type asks for, so it can't have a default"),
            format!(
                "A hook in a record type says what {whose} needs its values to be able to do. A type that has the hook provides it, so a default would have no use."
            ),
        )
    } else {
        (
            format!("`{name}` is a function each subtype implements, so it can't have a default"),
            format!(
                "A member whose type takes `self` is an abstract function: {whose} asks every subtype for its own `{name}`. A shared fallback isn't supported yet."
            ),
        )
    };
    // The default and the space before it.
    let from = field
        .children()
        .filter(|c| matches!(c.kind(), NAME | TYPE_ANNOTATION))
        .last()
        .map_or_else(|| trimmed_range(default).start, |c| trimmed_range(&c).end);
    let removal = from..trimmed_range(default).end;
    Diagnostic::error("E0231", headline)
        .primary(span(file, trimmed_range(default)), "a default")
        .note(note)
        .suggest(
            "remove the default",
            [Edit::delete(span(file, removal))],
            Applicability::Mechanical,
        )
}
