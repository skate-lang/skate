//! `@skate.secret`: `Secret.create` and `reveal`. A secret is its own kind of
//! value at runtime, so everything that shows values (logs, error pages,
//! test failures) can tell it apart and show `[redacted]`.

use skate_vm::{Args, Trap, Value, Vm};

use crate::Natives;

pub(crate) const NATIVES: Natives = &[
    ("@skate.secret.Secret.create", create),
    ("@skate.secret.Secret.reveal", reveal),
];

fn create(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::secret(vm.arg(args, 0).clone()))
}

fn reveal(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(revealed(vm.arg(args, 0)))
}

/// What a secret holds, for the natives that take one (`hashPassword`,
/// `computeHmac`, keys); any other value is itself.
pub(crate) fn revealed(value: &Value) -> Value {
    match value {
        Value::Secret(inner) => inner.0.clone(),
        other => other.clone(),
    }
}
