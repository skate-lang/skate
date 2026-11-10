//! `@skate.log`: what a program tells whoever runs it.
//!
//! `log(level, message)` writes one entry through the run's logging: the
//! server's log under `skate serve`, with the request's reference, or a
//! test's captured entries under `skate test` (see [`Vm::log`]).

use skate_log::Level;
use skate_vm::{Args, Trap, Value, Vm};

use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[("@skate.log.log", log)];

fn log(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let level = match vm.arg(args, 0).as_str() {
        "debug" => Level::Debug,
        "info" => Level::Info,
        "warning" => Level::Warning,
        "error" => Level::Error,
        other => return Err(wrong(&format!("`{other}` isn't a `Level`"))),
    };
    let message = vm.arg(args, 1).as_str().to_string();
    vm.log(level, &message);
    Ok(Value::Null)
}
