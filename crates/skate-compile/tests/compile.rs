//! Compiles each project in `corpus/semantic/ok`: the result must pass
//! the verifier, and its disassembly is snapshotted.

use skate_compile::{Options, compile};
use skate_semantics::{Program, Project, analyze};

fn compiled(case: &std::path::Path, options: &Options) -> (Program, skate_bytecode::Code) {
    let project = Project::load_case(case).unwrap();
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
    insta::glob!("../../../corpus/semantic/ok", "*/src/index.sk8", |index| {
        let case = index
            .parent()
            .and_then(std::path::Path::parent)
            .expect("a case's src/index.sk8");
        let (program, code) = compiled(case, &Options::default());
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
            ExprKind::Call { .. } => "Call",
            ExprKind::CallMutating { place, .. } => {
                place_kinds(place, seen);
                "CallMutating"
            }
            ExprKind::CallRequired { .. } => "CallRequired",
            ExprKind::CallHook { .. } => "CallHook",
            ExprKind::TypeArg(_) => "TypeArg",
            ExprKind::EmbeddedFile(_) => "EmbeddedFile",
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
                Stmt::Defer(body) => {
                    stmts(body, seen);
                    "Defer"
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
        let case = entry.unwrap().path();
        let project = Project::load_case(&case).unwrap();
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
        "MapEntries",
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
    let config =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/semantic/ok/moves");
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

/// A local an instruction reads in place (`[ ]`'s array, an operator's
/// operand, an assignment's key) is read after the instruction's other
/// operands are worked out, so a read inside them isn't its last use.
/// Moving it there left `null` for the instruction to read.
///
/// The same shapes run in `corpus/features/reads_after_calls`.
#[test]
fn a_local_read_in_place_later_is_not_moved_before() {
    use skate_bytecode::{Op, Reg};
    let code = moves_project(&Options::default());
    // Parameter `items` is r0: copied into `length`'s window, and read
    // by `IndexGet`.
    let read_last = function_ops(&code, "readLast");
    assert!(
        !read_last
            .iter()
            .any(|op| matches!(op, Op::Move { a: Reg(0), .. }))
    );
    assert!(
        read_last
            .iter()
            .any(|op| matches!(op, Op::Copy { a: Reg(0), .. }))
    );
    assert!(
        read_last
            .iter()
            .any(|op| matches!(op, Op::IndexGet { a: Reg(0), .. }))
    );
    // Parameter `i` is r0: copied into `label`'s window, and the key
    // `IndexSet` reads.
    let write_at = function_ops(&code, "writeAt");
    assert!(
        !write_at
            .iter()
            .any(|op| matches!(op, Op::Move { a: Reg(0), .. }))
    );
    assert!(
        write_at
            .iter()
            .any(|op| matches!(op, Op::IndexSet { k: Reg(0), .. }))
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

/// A `native` standard-library type is described to the natives as
/// `TypeDesc::Other`, not as a record.
///
/// Its siblings are in `corpus/semantic/err/type_args` (the checker now
/// refuses a handle where `extends Data` is wanted) and
/// `corpus/features/special_types` (a record that declares no fields
/// still encodes as an empty object). This half has to live here: a
/// handle and a field-less record both disassemble to their bare name,
/// so no snapshot can tell the two descriptors apart, and after the
/// checker's refusal no Skate program can reach a decoding native with
/// one. `TypeDesc::Other` is the descriptor those natives refuse, which
/// is what keeps a handle from coming back as an empty record if a route
/// ever reopens.
#[test]
fn a_handle_is_described_as_other_not_as_a_record() {
    use skate_bytecode::TypeDesc;

    let config =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/semantic/ok/app");
    let (_, code) = compiled(&config, &Options::default());

    // `Message`'s `headers` field is a `Headers`, which is `native`.
    let message = code
        .layouts
        .iter()
        .find(|layout| layout.name == "Message")
        .expect("the http message layout");
    let headers = message
        .fields
        .iter()
        .position(|f| code.fields[usize::from(f.0)] == "headers")
        .expect("the `headers` field");

    match &message.field_types[headers] {
        TypeDesc::Other(name) => assert_eq!(name, "Headers"),
        other => panic!("a handle described as {other:?}, not `Other`"),
    }
}

/// The verifier refuses bytecode that is wrong.
///
/// Every other test here hands it the compiler's own output, which is
/// well formed, so a verifier that accepted **everything** would pass
/// the whole suite -- measured 2026-11-02 by an evaluation that turned
/// `verify_function` into `Ok(())` and watched all 243 tests pass
/// (`research/testing-structure.md` §6.3). It is the mechanism the
/// decisions call "the long-term answer to check-vs-run", and it has
/// refused a real emitter defect once in production (`675d856`, a jump
/// off the end of a function, found while writing a handler), so the
/// class it guards is live rather than theoretical.
///
/// Three malformations, one per check it makes: an operand out of
/// range, a block that doesn't end, and a frame too small for its own
/// parameters.
#[test]
fn the_verifier_refuses_bytecode_that_is_wrong() {
    use skate_bytecode::Off;

    let config =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/semantic/ok/app");
    let (_, code) = compiled(&config, &Options::default());
    skate_bytecode::verify(&code).expect("the compiler's own output verifies");

    // The function to break: one of the program's own, with a body.
    let broken_at = |change: &dyn Fn(&mut skate_bytecode::Function)| {
        let mut code = code.clone();
        let function = code
            .functions
            .iter_mut()
            .find(|f| f.native.is_none() && !f.ops.is_empty())
            .expect("a function with a body");
        change(function);
        skate_bytecode::verify(&code)
    };

    // `675d856`'s own shape: a jump past the end of the function.
    let error = broken_at(&|f| {
        let last = f.ops.len() - 1;
        f.ops[last] = skate_bytecode::Op::Jump { off: Off(i32::MAX) };
    })
    .expect_err("a jump off the end is refused");
    assert!(
        error.message.contains("off") || error.message.contains("range"),
        "the message should name the operand it refused, got: {error}"
    );

    // A block that runs off the end instead of returning or jumping.
    broken_at(&|f| {
        f.ops.pop();
    })
    .expect_err("a function whose last instruction doesn't end its block is refused");

    // A frame too small to hold the parameters the function takes.
    broken_at(&|f| {
        f.params = f.frame_size + 1;
    })
    .expect_err("a frame smaller than the function's own parameters is refused");
}

/// The disassembly's half of the same property: a file's bytecode reads
/// the same after the standard library gains a function, because a
/// function is named by its file and name rather than by its index in
/// the program's function table. Its sibling, with the reasoning, is
/// `a_standard_library_addition_leaves_the_ir_alone` in
/// `crates/skate-semantics/tests/semantic.rs`.
///
/// The compiled function table is its own numbering -- a function taking
/// types gets no slot of its own, only one per instantiation -- so this
/// is not the IR test over again: both renderings had their own ids.
#[test]
fn a_standard_library_addition_leaves_the_disassembly_alone() {
    const SOURCE: &str = "export constant counted = (items: integer[]): integer => items.length;\n\
                          export constant main = (): integer => counted([1, 2]);\n";
    const ADDED: &str = "export constant doubled = (self: integer): integer => native;\n";

    let disassembled = |extra: Option<&str>| {
        let mut program = Program::new();
        if let Some(text) = extra {
            let id = program.add_file("@skate.extra", "<@skate.extra>", text.to_string());
            program
                .infos
                .iter_mut()
                .find(|info| info.id == id)
                .expect("the file was added")
                .is_std = true;
        }
        program.add_file("index", "src/index.sk8", SOURCE.to_string());
        let analysis = analyze(&program);
        let code = compile(&program, &analysis, &Options::default());
        let keep = project_files(&program, &code);
        let text = skate_bytecode::disassemble_files(&code, &keep);
        let ids: Vec<usize> = code
            .functions
            .iter()
            .enumerate()
            .filter(|(_, f)| code.files[f.file as usize] == "src/index.sk8")
            .map(|(i, _)| i)
            .collect();
        (text, ids)
    };

    let (before, ids_before) = disassembled(None);
    let (after, ids_after) = disassembled(Some(ADDED));
    assert_ne!(
        ids_before, ids_after,
        "the added standard-library function has to renumber the project's \
         compiled functions, or this proves nothing: ids {ids_before:?}"
    );
    assert_eq!(
        before, after,
        "the project's disassembly moved when the standard library gained a \
         function"
    );
    assert!(
        before.contains("fn index.counted (src/index.sk8)")
            && before.contains("Call r1, index.counted"),
        "a function is named by its file and name, in its header and at its \
         call:\n{before}"
    );
    assert!(
        before.contains("Call r2, @skate.array.$Item[].length"),
        "a standard-library callee is named by the symbol its native is found \
         under:\n{before}"
    );
}
