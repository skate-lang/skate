//! `@skate.embed`'s natives. The checker turns every call to `embedFile`
//! into the embedded file itself, and every call to `embedFiles` into
//! the array of its files, read when the program was compiled, and
//! refuses either used any other way, so these bodies never run.

use skate_vm::{Args, Trap, Value, Vm};

use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.embed.embedFile", embed_file),
    ("@skate.embed.embedFiles", embed_files),
];

fn embed_file(_: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
    Err(wrong("`embedFile` was called while the program ran"))
}

fn embed_files(_: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
    Err(wrong("`embedFiles` was called while the program ran"))
}
