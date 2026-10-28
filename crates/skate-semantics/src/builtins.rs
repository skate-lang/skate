//! The names every file can use without importing them.

/// Built-in types.
pub const TYPES: &[&str] = &[
    "string", "integer", "float", "decimal", "boolean", "void", "never", "s8", "s16", "s32", "s64",
    "s128", "u8", "u16", "u32", "u64", "u128", "f32", "f64", "Result", "Map", "Iterator",
];

/// Built-in values and functions.
pub const VALUES: &[&str] = &["ok", "failure", "panic"];

pub fn is_builtin(name: &str) -> bool {
    TYPES.contains(&name) || VALUES.contains(&name)
}
