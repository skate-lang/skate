//! `@skate.xml`'s document check: what `toBytes` refuses to send, by
//! `skate-html`'s `check_document`.

use skate_vm::{Args, Trap, Value, Vm};

use crate::Natives;

pub(crate) const NATIVES: Natives = &[("@skate.xml.findDocumentProblem", find_document_problem)];

/// `findDocumentProblem(document)`: what to change for the markup to be
/// a whole document, or `null`.
fn find_document_problem(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let markup = vm.arg(args, 0).as_str();
    Ok(skate_html::check_document(markup).map_or_else(Value::str, |()| Value::Null))
}
