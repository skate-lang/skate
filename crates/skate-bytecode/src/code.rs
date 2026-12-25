//! A compiled program: functions with their instructions, and the tables
//! their operands index (constants, layouts, field names, natives, trace
//! sites, dispatch tables, globals).

use std::ops::Range;

use crate::op::{FieldId, FunctionId, Op, RequirementId, Tag};

#[derive(serde::Serialize, serde::Deserialize, Debug, Default, Clone)]
pub struct Code {
    pub functions: Vec<Function>,
    /// Every function's constants; each function has a window.
    pub constants: Vec<Constant>,
    /// Record layouts by tag: named record types first, then anonymous
    /// shapes.
    pub layouts: Vec<Layout>,
    /// Field names by `FieldId`.
    pub fields: Vec<String>,
    /// Native functions by `NativeId`: the standard library's `native`
    /// declarations and the language's own (`map_entries`, …).
    pub natives: Vec<Native>,
    /// Every function's trace sites; each function has a window.
    pub sites: Vec<Location>,
    /// For each requirement called on an abstract type: the function
    /// providing it, by the receiver's tag.
    pub requirements: Vec<Dispatch>,
    /// Where each HTML template value goes, by `SlotId`.
    pub slots: Vec<skate_html::Slot>,
    /// For each hook called on values of a type variable: the function
    /// for each operand type, by tag (built-in types use the language's
    /// own operations).
    pub hooks: Vec<HookTable>,
    pub globals: Vec<Global>,
    /// File names, for locations.
    pub files: Vec<String>,
    /// Who wrote each of `files`, by the same index: what a refusal's
    /// code is prefixed with. A package's file is named by its path or
    /// its version, so its name is kept here.
    pub origins: Vec<Origin>,
    /// The standard error types the language's own operations fail with.
    pub errors: KnownErrors,
    /// The standard library's record types by name, for natives that
    /// make their values (`OutOfRange`).
    pub std_types: Vec<(String, Tag)>,
    /// Each test file (by index in `files`) and the function running its
    /// top level.
    pub test_files: Vec<(u32, FunctionId)>,
    /// The files `embedFile` and `embedFiles` made part of the program,
    /// read when it was compiled: what `Constant::Embedded` indexes. Nothing is read from
    /// disk for them while the program runs.
    pub embedded: Vec<EmbeddedFile>,
    /// The languages a translator serves partly, unannounced: each a
    /// warning to log as the program starts, its headline first.
    pub announcements: Vec<Vec<String>>,
}

/// Who wrote a file of the program.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// The standard library, whose refusals keep Skate's own codes.
    Std,
    /// The app's own source, a test file included.
    App,
    /// A package, by name: `@acme.table`.
    Package(String),
}

/// A file made part of the program.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedFile {
    /// The path as written in `embedFile`: a pattern
    /// (`assets/app.*.css`, or `pages/**/*.md` for `embedFiles`), or the
    /// same as `path`. What the development server watches.
    pub written: String,
    /// The path read, from the project's folder or `package`'s:
    /// `file.path`.
    pub path: String,
    /// The package whose file embeds it, by name; `None` for the
    /// project's own files. The development server watches a file a
    /// path dependency embeds in that library's folder.
    pub package: Option<String>,
    /// SHA-256 of `contents`, worked out when the file was read: checked
    /// again by `skate check` on a built program.
    pub hash: [u8; 32],
    #[serde(with = "code_bytes")]
    pub contents: Vec<u8>,
}

/// A file's contents written and read as bytes, all at once, rather than
/// as a list of numbers one at a time: the same in a `.sk8r`, and for a
/// program with hundreds of megabytes embedded, seconds less to load.
/// Public for `skate-program`'s, which holds the same files.
pub mod code_bytes {
    pub fn serialize<S: serde::Serializer>(bytes: &[u8], to: S) -> Result<S::Ok, S::Error> {
        to.serialize_bytes(bytes)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
        from.deserialize_byte_buf(Bytes)
    }

    struct Bytes;

    impl<'de> serde::de::Visitor<'de> for Bytes {
        type Value = Vec<u8>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a file's bytes")
        }

        fn visit_bytes<E: serde::de::Error>(self, bytes: &[u8]) -> Result<Vec<u8>, E> {
            Ok(bytes.to_vec())
        }

        fn visit_byte_buf<E: serde::de::Error>(self, bytes: Vec<u8>) -> Result<Vec<u8>, E> {
            Ok(bytes)
        }

        // A format without bytes of its own, such as JSON, writes a list.
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut items: A,
        ) -> Result<Vec<u8>, A::Error> {
            let mut bytes = Vec::with_capacity(items.size_hint().unwrap_or(0).min(1 << 20));
            while let Some(byte) = items.next_element()? {
                bytes.push(byte);
            }
            Ok(bytes)
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct Function {
    /// The constant's name, or the enclosing one's with an ordinal for a
    /// lambda (`main#1`); an instance of a function taking types adds
    /// them (`decode<User>`). What a stack trace calls it.
    pub name: String,
    /// The name the disassembler calls it by: `name` qualified by its
    /// file and, for a `self` function, its type
    /// (`@skate.array.$Item[].length`, `index.Circle.label`). Unlike a
    /// `FunctionId` it holds no index into the program, so one
    /// function's disassembly doesn't move when another file gains a
    /// function. Built in `skate_semantics::symbols`.
    pub symbol: String,
    pub file: u32,
    /// How many parameters it takes: `signature.params.len()`, kept
    /// apart because every call reads it.
    pub params: u16,
    pub captures: u16,
    pub frame_size: u16,
    /// Its parameters' and captures' types, and its result's.
    pub signature: Signature,
    /// Declared `(self: mutable T, …)`: a call also gets back the final
    /// `self`, in the register after the result.
    pub mutable_self: bool,
    pub ops: Vec<Op>,
    /// The source location of the instructions from each `pc` on.
    pub source_map: Vec<(u32, Location)>,
    /// This function's window of `Code::constants`.
    pub consts: Range<u32>,
    /// This function's window of `Code::sites`.
    pub sites: Range<u32>,
    /// A native function's id: `ops` is empty.
    pub native: Option<u16>,
    /// The body uses something the compiler can't run yet, or had errors:
    /// it consists of one `Unreachable`.
    pub not_compiled: bool,
    /// Names of the registers that hold locals, for the disassembler.
    pub register_names: Vec<String>,
}

/// A native function: the name the runtime binds it by, and the
/// signature the checker saw for it (its `native` declaration in the
/// standard library, or the language's own for its operations).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Native {
    pub name: String,
    pub signature: Signature,
}

/// A function's type as the checker saw it: what a call passes, what it
/// gets back, and what a closure of it holds. What the verifier checks a
/// call's argument count against, and what a checked run tests each
/// argument and result against.
///
/// - A `self` function's receiver is the first parameter. For one
///   declared `(self: mutable T, …)` (`Function::mutable_self`), the
///   final `self` a call also gets back, in the register after the
///   result, has that first parameter's type.
/// - A `$X: type` parameter is [`TypeDesc::Type`] of what `$X` stands
///   for in the instance: the descriptor the caller passes as a
///   constant. A function that isn't instantiated (a native) has
///   [`TypeDesc::Var`] inside instead.
/// - A type variable a generic body runs on without knowing it is
///   [`TypeDesc::Var`]: any value.
/// - A function returning nothing returns [`TypeDesc::Void`], whose
///   value is `null`; one that can't return, [`TypeDesc::Never`].
/// - A `Result` is [`TypeDesc::Result`]: see it for how its values are
///   held.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Signature {
    /// Each parameter's type, in order.
    pub params: Vec<TypeDesc>,
    /// The values a closure of it holds, in the order `MakeClosure`
    /// stores them: a lambda's captures. A call doesn't pass them.
    pub captures: Vec<TypeDesc>,
    /// The result's type.
    pub ret: TypeDesc,
}

/// A source location.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub file: u32,
    pub line: u32,
    pub column: u32,
    /// The function the location is in.
    pub function: String,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct Layout {
    pub name: String,
    /// Declared order for a named type, name order for a shape.
    pub fields: Vec<FieldId>,
    /// Itself and the types it extends, directly or not.
    pub ancestors: Vec<Tag>,
    /// The fields' types, in the order of `fields`.
    pub field_types: Vec<TypeDesc>,
    /// A named record type, rather than an anonymous shape.
    pub named: bool,
    /// What an opaque type (`type SessionId = opaque(string)`) hides,
    /// in terms of its parameters: how its values are held, since none
    /// is built with this layout's tag.
    #[serde(default)]
    pub opaque: Option<TypeDesc>,
    /// The stored fields with a setter, by position in `fields`: what a
    /// decoder passes each value through before storing it.
    #[serde(default)]
    pub field_setters: Vec<(u16, FunctionId)>,
    /// The stored fields with a default, by position in `fields`: what a
    /// decoder calls for a field whose key is absent, as building the
    /// value without it does. A subtype's include those it inherits.
    #[serde(default)]
    pub defaults: Vec<(u16, FunctionId)>,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct Dispatch {
    pub name: String,
    pub table: Vec<(Tag, FunctionId)>,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct HookTable {
    pub name: String,
    /// For each operand type (all operands have the variable's type).
    pub table: Vec<(Tag, FunctionId)>,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct Global {
    pub name: String,
    /// Computes the value, once per program load.
    pub init: FunctionId,
    /// The constant's type is a `Result`, so a failure is its value;
    /// otherwise a failure from the initialiser (a top-level `try`)
    /// stops the load.
    pub result: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Default, Clone, Copy)]
pub struct KnownErrors {
    pub out_of_range: Option<Tag>,
    pub missing_key: Option<Tag>,
    pub index_out_of_range: Option<Tag>,
    /// `Error`'s `message`, to report a failure that stopped a run.
    pub message: Option<RequirementId>,
}

/// A value in the constant pool.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub enum Constant {
    Int(i64),
    Float(f64),
    Decimal(DecimalBits),
    Str(String),
    /// A type passed as an argument (`db.fetchOne(User, query)`), for the
    /// natives that decode into it.
    Type(TypeDesc),
    /// A placeholder's name and the type of the value filling it, for
    /// [`crate::Op::SqlFill`]. A bound value carries its type, and
    /// filling a placeholder is the second place one is made; an
    /// instruction has no room for a fourth operand, so the two travel
    /// together as one constant.
    Fill {
        name: String,
        ty: TypeDesc,
    },
    /// `Code::embedded[i]`, loaded as an `EmbeddedFile` (the standard
    /// library's `EmbeddedFileData` record).
    Embedded(u32),
    /// What a [`crate::Op::TemplateSelect`] chooses by: each selector's
    /// placeholder and whether it's a number chosen by its plural
    /// category (else a string matched exactly), and the language whose
    /// plural rules apply.
    Selection {
        locale: String,
        selectors: Vec<(String, bool)>,
    },
    /// A variant's keys for a [`crate::Op::TemplateVariant`], one per
    /// selector: `None` for `*`.
    Keys(Vec<Option<String>>),
    /// A translated message's placeholder for a
    /// [`crate::Op::TemplateFormat`]: its name, the message's language,
    /// and whether it's a number.
    Format {
        name: String,
        locale: String,
        number: bool,
    },
}

/// A `decimal` as a 96-bit coefficient and a scale (0 to 28): the
/// value is `coefficient / 10^scale`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecimalBits {
    pub lo: u32,
    pub mid: u32,
    pub hi: u32,
    pub scale: u8,
    pub negative: bool,
}

impl DecimalBits {
    pub const MAX_SCALE: u8 = 28;

    /// A literal as written (`1.20`, `-3`, `1_000.5`), keeping its scale;
    /// `None` when it doesn't fit 96 bits and 28 decimal places.
    pub fn parse(text: &str) -> Option<DecimalBits> {
        let (negative, digits) = match text.strip_prefix('-') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, text),
        };
        let mut coefficient: u128 = 0;
        let mut scale: u32 = 0;
        let mut fraction = false;
        for c in digits.chars() {
            match c {
                '_' => {}
                '.' if !fraction => fraction = true,
                '0'..='9' => {
                    coefficient = coefficient
                        .checked_mul(10)?
                        .checked_add(c as u128 - '0' as u128)?;
                    if fraction {
                        scale += 1;
                    }
                }
                _ => return None,
            }
        }
        if coefficient >> 96 != 0 || scale > u32::from(Self::MAX_SCALE) {
            return None;
        }
        Some(DecimalBits {
            lo: coefficient as u32,
            mid: (coefficient >> 32) as u32,
            hi: (coefficient >> 64) as u32,
            scale: scale as u8,
            negative,
        })
    }

    pub fn coefficient(self) -> u128 {
        u128::from(self.lo) | (u128::from(self.mid) << 32) | (u128::from(self.hi) << 64)
    }
}

impl std::fmt::Display for DecimalBits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let digits = self.coefficient().to_string();
        let scale = usize::from(self.scale);
        let digits = if digits.len() <= scale {
            format!("{}{digits}", "0".repeat(scale + 1 - digits.len()))
        } else {
            digits
        };
        let (whole, fraction) = digits.split_at(digits.len() - scale);
        let sign = if self.negative { "-" } else { "" };
        if fraction.is_empty() {
            write!(f, "{sign}{whole}")
        } else {
            write!(f, "{sign}{whole}.{fraction}")
        }
    }
}

/// A type as natives and signatures see it: enough to decode data into
/// it, to test a value against it and to name it in messages.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum TypeDesc {
    #[default]
    Null,
    Bool,
    Int(crate::op::Width),
    Float(crate::op::Width),
    Decimal,
    String,
    StrLiteral(String),
    IntLiteral(i128),
    BoolLiteral(bool),
    Array(Box<TypeDesc>),
    /// A record type or shape, by layout, with the type's arguments (the
    /// layout has its fields' types, in terms of the parameters).
    Record {
        tag: Tag,
        args: Vec<TypeDesc>,
        /// A record type with no name's field defaults, by position in
        /// its layout. A shape's layout serves every record with its
        /// field names, so the defaults written in one record type are
        /// carried where it's used; a named type's are its layout's.
        #[serde(default)]
        defaults: Vec<(u16, FunctionId)>,
    },
    /// The type's parameter at this position, in a layout's field types.
    Param(u16),
    Union(Vec<TypeDesc>),
    Map(Box<TypeDesc>, Box<TypeDesc>),
    Set(Box<TypeDesc>),
    /// `@skate.json`'s `Json`: any JSON value.
    Json,
    /// `@skate.timestamp`'s `Timestamp`: an instant, held as
    /// microseconds since the epoch. The value is a plain integer at
    /// runtime, so a codec can only know what it is from here -- and
    /// each codec writes its own form (RFC 3339 for JSON, the
    /// database's own for SQL).
    Timestamp,
    /// `bytes`: binary data. Only the SQL codec reads and writes it (a
    /// BLOB); JSON has no byte type, so the checker never sends it there.
    Bytes,
    /// `@skate.timestamp`'s `Duration`: a span, held as microseconds; a
    /// plain integer at runtime, so a codec knows it from here (ISO 8601
    /// in JSON).
    Duration,
    /// The built-in `Secret<$Value>`: decoders read the inner type and
    /// wrap it; nothing encodes one.
    Secret(Box<TypeDesc>),
    /// Only as a return type: the function returns nothing, and its
    /// value is `null`.
    Void,
    /// No values: what a function that can't return (`panic`) returns.
    Never,
    /// `Result<T, E>`. A success is held as its value itself, unless
    /// that value is itself a failure or a wrapped success, which is
    /// wrapped once more (the VM's `Value::Ok`); a failure holds an `E`.
    Result(Box<TypeDesc>, Box<TypeDesc>),
    /// A function value: its parameters' types and its result's. A
    /// function may take fewer parameters than its type passes.
    Function(Vec<TypeDesc>, Box<TypeDesc>),
    /// `Iterator<T>`: a lazy sequence of `T`s.
    Iterator(Box<TypeDesc>),
    /// A type variable a generic body runs on without knowing what it
    /// stands for, by its name (`$Item`): any value.
    Var(String),
    /// The argument of a `$X: type` parameter: the descriptor of the
    /// type `$X` stands for.
    Type(Box<TypeDesc>),
    /// Anything else (handles, templates, queries): written as the
    /// checker writes it; natives that decode reject it.
    Other(String),
}

impl Code {
    pub fn function(&self, id: FunctionId) -> &Function {
        &self.functions[id.0 as usize]
    }

    /// A function's constant by its operand.
    pub fn constant(&self, function: &Function, k: u16) -> Option<&Constant> {
        let index = function.consts.start + u32::from(k);
        (index < function.consts.end).then(|| &self.constants[index as usize])
    }

    /// A function's trace site by its operand.
    pub fn site(&self, function: &Function, site: u16) -> Option<&Location> {
        let index = function.sites.start + u32::from(site);
        (index < function.sites.end).then(|| &self.sites[index as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_keep_their_scale() {
        for text in [
            "1.20",
            "-3",
            "0.05",
            "1_000.5",
            "0",
            "79228162514264337593543950335",
        ] {
            let parsed = DecimalBits::parse(text).expect("fits");
            assert_eq!(parsed.to_string(), text.replace('_', ""));
        }
        assert!(DecimalBits::parse("79228162514264337593543950336").is_none());
        assert!(DecimalBits::parse("0.12345678901234567890123456789").is_none());
    }
}
