//! Compiles each project in `corpus/semantic/ok`: the result must pass
//! the verifier, and its disassembly is snapshotted.

use skate_compile::{Options, compile};
use skate_semantics::{Program, Project, analyze};

fn compiled(config: &std::path::Path, options: &Options) -> (Program, skate_bytecode::Code) {
    let project = Project::from_config(config).unwrap();
    let program = Program::load(&project).unwrap();
    let analysis = analyze(&program);
    let code = compile(&program, &analysis, options);
    (program, code)
}

fn project_files(program: &Program, code: &skate_bytecode::Code) -> impl Fn(u32) -> bool {
    let std: Vec<String> = program
        .infos
        .iter()
        .filter(|info| info.is_std)
        .map(|info| program.files.get(info.id).name.clone())
        .collect();
    let files = code.files.clone();
    move |file| !std.contains(&files[file as usize])
}

#[test]
fn ok_projects_compile_and_verify() {
    insta::glob!("../../../corpus/semantic/ok", "*/skate.toml", |config| {
        let (program, code) = compiled(config, &Options::default());
        if let Err(error) = skate_bytecode::verify(&code) {
            panic!("{error}\n\n{}", skate_bytecode::disassemble(&code));
        }
        let keep = project_files(&program, &code);
        insta::assert_snapshot!(skate_bytecode::disassemble_files(&code, &keep));
    });
}

/// Every kind of IR node appears in some project of the corpus, so the
/// snapshots above cover its emission. The matches are exhaustive: a new
/// kind of node fails to compile here until it's listed.
#[test]
fn the_corpus_covers_every_ir_node() {
    use skate_semantics::ir::{Block, Expr, ExprKind, Place, Stmt};
    use std::collections::BTreeSet;

    fn expr(e: &Expr, seen: &mut BTreeSet<String>) {
        let name = match &e.kind {
            ExprKind::Const(_) => "Const",
            ExprKind::Null => "Null",
            ExprKind::Local(_) => "Local",
            ExprKind::Global(_) => "Global",
            ExprKind::Function(_) => "Function",
            ExprKind::MakeRecord { .. } => "MakeRecord",
            ExprKind::GetField(..) => "GetField",
            ExprKind::MakeArray(_) => "MakeArray",
            ExprKind::MakeTuple(_) => "MakeTuple",
            ExprKind::Call { .. } => "Call",
            ExprKind::CallMutating { place, .. } => {
                place_kinds(place, seen);
                "CallMutating"
            }
            ExprKind::CallRequired { .. } => "CallRequired",
            ExprKind::CallHook { .. } => "CallHook",
            ExprKind::TypeArg(_) => "TypeArg",
            ExprKind::CallValue { .. } => "CallValue",
            ExprKind::MakeClosure { .. } => "MakeClosure",
            ExprKind::PrimOp(op, _) => {
                seen.insert(format!("PrimOp::{op:?}"));
                "PrimOp"
            }
            ExprKind::Coerce(_) => "Coerce",
            ExprKind::If(..) => "If",
            ExprKind::OrElse(..) => "OrElse",
            ExprKind::Block(block, _) => {
                stmts(block, seen);
                "Block"
            }
            ExprKind::Panic(_, None) => "Panic",
            ExprKind::Panic(_, Some(_)) => "PanicWithCause",
            ExprKind::TypeTest(..) => "TypeTest",
            ExprKind::Downcast(_) => "Downcast",
            ExprKind::MakeOk(_) => "MakeOk",
            ExprKind::MakeFailure(..) => "MakeFailure",
            ExprKind::IsFailure(_) => "IsFailure",
            ExprKind::UnwrapOk(_) => "UnwrapOk",
            ExprKind::UnwrapFailure(_) => "UnwrapFailure",
            ExprKind::Propagate(..) => "Propagate",
            ExprKind::ContinueTrace(..) => "ContinueTrace",
            ExprKind::Template(_) => "Template",
            ExprKind::Render(..) => "Render",
            ExprKind::Escape(..) => "Escape",
            ExprKind::Sql(..) => "Sql",
            ExprKind::Unreachable => "Unreachable",
            ExprKind::Error => "Error",
        };
        seen.insert(name.to_string());
        for child in children(e) {
            expr(child, seen);
        }
    }

    fn children(e: &Expr) -> Vec<&Expr> {
        match &e.kind {
            ExprKind::MakeRecord { fields: items, .. }
            | ExprKind::MakeArray(items)
            | ExprKind::MakeTuple(items)
            | ExprKind::Call { args: items, .. }
            | ExprKind::CallMutating { args: items, .. }
            | ExprKind::CallRequired { args: items, .. }
            | ExprKind::CallHook { args: items, .. }
            | ExprKind::MakeClosure {
                captures: items, ..
            }
            | ExprKind::PrimOp(_, items) => items.iter().collect(),
            ExprKind::CallValue { callee, args } => {
                let mut all = vec![&**callee];
                all.extend(args);
                all
            }
            ExprKind::GetField(v, _)
            | ExprKind::Coerce(v)
            | ExprKind::Panic(v, None)
            | ExprKind::TypeTest(v, _)
            | ExprKind::Downcast(v)
            | ExprKind::MakeOk(v)
            | ExprKind::MakeFailure(v, _)
            | ExprKind::IsFailure(v)
            | ExprKind::UnwrapOk(v)
            | ExprKind::UnwrapFailure(v)
            | ExprKind::Propagate(v, _)
            | ExprKind::Block(_, v) => vec![&**v],
            ExprKind::Panic(a, Some(b))
            | ExprKind::OrElse(a, b)
            | ExprKind::ContinueTrace(a, b) => {
                vec![&**a, &**b]
            }
            ExprKind::If(a, b, c) => vec![&**a, &**b, &**c],
            ExprKind::Template(parts) => parts
                .iter()
                .filter_map(|part| match part {
                    skate_semantics::ir::TemplatePart::Value(value) => Some(value),
                    _ => None,
                })
                .collect(),
            ExprKind::Render(template, values) => {
                let mut all = vec![&**template];
                all.extend(values.iter().map(|filling| &filling.value));
                all
            }
            _ => Vec::new(),
        }
    }

    fn place_kinds(place: &Place, seen: &mut BTreeSet<String>) {
        let name = match place {
            Place::Local(_) => "Place::Local",
            Place::Field(base, _) => {
                place_kinds(base, seen);
                "Place::Field"
            }
            Place::Index(base, _) => {
                place_kinds(base, seen);
                "Place::Index"
            }
        };
        seen.insert(name.to_string());
    }

    fn stmts(block: &Block, seen: &mut BTreeSet<String>) {
        for stmt in &block.stmts {
            let name = match stmt {
                Stmt::Let(_, e) | Stmt::Expr(e) => {
                    expr(e, seen);
                    if matches!(stmt, Stmt::Let(..)) {
                        "Let"
                    } else {
                        "Expr"
                    }
                }
                Stmt::Assign(place, e) => {
                    place_kinds(place, seen);
                    expr(e, seen);
                    "Assign"
                }
                Stmt::If(c, a, b) => {
                    expr(c, seen);
                    stmts(a, seen);
                    stmts(b, seen);
                    "If"
                }
                Stmt::Loop(body) => {
                    stmts(body, seen);
                    "Loop"
                }
                Stmt::Break => "Break",
                Stmt::Continue => "Continue",
                Stmt::Return(e) => {
                    if let Some(e) = e {
                        expr(e, seen);
                    }
                    "Return"
                }
            };
            seen.insert(name.to_string());
        }
    }

    let mut seen = BTreeSet::new();
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/semantic/ok");
    for entry in std::fs::read_dir(corpus).unwrap() {
        let config = entry.unwrap().path().join("skate.toml");
        let project = Project::from_config(&config).unwrap();
        let program = Program::load(&project).unwrap();
        let analysis = analyze(&program);
        for function in &analysis.module.functions {
            if !program.info(function.file).is_std && !function.poisoned {
                stmts(&function.body, &mut seen);
            }
        }
    }
    let mut missing = Vec::new();
    for name in [
        "Const",
        "Null",
        "Local",
        "Global",
        "Function",
        "MakeRecord",
        "GetField",
        "MakeArray",
        "MakeTuple",
        "Call",
        "CallMutating",
        "CallRequired",
        "CallHook",
        "TypeArg",
        "CallValue",
        "MakeClosure",
        "PrimOp",
        "Coerce",
        "If",
        "OrElse",
        "Block",
        "Panic",
        "PanicWithCause",
        "TypeTest",
        "Downcast",
        "MakeOk",
        "MakeFailure",
        "IsFailure",
        "UnwrapOk",
        "UnwrapFailure",
        "Propagate",
        "ContinueTrace",
        "Template",
        "Render",
        "Unreachable",
        "Let",
        "Assign",
        "Expr",
        "Loop",
        "Break",
        "Continue",
        "Return",
        "Place::Local",
        "Place::Field",
        "Place::Index",
    ] {
        if !seen.contains(name) {
            missing.push(name.to_string());
        }
    }
    for op in [
        "Add",
        "Subtract",
        "Multiply",
        "Divide",
        "Remainder",
        "Negate",
        "Less",
        "LessEqual",
        "Greater",
        "GreaterEqual",
        "Equal",
        "NotEqual",
        "And",
        "Or",
        "Convert",
        "MapFromRecord",
        "MapFromPairs",
        "SetFrom",
        "Get",
        "Length",
        "Element",
        "Iterate",
        "IteratorDone",
        "IteratorNext",
    ] {
        if !seen.contains(&format!("PrimOp::{op}")) {
            missing.push(format!("PrimOp::{op}"));
        }
    }
    assert!(
        missing.is_empty(),
        "not in any unpoisoned function of the ok corpus: {missing:?}"
    );
}

/// The instructions of one function in the `moves` project.
fn function_ops(code: &skate_bytecode::Code, name: &str) -> Vec<skate_bytecode::Op> {
    code.functions
        .iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("no function {name}"))
        .ops
        .clone()
}

fn moves_project(options: &Options) -> skate_bytecode::Code {
    let config = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/semantic/ok/moves/skate.toml");
    compiled(&config, options).1
}

#[test]
fn values_move_at_their_last_use() {
    use skate_bytecode::{Op, Reg};
    let code = moves_project(&Options::default());
    // Parameter `items` is r0, `kept` r1.
    assert!(function_ops(&code, "handOff").contains(&Op::Move {
        d: Reg(1),
        a: Reg(0)
    }));
    assert!(function_ops(&code, "keep").contains(&Op::Copy {
        d: Reg(1),
        a: Reg(0)
    }));
    // `word` (r0) is copied into the array literal inside the loop.
    let repeated = function_ops(&code, "repeated");
    assert!(
        !repeated
            .iter()
            .any(|op| matches!(op, Op::Move { a: Reg(0), .. }))
    );
    assert!(
        repeated
            .iter()
            .any(|op| matches!(op, Op::Copy { a: Reg(0), .. }))
    );
}

#[test]
fn moves_can_be_turned_off() {
    use skate_bytecode::{Op, Reg};
    let code = moves_project(&Options { moves: false });
    assert!(function_ops(&code, "handOff").contains(&Op::Copy {
        d: Reg(1),
        a: Reg(0)
    }));
}
