//! The instruction set. Every instruction is an 8-byte [`Op`]; the list
//! below generates the enum, each instruction's name and its operands
//! (which the disassembler prints and the verifier checks).
//!
//! Registers are numbered within a frame: parameters first, then the
//! captures a closure copies in, then the other locals, then temporaries.
//! Constants, trace sites and similar operands index per-function windows
//! into the program's tables, so they fit in 16 bits. Jump offsets are
//! relative to the next instruction.

/// A register in the current frame.
#[derive(
    serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
pub struct Reg(pub u16);

/// A constant, within the function's window of the constant pool.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Konst(pub u16);

/// A jump offset, relative to the next instruction.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Off(pub i32);

#[derive(
    serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
pub struct FunctionId(pub u32);

#[derive(
    serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
pub struct GlobalId(pub u32);

/// A record layout: a named record type, or an anonymous shape.
#[derive(
    serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
pub struct Tag(pub u16);

/// A field name, interned program-wide.
#[derive(
    serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
pub struct FieldId(pub u16);

/// Where a field usually is in a record of the static type; checked
/// against the record's layout, with a lookup by `FieldId` when it isn't.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hint(pub u8);

/// A trace site, within the function's window of the site table.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Site(pub u16);

/// A native function of the program's native table.
#[derive(
    serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
pub struct NativeId(pub u16);

/// A requirement's dispatch table.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequirementId(pub u16);

/// A hook called on values of a type variable, dispatched on the
/// operands' runtime types.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct HookId(pub u16);

/// Where a value goes in an HTML template: an entry of the slot table.
/// [`SlotId::NONE`] for a text template's placeholder.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SlotId(pub u16);

impl SlotId {
    pub const NONE: SlotId = SlotId(u16::MAX);
}

/// A count of registers or arguments.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Count(pub u16);

/// A capture of the running closure.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capture(pub u16);

/// A number type other than the three with opcodes of their own
/// (`integer`, `float`, `decimal`).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Width {
    S8,
    S16,
    S32,
    S64,
    U8,
    U16,
    U32,
    U64,
    F32,
    F64,
    Decimal,
}

impl Width {
    pub fn name(self) -> &'static str {
        match self {
            Width::S8 => "s8",
            Width::S16 => "s16",
            Width::S32 => "s32",
            Width::S64 => "s64",
            Width::U8 => "u8",
            Width::U16 => "u16",
            Width::U32 => "u32",
            Width::U64 => "u64",
            Width::F32 => "f32",
            Width::F64 => "f64",
            Width::Decimal => "decimal",
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp {
    Lt,
    Le,
    Gt,
    Ge,
}

impl CmpOp {
    pub fn name(self) -> &'static str {
        match self {
            CmpOp::Lt => "<",
            CmpOp::Le => "<=",
            CmpOp::Gt => ">",
            CmpOp::Ge => ">=",
        }
    }
}

/// The kinds of built-in value a type test can ask about.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bool,
    Int,
    Float,
    Decimal,
    String,
    Array,
    Map,
    Set,
    Function,
    Bytes,
    /// `@skate.json`'s `Json`.
    Json,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Bool => "boolean",
            Kind::Int => "int",
            Kind::Float => "float",
            Kind::Decimal => "decimal",
            Kind::String => "string",
            Kind::Array => "array",
            Kind::Map => "map",
            Kind::Set => "set",
            Kind::Function => "function",
            Kind::Bytes => "bytes",
            Kind::Json => "json",
        }
    }
}

/// An operand as the disassembler and the verifier see it.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
pub enum Operand {
    Reg(Reg),
    Const(Konst),
    Int(i32),
    Bool(bool),
    Jump(Off),
    Function(FunctionId),
    Global(GlobalId),
    Tag(Tag),
    Field(FieldId),
    Hint(Hint),
    Site(Site),
    Native(NativeId),
    Requirement(RequirementId),
    Hook(HookId),
    Slot(SlotId),
    Count(Count),
    Capture(Capture),
    Width(Width),
    Cmp(CmpOp),
    Kind(Kind),
}

pub trait ToOperand {
    fn operand(self) -> Operand;
}

macro_rules! to_operand {
    ($($ty:ty => $variant:ident),* $(,)?) => {
        $(impl ToOperand for $ty {
            fn operand(self) -> Operand {
                Operand::$variant(self)
            }
        })*
    };
}

to_operand! {
    Reg => Reg, Konst => Const, i32 => Int, bool => Bool, Off => Jump,
    FunctionId => Function, GlobalId => Global, Tag => Tag, FieldId => Field,
    Hint => Hint, Site => Site, NativeId => Native, RequirementId => Requirement,
    HookId => Hook, SlotId => Slot, Count => Count, Capture => Capture, Width => Width,
    CmpOp => Cmp, Kind => Kind,
}

macro_rules! define_ops {
    ($( $(#[doc = $doc:literal])* $name:ident { $($field:ident : $ty:ty),* $(,)? } )*) => {
        /// One instruction.
        #[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
        pub enum Op {
            $( $(#[doc = $doc])* $name { $($field: $ty),* }, )*
        }

        impl Op {
            /// Every instruction's name, in declaration order. A test
            /// asserts that the corpus emits all of them, so an
            /// instruction nothing compiles to shows up as a gap.
            pub const NAMES: &'static [&'static str] = &[$( stringify!($name), )*];

            /// The instruction's name, as the disassembler writes it.
            pub fn name(&self) -> &'static str {
                match self {
                    $( Op::$name { .. } => stringify!($name), )*
                }
            }

            /// The operands, by name, in declaration order.
            pub fn operands(&self) -> Vec<(&'static str, Operand)> {
                match *self {
                    $( Op::$name { $($field),* } => vec![$( (stringify!($field), $field.operand()) ),*], )*
                }
            }
        }
    };
}

define_ops! {
    // ---- loads and moves ----
    LoadNull { d: Reg }
    LoadBool { d: Reg, value: bool }
    /// A small whole number of any integer type.
    LoadInt { d: Reg, value: i32 }
    LoadConst { d: Reg, k: Konst }
    LoadGlobal { d: Reg, g: GlobalId }
    /// A copy: the value is shared, and copied when either is changed.
    Copy { d: Reg, a: Reg }
    /// A last use: the value moves, leaving `null` behind.
    Move { d: Reg, a: Reg }
    GetCapture { d: Reg, c: Capture }

    // ---- arithmetic (`integer`, `float`, `decimal`, other widths) ----
    AddS64 { d: Reg, a: Reg, b: Reg }
    SubS64 { d: Reg, a: Reg, b: Reg }
    MulS64 { d: Reg, a: Reg, b: Reg }
    /// Whole numbers divide exactly: the result is a `decimal`.
    DivS64 { d: Reg, a: Reg, b: Reg }
    RemS64 { d: Reg, a: Reg, b: Reg }
    NegS64 { d: Reg, a: Reg }
    AddF64 { d: Reg, a: Reg, b: Reg }
    SubF64 { d: Reg, a: Reg, b: Reg }
    MulF64 { d: Reg, a: Reg, b: Reg }
    DivF64 { d: Reg, a: Reg, b: Reg }
    RemF64 { d: Reg, a: Reg, b: Reg }
    NegF64 { d: Reg, a: Reg }
    AddDec { d: Reg, a: Reg, b: Reg }
    SubDec { d: Reg, a: Reg, b: Reg }
    MulDec { d: Reg, a: Reg, b: Reg }
    DivDec { d: Reg, a: Reg, b: Reg }
    RemDec { d: Reg, a: Reg, b: Reg }
    NegDec { d: Reg, a: Reg }
    /// Checked at width `w`; a whole-number `DivW` gives a `decimal`.
    AddW { d: Reg, a: Reg, b: Reg, w: Width }
    SubW { d: Reg, a: Reg, b: Reg, w: Width }
    MulW { d: Reg, a: Reg, b: Reg, w: Width }
    DivW { d: Reg, a: Reg, b: Reg, w: Width }
    RemW { d: Reg, a: Reg, b: Reg, w: Width }
    NegW { d: Reg, a: Reg, w: Width }
    /// A number converted between widths: a plain value when every value
    /// of `from` fits `to`, else a `Result` failing with `OutOfRange`.
    Convert { d: Reg, a: Reg, from: Width, to: Width }

    // ---- comparison ----
    CmpS64 { d: Reg, a: Reg, b: Reg, op: CmpOp }
    CmpF64 { d: Reg, a: Reg, b: Reg, op: CmpOp }
    CmpDec { d: Reg, a: Reg, b: Reg, op: CmpOp }
    CmpStr { d: Reg, a: Reg, b: Reg, op: CmpOp }
    LtW { d: Reg, a: Reg, b: Reg, w: Width }
    LeW { d: Reg, a: Reg, b: Reg, w: Width }
    GtW { d: Reg, a: Reg, b: Reg, w: Width }
    GeW { d: Reg, a: Reg, b: Reg, w: Width }
    /// Structural `==`, runtime tags included.
    Eq { d: Reg, a: Reg, b: Reg }
    Ne { d: Reg, a: Reg, b: Reg }
    ConcatStr { d: Reg, a: Reg, b: Reg }
    /// `a + b` on `bytes`: the two sequences joined.
    ConcatBytes { d: Reg, a: Reg, b: Reg }

    // ---- control flow ----
    Jump { off: Off }
    JumpIfFalse { r: Reg, off: Off }
    JumpIfTrue { r: Reg, off: Off }
    Return { r: Reg }
    ReturnNull {}
    /// A place control never reaches: a compiler bug if it runs.
    Unreachable {}

    // ---- records, type tests ----
    /// A record of layout `t`, its fields from `base…` in layout order.
    MakeRecord { d: Reg, t: Tag, base: Reg }
    GetField { d: Reg, a: Reg, f: FieldId, h: Hint }
    /// Writes a field of the record in `a`, making it unique first.
    SetField { a: Reg, f: FieldId, h: Hint, v: Reg }
    /// Moves a field out (leaving `null`), for writes through places.
    TakeField { d: Reg, a: Reg, f: FieldId, h: Hint }
    /// Whether `a`'s record type is `t` or extends it.
    IsTag { d: Reg, a: Reg, t: Tag }
    IsNull { d: Reg, a: Reg }
    /// The value in `a` is anything but `null`. It's an instruction of its
    /// own, not `IsNull` and a negation, because an opaque type's arm in a
    /// `match` is exactly this test and the language has no `!`.
    IsNotNull { d: Reg, a: Reg }
    IsKind { d: Reg, a: Reg, kind: Kind }

    // ---- arrays, maps ----
    MakeArray { d: Reg, base: Reg, count: Count }
    ArrayLen { d: Reg, a: Reg }
    /// An element at an index known to be in range.
    ArrayElement { d: Reg, a: Reg, i: Reg }
    /// An array's element or a map's value as a `Result` (`@get`).
    IndexGet { d: Reg, a: Reg, k: Reg }
    /// Writes an element or entry of `a` (`@set`); past an array's end
    /// it panics.
    IndexSet { a: Reg, k: Reg, v: Reg }
    /// Moves an element or entry out, for writes through places.
    IndexTake { d: Reg, a: Reg, k: Reg }

    // ---- functions and calls ----
    /// A closure of `f` in `base`, its captures from `base + 1…`.
    MakeClosure { base: Reg, f: FunctionId }
    /// Arguments in `base…`; the result lands in `base`. A function with
    /// `mutable self` also leaves its final `self` in `base + 1`.
    Call { base: Reg, f: FunctionId }
    CallNative { base: Reg, n: NativeId, count: Count }
    CallClosure { c: Reg, base: Reg, count: Count }
    /// A required `self` function, by the receiver's (in `base`) tag.
    CallRequired { base: Reg, req: RequirementId, count: Count }
    /// A hook on values of a type variable, by their runtime types.
    CallHook { base: Reg, hook: HookId, count: Count }

    /// A built-in value as a template shows it; `w` is its number type's
    /// width (for `u64` and `f32`).
    ToText { d: Reg, a: Reg, w: Width }

    // ---- templates with unfilled placeholders ----
    /// An empty template, to build up part by part.
    TemplateNew { d: Reg }
    /// Adds the constant text `k`.
    TemplateText { d: Reg, k: Konst }
    /// Adds a `string`, or another template's parts.
    TemplateAppend { d: Reg, a: Reg }
    /// Adds a placeholder named by the constant `k`; in an HTML template,
    /// written in the slot `s`.
    TemplateSlot { d: Reg, k: Konst, s: SlotId }
    /// Fills the placeholders named by the constant `k` with the value in
    /// `v`: a `string`, or in an HTML slot also a `boolean` or `null`.
    TemplateFill { t: Reg, k: Konst, v: Reg }
    /// Fills the placeholders named by the constant `k` with the HTML
    /// markup in `v`, as is.
    TemplateFillMarkup { t: Reg, k: Konst, v: Reg }
    /// Adds a selection to choose between variants by the selectors the
    /// constant `k` names (a [`crate::Constant::Selection`]), with no
    /// variants yet: a translated message's `.match`.
    TemplateSelect { d: Reg, k: Konst }
    /// Adds a variant to the last selection `d` holds: its keys, the
    /// constant `k` (a [`crate::Constant::Keys`]), and its text, the
    /// `string` or template in `a`.
    TemplateVariant { d: Reg, k: Konst, a: Reg }
    /// Adds a translated message's placeholder, the constant `k` (a
    /// [`crate::Constant::Format`]), written in the HTML slot `s`.
    TemplateFormat { d: Reg, k: Konst, s: SlotId }
    /// Adds a translated message's markup, named by the constant `k`,
    /// wrapping the template (or markup) in `a`.
    TemplateWrap { d: Reg, k: Konst, a: Reg }
    /// The value in `a` written in the HTML slot `s`, escaped for it: a
    /// `string`.
    Escape { d: Reg, a: Reg, s: SlotId }
    /// A template whose placeholders are all filled, as a `string`.
    TemplateFinish { d: Reg, a: Reg }

    // ---- SQL queries ----
    /// An empty query, to build up part by part.
    SqlNew { d: Reg }
    /// Adds the constant SQL text `k`.
    SqlText { d: Reg, k: Konst }
    /// Binds the value in `a` as a parameter of the type `t` says it
    /// is: the driver needs the type to encode it, and an opaque
    /// value's representation doesn't say what it is.
    SqlBind { d: Reg, a: Reg, t: Konst }
    /// Adds the query in `a`: its text, values and placeholders.
    SqlAppend { d: Reg, a: Reg }
    /// Adds the `string` in `a` as a quoted identifier (`"` doubled).
    SqlIdentifier { d: Reg, a: Reg }
    /// Adds the `string` in `a` as a sort direction: `ASC` or `DESC`
    /// in any case; anything else makes the query fail when it runs.
    SqlDirection { d: Reg, a: Reg }
    /// Adds a placeholder named by the constant `k`.
    SqlSlot { d: Reg, k: Konst }
    /// Binds the value in `v` to the placeholders of the query in `t`
    /// that `k` names, as the type `k` also carries. `TemplateFill`
    /// does this for a text or HTML template, where a placeholder takes
    /// text and no type is needed.
    SqlFill { t: Reg, k: Konst, v: Reg }

    // ---- results and panics ----
    MakeOk { d: Reg, a: Reg }
    MakeFailure { d: Reg, a: Reg, site: Site }
    IsFailure { d: Reg, a: Reg }
    UnwrapOk { d: Reg, a: Reg }
    UnwrapFailure { d: Reg, a: Reg }
    /// Adds a step to a failure's error return trace.
    AppendTrace { r: Reg, site: Site }
    /// If `r` is a failure, puts the trace of the failure in `from` (the
    /// one being handled) before its own.
    ContinueTrace { r: Reg, from: Reg }
    Panic { r: Reg }
    /// A panic whose cause is the failure in `c` (`?? panic(…)`).
    PanicWithCause { r: Reg, c: Reg }
}

const _: () = assert!(std::mem::size_of::<Op>() == 8);

impl Op {
    /// The jump target, for jumps: relative to the next instruction.
    pub fn jump(&self) -> Option<Off> {
        match *self {
            Op::Jump { off } | Op::JumpIfFalse { off, .. } | Op::JumpIfTrue { off, .. } => {
                Some(off)
            }
            _ => None,
        }
    }

    /// The index of the instruction this one jumps to, given its own
    /// index `at`: for a caller that has to make sure there is an
    /// instruction there. `None` when this isn't a jump.
    pub fn jump_target(&self, at: usize) -> Option<usize> {
        let off = match self {
            Op::Jump { off } | Op::JumpIfFalse { off, .. } | Op::JumpIfTrue { off, .. } => off.0,
            _ => return None,
        };
        usize::try_from(at as i64 + 1 + i64::from(off)).ok()
    }

    /// Sets a jump's offset, once its target is known.
    pub fn set_jump(&mut self, to: Off) {
        match self {
            Op::Jump { off } | Op::JumpIfFalse { off, .. } | Op::JumpIfTrue { off, .. } => {
                *off = to
            }
            _ => {}
        }
    }

    /// Ends its function's straight-line code: nothing after it runs
    /// unless it's jumped to.
    pub fn ends_block(&self) -> bool {
        matches!(
            self,
            Op::Jump { .. }
                | Op::Return { .. }
                | Op::ReturnNull {}
                | Op::Unreachable {}
                | Op::Panic { .. }
                | Op::PanicWithCause { .. }
        )
    }
}
