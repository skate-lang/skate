//! What a program can reach, read from its bytecode: the same walk as
//! `skate_semantics::reach` over the intermediate representation, for a `.sk8r`,
//! which has no intermediate representation to read it from. The roots are the
//! project's own functions (outside `@skate`); from each, every function
//! an instruction calls, makes a closure of, or reaches through a
//! top-level constant. A call through a requirement or a hook keeps
//! every function in its table, since which one runs is decided by a
//! value's type, and `Error`'s `message` is always kept, since the
//! runtime calls it to report a failure that stops a run.

use crate::code::Code;
use crate::op::{FunctionId, Operand};

/// For each function, whether the program can reach it.
pub fn reachable(code: &Code) -> Vec<bool> {
    let mut reached = vec![false; code.functions.len()];
    let mut pending = Vec::new();
    let mut reach = |id: FunctionId, pending: &mut Vec<FunctionId>| {
        if let Some(seen) = reached.get_mut(id.0 as usize)
            && !std::mem::replace(seen, true)
        {
            pending.push(id);
        }
    };
    for (i, function) in code.functions.iter().enumerate() {
        if !function.symbol.starts_with('@') {
            reach(FunctionId(i as u32), &mut pending);
        }
    }
    if let Some(message) = code.errors.message
        && let Some(dispatch) = code.requirements.get(usize::from(message.0))
    {
        for &(_, function) in &dispatch.table {
            reach(function, &mut pending);
        }
    }
    while let Some(id) = pending.pop() {
        for op in &code.function(id).ops {
            for (_, operand) in op.operands() {
                match operand {
                    Operand::Function(function) => reach(function, &mut pending),
                    Operand::Global(global) => {
                        if let Some(global) = code.globals.get(global.0 as usize) {
                            reach(global.init, &mut pending);
                        }
                    }
                    Operand::Requirement(requirement) => {
                        if let Some(dispatch) = code.requirements.get(usize::from(requirement.0)) {
                            for &(_, function) in &dispatch.table {
                                reach(function, &mut pending);
                            }
                        }
                    }
                    Operand::Hook(hook) => {
                        if let Some(table) = code.hooks.get(usize::from(hook.0)) {
                            for &(_, function) in &table.table {
                                reach(function, &mut pending);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    reached
}
