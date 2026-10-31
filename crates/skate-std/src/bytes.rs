//! `@skate.bytes`: the `self` functions of `bytes`. The conversions
//! `bytes(text)` and `string(data)` are the language's own, in
//! `skate-vm`'s builtins, since they are conversions rather than members.

use skate_vm::{Args, Trap, Value, Vm};

use crate::{Natives, panic};

pub(crate) const NATIVES: Natives = &[("@skate.bytes.bytes.length", length)];

/// The bytes a `bytes` argument holds.
fn data(vm: &Vm<'_>, args: Args) -> Result<Vec<u8>, Trap> {
    match vm.arg(args, 0) {
        Value::Bytes(data) => Ok(data.to_vec()),
        _ => Err(panic("a `bytes` function was given something else")),
    }
}

fn length(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let data = data(vm, args)?;
    Ok(Value::Int(
        i64::try_from(data.len()).expect("fewer than 2^63 bytes"),
    ))
}
