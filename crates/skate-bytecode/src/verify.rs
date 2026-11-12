//! The verifier: checks a compiled program once, when it's loaded, so
//! the VM can trust every operand. A failure is a compiler bug, reported
//! with the function and the instruction.

use crate::code::{Code, Function};
use crate::op::{Op, Operand, Reg, SlotId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyError {
    pub function: String,
    pub pc: usize,
    pub message: String,
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "compiler bug in `{}` at instruction {}: {}",
            self.function, self.pc, self.message
        )
    }
}

pub fn verify(code: &Code) -> Result<(), VerifyError> {
    for function in &code.functions {
        verify_function(code, function)?;
    }
    for global in &code.globals {
        if global.init.0 as usize >= code.functions.len() {
            return Err(VerifyError {
                function: global.name.clone(),
                pc: 0,
                message: "the initialiser doesn't exist".to_string(),
            });
        }
    }
    Ok(())
}

fn verify_function(code: &Code, function: &Function) -> Result<(), VerifyError> {
    let fail = |pc: usize, message: String| VerifyError {
        function: function.name.clone(),
        pc,
        message,
    };
    if function.native.is_some() {
        return Ok(());
    }
    if u32::from(function.params) + u32::from(function.captures) > u32::from(function.frame_size) {
        return Err(fail(
            0,
            "the frame is smaller than its parameters and captures".to_string(),
        ));
    }
    let len = function.ops.len();
    match function.ops.last() {
        Some(op) if op.ends_block() => {}
        _ => {
            return Err(fail(
                len,
                "the last instruction can fall off the end".to_string(),
            ));
        }
    }
    let frame = u32::from(function.frame_size);
    for (pc, op) in function.ops.iter().enumerate() {
        for (name, operand) in op.operands() {
            let ok = match operand {
                Operand::Reg(Reg(r)) => u32::from(r) < frame,
                Operand::Const(k) => match code.constant(function, k.0) {
                    Some(crate::Constant::Embedded(i)) => (*i as usize) < code.embedded.len(),
                    Some(_) => true,
                    None => false,
                },
                Operand::Jump(off) => {
                    let target = pc as i64 + 1 + i64::from(off.0);
                    (0..len as i64).contains(&target)
                }
                Operand::Function(f) => (f.0 as usize) < code.functions.len(),
                Operand::Global(g) => (g.0 as usize) < code.globals.len(),
                Operand::Tag(t) => usize::from(t.0) < code.layouts.len(),
                Operand::Field(f) => usize::from(f.0) < code.fields.len(),
                Operand::Site(s) => code.site(function, s.0).is_some(),
                Operand::Native(n) => usize::from(n.0) < code.natives.len(),
                Operand::Requirement(r) => usize::from(r.0) < code.requirements.len(),
                Operand::Hook(h) => usize::from(h.0) < code.hooks.len(),
                Operand::Slot(s) => s == SlotId::NONE || usize::from(s.0) < code.slots.len(),
                Operand::Capture(c) => c.0 < function.captures,
                _ => true,
            };
            if !ok {
                return Err(fail(
                    pc,
                    format!("operand `{name}` of {} is out of range", op.name()),
                ));
            }
        }
        if let Some((base, count)) = window(code, op)
            && u32::from(base) + u32::from(count) > frame
        {
            return Err(fail(
                pc,
                format!("the window of {} runs past the frame", op.name()),
            ));
        }
    }
    Ok(())
}

/// The registers an instruction reads or writes as a block.
fn window(code: &Code, op: &Op) -> Option<(u16, u16)> {
    let callee = |f: crate::op::FunctionId| code.functions.get(f.0 as usize);
    match *op {
        Op::MakeRecord { t, base, .. } => {
            let fields = code.layouts.get(usize::from(t.0))?.fields.len();
            Some((base.0, fields as u16))
        }
        Op::MakeArray { base, count, .. }
        | Op::CallNative { base, count, .. }
        | Op::CallClosure { base, count, .. }
        | Op::CallRequired { base, count, .. }
        | Op::CallHook { base, count, .. } => Some((base.0, count.0.max(1))),
        Op::MakeClosure { base, f } => Some((base.0, 1 + callee(f)?.captures)),
        Op::Call { base, f } => {
            let callee = callee(f)?;
            let results = if callee.mutable_self { 2 } else { 1 };
            Some((base.0, callee.params.max(results)))
        }
        _ => None,
    }
}
