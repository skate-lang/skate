//! The disassembler: a program as text, for `skate build --emit
//! listing` and snapshot tests.
//!
//! One block per function: a header with its symbol, file, parameter
//! count and frame size, its signature (`; (order: Order) => string`),
//! the names of the registers holding locals, then
//! one instruction per line with its operands resolved (constants
//! inline, jump targets as `-> pc`) and, where the source location
//! changes, `; line:column`.
//!
//! A function is named by its symbol, never by its `FunctionId`: an id
//! is an index into `Code::functions`, where the standard library comes
//! first, so one added standard-library function renumbered every
//! function after it and moved the id in every call of every
//! disassembly. See `skate_semantics::symbols`.

use std::fmt::Write as _;

use crate::code::{Code, Constant, Function, TypeDesc};
use crate::op::{Operand, Reg, SlotId};

pub fn disassemble(code: &Code) -> String {
    disassemble_where(code, &|_| true)
}

/// The functions whose file `keep` accepts.
pub fn disassemble_files(code: &Code, keep: &dyn Fn(u32) -> bool) -> String {
    disassemble_where(code, &|function| keep(function.file))
}

/// The functions `keep` accepts, and the globals they initialise.
pub fn disassemble_where(code: &Code, keep: &dyn Fn(&Function) -> bool) -> String {
    let mut out = String::new();
    for (i, global) in code.globals.iter().enumerate() {
        if keep(code.function(global.init)) {
            let _ = writeln!(
                out,
                "global g{i} {} = {}",
                global.name,
                code.function(global.init).symbol
            );
        }
    }
    // The embedded files: path, size and hash, never the bytes.
    for (i, file) in code.embedded.iter().enumerate() {
        let hash: String = file.hash.iter().map(|b| format!("{b:02x}")).collect();
        let written = if file.written == file.path {
            String::new()
        } else {
            format!(" (matched by {:?})", file.written)
        };
        let _ = writeln!(
            out,
            "embedded #{i} {:?}{written}: {} bytes, sha256 {hash}",
            file.path,
            file.contents.len()
        );
    }
    let mut first = out.is_empty();
    for function in &code.functions {
        if !keep(function) {
            continue;
        }
        if !first {
            out.push('\n');
        }
        first = false;
        write_function(&mut out, code, function);
    }
    out
}

fn write_function(out: &mut String, code: &Code, function: &Function) {
    let file = code
        .files
        .get(function.file as usize)
        .map_or("?", String::as_str);
    let _ = write!(
        out,
        "fn {} ({file}) params={} captures={} frame={}",
        function.symbol, function.params, function.captures, function.frame_size
    );
    if function.mutable_self {
        out.push_str(" mutable_self");
    }
    if let Some(native) = function.native {
        let name = code
            .natives
            .get(usize::from(native))
            .map_or("?", |native| native.name.as_str());
        let _ = writeln!(out, " = native {name}");
        let _ = writeln!(out, "    ; {}", signature_text(code, function));
        return;
    }
    if function.not_compiled {
        out.push_str(" not_compiled");
    }
    out.push('\n');
    let _ = writeln!(out, "    ; {}", signature_text(code, function));
    let named: Vec<String> = function
        .register_names
        .iter()
        .enumerate()
        .filter(|(_, n)| !n.is_empty())
        .map(|(i, n)| format!("r{i}={n}"))
        .collect();
    if !named.is_empty() {
        let _ = writeln!(out, "    ; {}", named.join(" "));
    }
    let mut map = function.source_map.iter().peekable();
    for (pc, op) in function.ops.iter().enumerate() {
        let mut location = None;
        while let Some((at, loc)) = map.peek() {
            if *at as usize > pc {
                break;
            }
            location = Some(loc);
            map.next();
        }
        let operands: Vec<String> = op
            .operands()
            .into_iter()
            .map(|(_, operand)| operand_text(code, function, pc, operand))
            .collect();
        let mut line = format!("{pc:>5}  {}", op.name());
        if !operands.is_empty() {
            line.push(' ');
            line.push_str(&operands.join(", "));
        }
        if let Some(location) = location {
            let _ = write!(
                line,
                "{:width$}; {}:{}",
                "",
                location.line,
                location.column,
                width = 44usize.saturating_sub(line.len()).max(1)
            );
        }
        out.push_str(&line);
        out.push('\n');
    }
}

fn register(Reg(r): Reg) -> String {
    format!("r{r}")
}

fn operand_text(code: &Code, function: &Function, pc: usize, operand: Operand) -> String {
    match operand {
        Operand::Reg(r) => register(r),
        Operand::Const(k) => match code.constant(function, k.0) {
            Some(constant) => constant_text(code, constant),
            None => format!("k{}?", k.0),
        },
        Operand::Int(value) => value.to_string(),
        Operand::Bool(value) => value.to_string(),
        Operand::Jump(off) => format!("-> {}", pc as i64 + 1 + i64::from(off.0)),
        Operand::Function(f) => match code.functions.get(f.0 as usize) {
            Some(callee) => callee.symbol.clone(),
            None => format!("f{}?", f.0),
        },
        Operand::Global(g) => match code.globals.get(g.0 as usize) {
            Some(global) => format!("g{} {}", g.0, global.name),
            None => format!("g{}?", g.0),
        },
        Operand::Tag(t) => code
            .layouts
            .get(usize::from(t.0))
            .map_or(format!("t{}?", t.0), |l| l.name.clone()),
        Operand::Field(f) => code
            .fields
            .get(usize::from(f.0))
            .map_or(format!("field{}?", f.0), |n| format!(".{n}")),
        Operand::Hint(h) => format!("#{}", h.0),
        Operand::Site(s) => match code.site(function, s.0) {
            Some(site) => format!("site {}:{}", site.line, site.column),
            None => format!("site{}?", s.0),
        },
        Operand::Native(n) => code
            .natives
            .get(usize::from(n.0))
            .map_or(format!("native{}?", n.0), |native| {
                format!("native {}", native.name)
            }),
        Operand::Requirement(r) => code
            .requirements
            .get(usize::from(r.0))
            .map_or(format!("req{}?", r.0), |d| format!("required {}", d.name)),
        Operand::Hook(h) => code
            .hooks
            .get(usize::from(h.0))
            .map_or(format!("hook{}?", h.0), |t| t.name.clone()),
        Operand::Slot(s) if s == SlotId::NONE => "text".to_string(),
        Operand::Slot(s) => {
            code.slots
                .get(usize::from(s.0))
                .map_or(format!("slot{}?", s.0), |slot| {
                    let mut text = format!("{:?}", slot.context);
                    if let Some(whole) = &slot.whole {
                        text.push_str(&format!(" whole {:?}", whole.bare.trim_start()));
                    }
                    text
                })
        }
        Operand::Count(c) => c.0.to_string(),
        Operand::Capture(c) => format!("capture {}", c.0),
        Operand::Width(w) => w.name().to_string(),
        Operand::Cmp(op) => op.name().to_string(),
        Operand::Kind(kind) => kind.name().to_string(),
    }
}

fn constant_text(code: &Code, constant: &Constant) -> String {
    match constant {
        Constant::Int(value) => value.to_string(),
        Constant::Float(value) => format!("{value:?}"),
        Constant::Decimal(value) => format!("{value}d"),
        Constant::Str(text) => format!("{text:?}"),
        Constant::Type(ty) => format!("type {}", type_text(code, ty)),
        Constant::Fill { name, ty } => format!("${name}: {}", type_text(code, ty)),
        Constant::Embedded(index) => match code.embedded.get(*index as usize) {
            Some(file) => format!("embedded #{index} {:?}", file.path),
            None => format!("embedded #{index} (missing)"),
        },
        Constant::Selection { locale, selectors } => {
            let shown: Vec<String> = selectors
                .iter()
                .map(|(name, plural)| {
                    let kind = if *plural { "plural" } else { "exact" };
                    format!("${name} {kind}")
                })
                .collect();
            format!("select {locale} {}", shown.join(", "))
        }
        Constant::Format {
            name,
            locale,
            number,
        } => {
            let kind = if *number { "number" } else { "text" };
            format!("format ${name} {kind} {locale}")
        }
        Constant::Keys(keys) => {
            let shown: Vec<String> = keys
                .iter()
                .map(|key| match key {
                    Some(key) => format!("{key:?}"),
                    None => "*".to_string(),
                })
                .collect();
            format!("keys {}", shown.join(" "))
        }
    }
}

/// A type as Skate writes it.
pub fn type_text(code: &Code, ty: &TypeDesc) -> String {
    match ty {
        TypeDesc::Null => "null".to_string(),
        TypeDesc::Bool => "boolean".to_string(),
        TypeDesc::Timestamp => "Timestamp".to_string(),
        TypeDesc::Bytes => "bytes".to_string(),
        TypeDesc::Duration => "Duration".to_string(),
        TypeDesc::Secret(inner) => format!("Secret<{}>", type_text(code, inner)),
        // `integer` and `float` by the names Skate writes.
        TypeDesc::Int(crate::op::Width::S64) => "integer".to_string(),
        TypeDesc::Float(crate::op::Width::F64) => "float".to_string(),
        TypeDesc::Int(w) | TypeDesc::Float(w) => w.name().to_string(),
        TypeDesc::Decimal => "decimal".to_string(),
        TypeDesc::String => "string".to_string(),
        TypeDesc::StrLiteral(text) => format!("'{text}'"),
        TypeDesc::IntLiteral(value) => value.to_string(),
        TypeDesc::BoolLiteral(value) => value.to_string(),
        TypeDesc::Array(item) => format!("{}[]", type_text(code, item)),
        TypeDesc::Record { tag, args, .. } => {
            let layout = code.layouts.get(usize::from(tag.0));
            // A shape's layout is shared by every record with its field
            // names, so its types are the descriptor's own.
            if let Some(layout) = layout.filter(|l| !l.named && l.fields.len() == args.len()) {
                let fields: Vec<String> = layout
                    .fields
                    .iter()
                    .zip(args)
                    .map(|(field, ty)| {
                        let name = code
                            .fields
                            .get(usize::from(field.0))
                            .map_or("?", String::as_str);
                        format!("{name}: {}", type_text(code, ty))
                    })
                    .collect();
                return if fields.is_empty() {
                    "{}".to_string()
                } else {
                    format!("{{ {} }}", fields.join(", "))
                };
            }
            let name = layout.map_or("?".to_string(), |l| l.name.clone());
            if args.is_empty() {
                name
            } else {
                let args: Vec<String> = args.iter().map(|a| type_text(code, a)).collect();
                format!("{name}<{}>", args.join(", "))
            }
        }
        TypeDesc::Param(index) => format!("${index}"),
        TypeDesc::Union(members) => members
            .iter()
            .map(|t| type_text(code, t))
            .collect::<Vec<_>>()
            .join(" | "),
        TypeDesc::Map(k, v) => format!("Map<{}, {}>", type_text(code, k), type_text(code, v)),
        TypeDesc::Set(item) => format!("Set<{}>", type_text(code, item)),
        TypeDesc::Json => "Json".to_string(),
        TypeDesc::Void => "void".to_string(),
        TypeDesc::Never => "never".to_string(),
        TypeDesc::Result(value, error) => format!(
            "Result<{}, {}>",
            type_text(code, value),
            type_text(code, error)
        ),
        // A function value's parameters carry no names that matter, so
        // none are written.
        TypeDesc::Function(params, ret) => {
            let params: Vec<String> = params.iter().map(|p| type_text(code, p)).collect();
            format!("({}) => {}", params.join(", "), type_text(code, ret))
        }
        TypeDesc::Iterator(item) => format!("Iterator<{}>", type_text(code, item)),
        TypeDesc::Var(name) => name.clone(),
        TypeDesc::Type(ty) => format!("type {}", type_text(code, ty)),
        TypeDesc::Other(text) => text.clone(),
    }
}

/// A function's signature as the listing writes it, with its
/// parameters' and captures' names: `(order: Order) => string`, and
/// `; captures (total: integer)` after it for a lambda holding values.
pub fn signature_text(code: &Code, function: &Function) -> String {
    let name = |at: usize| {
        function
            .register_names
            .get(at)
            .filter(|n| !n.is_empty())
            .map_or_else(|| format!("r{at}"), String::clone)
    };
    let typed = |at: usize, ty: &TypeDesc| format!("{}: {}", name(at), type_text(code, ty));
    let signature = &function.signature;
    let params: Vec<String> = signature
        .params
        .iter()
        .enumerate()
        .map(|(at, ty)| typed(at, ty))
        .collect();
    let mut text = format!(
        "({}) => {}",
        params.join(", "),
        type_text(code, &signature.ret)
    );
    if !signature.captures.is_empty() {
        let captures: Vec<String> = signature
            .captures
            .iter()
            .enumerate()
            .map(|(at, ty)| typed(signature.params.len() + at, ty))
            .collect();
        let _ = write!(text, "; captures ({})", captures.join(", "));
    }
    text
}
