//! `@skate.embed`'s natives. The checker turns every call to `embedFile`
//! into the embedded file itself, and every call to `embedFiles` into
//! the array of its files, read when the program was compiled, and
//! refuses either used any other way, so those bodies never run.
//! `makeHashedPath` is `toHashedPath`'s path.

use skate_route::files::make_hashed_path;
use skate_vm::{Args, Trap, Value, Vm};

use crate::{Natives, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.embed.embedFile", embed_file),
    ("@skate.embed.embedFiles", embed_files),
    ("@skate.embed.makeHashedPath", make_hashed_path_native),
];

/// `makeHashedPath(prefix, name, hash)`: `prefix`, then `name` with the
/// first 12 hex digits of `hash` before its extension. A prefix or name
/// that can't make a route's path panics, saying what to write, as
/// `skate check` says of a literal prefix or a file it can trace.
fn make_hashed_path_native(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let prefix = vm.arg(args, 0).as_str().to_string();
    let name = vm.arg(args, 1).as_str().to_string();
    let Value::Bytes(hash) = vm.arg(args, 2) else {
        return Err(wrong(
            "`makeHashedPath` was given a hash that isn't `bytes`",
        ));
    };
    match make_hashed_path(&prefix, &name, hash) {
        Ok(path) => Ok(Value::str(path)),
        Err(problem) => {
            let (_, help) = problem.describe(&prefix, &name);
            Err(panic(format!(
                "{}; {help}",
                problem.headline(&prefix, &name)
            )))
        }
    }
}

fn embed_file(_: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
    Err(wrong("`embedFile` was called while the program ran"))
}

fn embed_files(_: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
    Err(wrong("`embedFiles` was called while the program ran"))
}
