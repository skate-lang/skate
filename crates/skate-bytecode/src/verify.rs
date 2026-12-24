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

/// Checks the structure: every operand in range, every window inside
/// its frame, and every call passing as many arguments as its callee's
/// signature takes. What the values' types are is left to a checked run
/// (the VM's `Limits::checked`).
pub fn verify(code: &Code) -> Result<(), VerifyError> {
    for function in &code.functions {
        verify_signature(code, function)?;
    }
    for function in &code.functions {
        verify_function(code, function)?;
    }
    for global in &code.globals {
        let fail = |message: &str| VerifyError {
            function: global.name.clone(),
            pc: 0,
            message: message.to_string(),
        };
        let Some(init) = code.functions.get(global.init.0 as usize) else {
            return Err(fail("the initialiser doesn't exist"));
        };
        if init.params != 0 {
            return Err(fail("the initialiser takes parameters"));
        }
    }
    Ok(())
}

/// A function's signature agrees with what its calls read: as many
/// parameter and capture types as it takes, and a native's the same as
/// the native table's.
fn verify_signature(code: &Code, function: &Function) -> Result<(), VerifyError> {
    let fail = |message: String| VerifyError {
        function: function.name.clone(),
        pc: 0,
        message,
    };
    let signature = &function.signature;
    if signature.params.len() != usize::from(function.params) {
        return Err(fail(format!(
            "it takes {} parameters, but its signature has {}",
            function.params,
            signature.params.len()
        )));
    }
    if signature.captures.len() != usize::from(function.captures) {
        return Err(fail(format!(
            "it holds {} captures, but its signature has {}",
            function.captures,
            signature.captures.len()
        )));
    }
    if let Some(native) = function.native {
        let Some(entry) = code.natives.get(usize::from(native)) else {
            return Err(fail(format!("native #{native} doesn't exist")));
        };
        if entry.signature != *signature {
            return Err(fail(format!(
                "its signature isn't the one of `{}`, the native it runs",
                entry.name
            )));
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
    // A native has no instructions: its signature is all there is.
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
        if let Some(message) = arity_mismatch(code, op) {
            return Err(fail(pc, message));
        }
    }
    Ok(())
}

/// Why a call passes a number of arguments its callee's signature
/// doesn't take, if it does. A `Call` passes exactly its callee's
/// parameters, which `verify_signature` checks against the signature;
/// a `CallClosure`'s callee is a value, known only with register types.
fn arity_mismatch(code: &Code, op: &Op) -> Option<String> {
    let wrong = |callee: &str, takes: usize, count: u16| {
        let arguments = if count == 1 { "argument" } else { "arguments" };
        format!(
            "{} passes {count} {arguments} to `{callee}`, whose signature takes {takes}",
            op.name()
        )
    };
    match *op {
        Op::CallNative { n, count, .. } => {
            let native = code.natives.get(usize::from(n.0))?;
            let takes = native.signature.params.len();
            (takes != usize::from(count.0)).then(|| wrong(&native.name, takes, count.0))
        }
        // Every function a requirement or a hook dispatches to is
        // called with the same arguments.
        Op::CallRequired { req, count, .. } => {
            let table = &code.requirements.get(usize::from(req.0))?.table;
            table.iter().find_map(|(_, f)| {
                let callee = code.functions.get(f.0 as usize)?;
                (callee.params != count.0)
                    .then(|| wrong(&callee.name, usize::from(callee.params), count.0))
            })
        }
        Op::CallHook { hook, count, .. } => {
            let table = &code.hooks.get(usize::from(hook.0))?.table;
            table.iter().find_map(|(_, f)| {
                let callee = code.functions.get(f.0 as usize)?;
                (callee.params != count.0)
                    .then(|| wrong(&callee.name, usize::from(callee.params), count.0))
            })
        }
        _ => None,
    }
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

// describes: "tools/build"
#[cfg(test)]
mod tests {
    //! No Skate program can reach these: the compiler emits every call
    //! with its callee's arity. So each test builds the bytecode itself,
    //! the way a corrupted or hand-written file could.

    use super::*;
    use crate::code::{Dispatch, Native, Signature};
    use crate::op::{Count, FunctionId, NativeId, RequirementId, Tag};
    use crate::{Layout, TypeDesc};

    fn signature(params: usize) -> Signature {
        Signature {
            params: vec![TypeDesc::String; params],
            captures: Vec::new(),
            ret: TypeDesc::String,
        }
    }

    fn function(name: &str, params: u16, ops: Vec<Op>) -> Function {
        Function {
            name: name.to_string(),
            symbol: name.to_string(),
            file: 0,
            params,
            captures: 0,
            frame_size: 4,
            signature: signature(usize::from(params)),
            mutable_self: false,
            ops,
            source_map: Vec::new(),
            consts: 0..0,
            sites: 0..0,
            native: None,
            not_compiled: false,
            register_names: Vec::new(),
        }
    }

    /// A program whose `main` calls the native `join`, which takes two
    /// arguments, with `count` of them.
    fn calling_a_native_with(count: u16) -> Code {
        let call = Op::CallNative {
            base: Reg(0),
            n: NativeId(0),
            count: Count(count),
        };
        Code {
            functions: vec![function("main", 0, vec![call, Op::Return { r: Reg(0) }])],
            natives: vec![Native {
                name: "join".to_string(),
                signature: signature(2),
            }],
            ..Code::default()
        }
    }

    #[test]
    fn a_native_called_with_its_arity_verifies() {
        assert_eq!(verify(&calling_a_native_with(2)), Ok(()));
    }

    #[test]
    fn a_native_called_with_too_few_arguments_is_refused() {
        let error = verify(&calling_a_native_with(1)).unwrap_err();
        assert_eq!(error.function, "main");
        assert_eq!(error.pc, 0);
        assert_eq!(
            error.message,
            "CallNative passes 1 argument to `join`, whose signature takes 2"
        );
    }

    #[test]
    fn a_native_called_with_too_many_arguments_is_refused() {
        let error = verify(&calling_a_native_with(3)).unwrap_err();
        assert!(error.message.contains("passes 3 arguments"), "{error}");
    }

    /// A function's parameter count is what a `Call` passes, so one its
    /// signature disagrees with is a call of the wrong arity.
    #[test]
    fn a_function_whose_signature_disagrees_with_its_arity_is_refused() {
        let mut greet = function("greet", 1, vec![Op::Return { r: Reg(0) }]);
        greet.signature = signature(2);
        let code = Code {
            functions: vec![greet],
            ..Code::default()
        };
        let error = verify(&code).unwrap_err();
        assert_eq!(error.function, "greet");
        assert_eq!(
            error.message,
            "it takes 1 parameters, but its signature has 2"
        );
    }

    /// A native's function runs the native, so the two signatures are
    /// one; a function claiming another is refused.
    #[test]
    fn a_native_function_with_another_signature_is_refused() {
        let mut join = function("join", 2, Vec::new());
        join.native = Some(0);
        let native = |ret| Native {
            name: "join".to_string(),
            signature: Signature {
                ret,
                ..signature(2)
            },
        };
        let mut code = Code {
            functions: vec![join],
            natives: vec![native(TypeDesc::String)],
            ..Code::default()
        };
        assert_eq!(verify(&code), Ok(()));
        code.natives = vec![native(TypeDesc::Bool)];
        let error = verify(&code).unwrap_err();
        assert_eq!(
            error.message,
            "its signature isn't the one of `join`, the native it runs"
        );
    }

    /// Every function a requirement dispatches to is called with the
    /// requirement's arguments, so one taking another number is
    /// refused, though the receiver's type would pick it only sometimes.
    #[test]
    fn a_requirement_with_a_function_of_another_arity_is_refused() {
        let call = Op::CallRequired {
            base: Reg(0),
            req: RequirementId(0),
            count: Count(1),
        };
        let layout = |name: &str, tag: u16| Layout {
            name: name.to_string(),
            fields: Vec::new(),
            ancestors: vec![Tag(tag)],
            field_types: Vec::new(),
            named: true,
            opaque: None,
            field_setters: Vec::new(),
            defaults: Vec::new(),
        };
        let mut code = Code {
            functions: vec![
                function("main", 1, vec![call, Op::Return { r: Reg(0) }]),
                function("Circle.label", 1, vec![Op::Return { r: Reg(0) }]),
                function("Square.label", 1, vec![Op::Return { r: Reg(0) }]),
            ],
            layouts: vec![layout("Circle", 0), layout("Square", 1)],
            requirements: vec![Dispatch {
                name: "label".to_string(),
                table: vec![(Tag(0), FunctionId(1)), (Tag(1), FunctionId(2))],
            }],
            ..Code::default()
        };
        assert_eq!(verify(&code), Ok(()));
        code.functions[2] = function("Square.label", 2, vec![Op::Return { r: Reg(0) }]);
        let error = verify(&code).unwrap_err();
        assert_eq!(
            error.message,
            "CallRequired passes 1 argument to `Square.label`, whose signature takes 2"
        );
    }
}
