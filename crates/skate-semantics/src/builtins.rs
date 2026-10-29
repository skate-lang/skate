//! The names every file can use without importing them.

/// Built-in types.
pub const TYPES: &[&str] = &[
    "string", "integer", "float", "decimal", "boolean", "void", "never", "s8", "s16", "s32", "s64",
    "s128", "u8", "u16", "u32", "u64", "u128", "f32", "f64", "Result", "Error", "Map", "Set",
    "Iterator", "Text", "Data",
];

/// Built-in values and functions.
pub const VALUES: &[&str] = &["ok", "failure", "panic"];

pub fn is_builtin(name: &str) -> bool {
    TYPES.contains(&name) || VALUES.contains(&name)
}

/// A name from another language that Skate spells differently, or has no
/// counterpart for: what to say about it, and the Skate spelling when
/// there is one (with whether replacing it is safe without review).
pub struct Foreign {
    pub note: &'static str,
    pub replacement: Option<(&'static str, bool)>,
}

const SIGNED: &str = "Signed integer types are written with `s`: `s8`, `s16`, `s32`, `s64`, `s128` (`integer` is `s64`).";

/// Names that are unknown in Skate but common elsewhere. Only names
/// whose Skate spelling (or absence) is decided belong here.
pub fn foreign(name: &str) -> Option<Foreign> {
    let (note, replacement) = match name {
        "undefined" | "None" | "nil" | "NULL" => {
            ("Skate's absent value is `null`.", Some(("null", true)))
        }
        "True" | "TRUE" => (
            "Booleans are written `true` and `false`.",
            Some(("true", true)),
        ),
        "False" | "FALSE" => (
            "Booleans are written `true` and `false`.",
            Some(("false", true)),
        ),
        "int" => (
            "Skate's whole-number type is `integer`.",
            Some(("integer", true)),
        ),
        "str" | "String" => ("Skate's text type is `string`.", Some(("string", true))),
        "i8" => (SIGNED, Some(("s8", true))),
        "i16" => (SIGNED, Some(("s16", true))),
        "i32" => (SIGNED, Some(("s32", true))),
        "i64" => (SIGNED, Some(("s64", true))),
        "i128" => (SIGNED, Some(("s128", true))),
        "isize" | "usize" => (
            "Skate has no pointer-sized integer: use `integer` (64 bits), or a sized type such as `u32`.",
            Some(("integer", false)),
        ),
        "long" | "Integer" | "Long" => (
            "Skate's whole-number type is `integer`.",
            Some(("integer", true)),
        ),
        "Boolean" => (
            "Skate's truth-value type is `boolean`.",
            Some(("boolean", true)),
        ),
        "float64" | "Double" => (
            "Skate's floating-point type is `float` (64 bits).",
            Some(("float", true)),
        ),
        "bool" => (
            "Skate's truth-value type is `boolean`.",
            Some(("boolean", true)),
        ),
        "double" => (
            "Skate's floating-point type is `float`.",
            Some(("float", true)),
        ),
        "number" => (
            "Skate has no `number` type: use `integer` for whole numbers, and `float` or `decimal` for fractions.",
            Some(("integer", false)),
        ),
        "Array" | "List" | "list" => (
            "Array types are written `Item[]`, such as `string[]`.",
            None,
        ),
        "object" | "Object" | "Record" => (
            "Use a record type such as `{ name: string }`, or `Map<Key, Value>`.",
            None,
        ),
        "dict" | "Dict" | "HashMap" | "Dictionary" => (
            "Skate's map type is `Map`: build one from a record, `Map({ apple: 1.20 })`, or from pairs, `Map([[1, 'one']])`.",
            Some(("Map", false)),
        ),
        "set" | "HashSet" => (
            "Skate's set type is `Set`: build one from an array, `Set([1, 2, 3])`.",
            Some(("Set", false)),
        ),
        "Promise" => (
            "Skate has no async functions: a function returns its value's type directly.",
            None,
        ),
        "this" => (
            "Skate has no `this`: a function takes the value it works on as a parameter, named `self` in a `self` function.",
            None,
        ),
        "console" | "print" | "println" | "printf" | "echo" | "var_dump" => (
            "There is no console output: a web handler returns a `Response`.",
            None,
        ),
        "require" | "include" => ("Import names with `import lib.users [User];`.", None),
        _ => return None,
    };
    Some(Foreign { note, replacement })
}
