//! `@skate.embed`'s native. The checker turns every call to `embedFile`
//! into the embedded file itself, read when the program was compiled,
//! and refuses it used any other way, so this body never runs.

use skate_vm::{Args, Trap, Value, Vm};

use crate::{Natives, wrong};

pub(crate) const NATIVES: Natives = &[("@skate.embed.embedFile", embed_file)];

fn embed_file(_: &mut Vm<'_>, _: Args) -> Result<Value, Trap> {
    Err(wrong("`embedFile` was called while the program ran"))
}
