//! The names the IR and the bytecode renderings call a function by.
//!
//! A `FunctionId` is an index into one program's function table, and the
//! standard library's functions come first, so adding one to the
//! standard library renumbered every function after it: the id in
//! `call f142(…)` says nothing about which function is called and
//! changes when a neighbour is added. A symbol is built from the
//! function's own file and name instead -- `@skate.array.$Item[].length`,
//! `index.Circle.label` -- so nothing in it is an index into the
//! program, and a rendering of one file stays put when another file
//! gains a function.
//!
//! It is the same string the compiler looks a `native` body up by
//! (`@skate.http.Response.setJson`), so a native's symbol and its symbol
//! in a rendering are one name.

use std::collections::HashMap;

use crate::{Analysis, DefKind, Program};

/// Fills in [`crate::ir::Module::symbols`], one per function, in the
/// order of `module.functions`.
pub(crate) fn assign(program: &Program, analysis: &mut Analysis) {
    let mut symbols: Vec<String> = Vec::with_capacity(analysis.module.functions.len());
    // Two functions can still reach one symbol -- a lambda in each of
    // two `self` functions of the same name is `label#1` both times --
    // and a rendering that cannot tell two functions apart is worse
    // than one with an opaque id. The ordinal distinguishing them is the
    // count of earlier functions with the same symbol, which is an index
    // among that file's own functions and so doesn't move when another
    // file grows.
    let mut seen: HashMap<String, u32> = HashMap::new();
    for function in &analysis.module.functions {
        let module = &program.info(function.file).module;
        let name = match function.def.map(|id| analysis.def(id)) {
            // A `self` function's name is declared once per type, so the
            // type is part of what names it. `Type.name` is already the
            // name an associated declaration is collected under.
            Some(def) => match &def.kind {
                DefKind::SelfFunction { type_name, .. } => format!("{type_name}.{}", def.name),
                _ => def.name.clone(),
            },
            // A lambda, a default-argument initialiser or a test file's
            // top level: no declaration of its own, and a name already
            // qualified by the function it sits in (`main#1`).
            None => function.name.clone(),
        };
        let base = format!("{module}.{name}");
        let count = seen.entry(base.clone()).or_insert(0);
        *count += 1;
        symbols.push(if *count == 1 {
            base
        } else {
            format!("{base}~{count}")
        });
    }
    analysis.module.symbols = symbols;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Block, Function, FunctionId};
    use skate_diagnostics::FileId;

    /// A symbol two functions would share gets an ordinal, so the
    /// rendering still tells them apart. Reached by a lambda in each of
    /// two `self` functions of one name, which no corpus project has
    /// yet; the ordinal is this pass's only part no snapshot covers.
    #[test]
    fn functions_that_would_share_a_symbol_are_numbered() {
        let program = Program::new();
        let file = program.infos[0].id;
        let mut analysis = Analysis::default();
        for _ in 0..3 {
            analysis.module.functions.push(bare("label#1", file));
        }
        analysis.module.functions.push(bare("other", file));
        assign(&program, &mut analysis);
        let module = &program.infos[0].module;
        assert_eq!(
            analysis.module.symbols,
            [
                format!("{module}.label#1"),
                format!("{module}.label#1~2"),
                format!("{module}.label#1~3"),
                format!("{module}.other"),
            ],
            "the first keeps the plain symbol and each later one is numbered"
        );
        assert_eq!(
            analysis.module.symbol(FunctionId(1)),
            format!("{module}.label#1~2"),
            "a function's symbol is read by its id"
        );
    }

    fn bare(name: &str, file: FileId) -> Function {
        Function {
            name: name.to_string(),
            file,
            def: None,
            params: Vec::new(),
            locals: Vec::new(),
            captures: Vec::new(),
            ret: crate::types::Types::new().void,
            body: Block::default(),
            native: false,
            poisoned: false,
        }
    }
}
