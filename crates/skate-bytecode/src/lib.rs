//! The bytecode shared by the compiler and the VM: the instruction set
//! ([`Op`]), a compiled program ([`Code`]), its constants, a
//! disassembler and a verifier.

mod code;
mod disasm;
mod op;
mod reach;
mod verify;

pub use code::{
    Code, Constant, DecimalBits, Dispatch, EmbeddedFile, Function, Global, HookTable, KnownErrors,
    Layout, Location, Native, Origin, Signature, TypeDesc,
};
pub use disasm::{disassemble, disassemble_files, disassemble_where, signature_text, type_text};
pub use op::{
    Capture, CmpOp, Count, FieldId, FunctionId, GlobalId, Hint, HookId, Kind, Konst, NativeId, Off,
    Op, Operand, Reg, RequirementId, Site, SlotId, Tag, Width,
};
pub use reach::reachable;
pub use verify::{VerifyError, verify};

include!(concat!(env!("OUT_DIR"), "/format.rs"));
