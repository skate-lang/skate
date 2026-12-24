//! The names every file can use without importing them.

/// Built-in types.
pub const TYPES: &[&str] = &[
    "string", "integer", "float", "decimal", "boolean", "void", "never", "s8", "s16", "s32", "s64",
    "u8", "u16", "u32", "u64", "f32", "f64", "Result", "Error", "Map", "Set", "Iterator", "Text",
    "Data", "Ordering", "bytes", "Secret",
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

const SIGNED: &str =
    "Signed integer types are written with `s`: `s8`, `s16`, `s32`, `s64` (`integer` is `s64`).";

const WIDE: &str = "Skate has no 128-bit integer: `integer` (`s64`) is the widest whole number, and `decimal` holds a 96-bit coefficient for money and other exact amounts.";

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
        "i128" | "u128" => (WIDE, Some(("decimal", false))),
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
            "Skate's map type is `Map`: build one from a record, `Map({ apple: 1.20 })`, or start from `Map()` with the type you want and add entries with `set`.",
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
        // Characters and code points: one pair, for one character or
        // many, in `@skate.string`.
        "chr" | "unichr" | "mb_chr" | "fromCharCode" | "fromCodePoint" => (
            "Text is made from Unicode code points with `string.fromCodePoints([0x41])`, for one character or many. It returns a `Result`, since a number may not be a character.",
            None,
        ),
        "ord" | "mb_ord" | "codePointAt" | "charCodeAt" => (
            "A character's Unicode code point is one of `text.toCodePoints()`, which gives the code point of every character, in order.",
            None,
        ),
        // Hexadecimal: on the integer, as on `bytes`.
        "hex" | "dechex" => (
            "An integer is written in hexadecimal with `n.toHex()`, in lowercase: `255.toHex()` is `'ff'`.",
            None,
        ),
        "parseInt" | "hexdec" | "intval" => (
            "The number's type reads a number from text, and it returns a `Result`, since the text may not be a number: `integer.parse(text)` for decimal digits, `integer.fromHex(text)` for hexadecimal.",
            None,
        ),
        // Digests: one `hash` with the algorithm named, in `@skate.crypto`.
        "md5" | "MD5" | "md5sum" => (
            "Skate has no MD5: it isn't safe for anything an attacker can change. For a checksum or fingerprint, use `hash(data, 'sha512')` from `@skate.crypto`.",
            None,
        ),
        "sha1" | "SHA1" => (
            "Skate has no plain SHA-1, because collisions have been found. For a digest, use `hash(data, 'sha512')` from `@skate.crypto`. HMAC-SHA-1 is still safe: `computeHmac(key, data, 'sha1')`, for authenticator codes (`Totp`).",
            None,
        ),
        "sha256" | "sha512" | "sha384" | "SHA256" | "SHA512" | "createHash" | "hashlib" => (
            "Digests are one function with the algorithm named: `hash(data, 'sha512')`, or `computeHmac(key, data, 'sha256')`, from `@skate.crypto`.",
            None,
        ),
        "bcrypt" | "argon2" | "scrypt" | "password_hash" => (
            "Passwords are hashed with `hashPassword(password)` and checked with `verifyPassword(password, stored)`, from `@skate.crypto`.",
            None,
        ),
        // Compression: one pair with the format named, in
        // `@skate.compression`. PHP's `gzcompress` and `gzdeflate` write
        // zlib and raw deflate, which `'gzip'` doesn't read, so their
        // note doesn't promise it does.
        "gzip" | "gunzip" | "gzencode" | "gzdecode" | "zstd" => (
            "Compression is one function with the format named: `compress(data, 'gzip')`, and `decompress(data, 'gzip')` to read it back, from `@skate.compression`.",
            None,
        ),
        "gzcompress" | "gzuncompress" | "gzdeflate" | "gzinflate" | "zlib" | "deflate"
        | "inflate" => (
            "Skate compresses with `compress(data, 'gzip')` and reads it back with `decompress(data, 'gzip')`, from `@skate.compression`. It doesn't read the zlib format or raw deflate yet, so bytes written by `gzcompress` or `gzdeflate` can't be read back.",
            None,
        ),
        _ => return None,
    };
    Some(Foreign { note, replacement })
}

/// A literal from another library where a standard-library literal
/// union is expected: a note on it, and the value to write instead when
/// there's one that does the same job. `written` is the literal's text
/// without quotes, or a number literal's digits.
pub struct ForeignLiteral {
    pub note: &'static str,
    pub replacement: Option<&'static str>,
    /// What to do instead, when there's no value to write.
    pub help: &'static str,
    /// The value of the next parameter, by its type's name, that keeps
    /// what the foreign value meant: lz4 is chosen for speed, so
    /// `'zstd'` alone would compress at `'balanced'`. Added only when
    /// the call leaves that parameter out; one written stays.
    pub then: Option<(&'static str, &'static str)>,
}

/// `called` is the function the literal is passed to. A format passed
/// to `decompress` names data that's already in it, so another format
/// can't stand in: only where the data is written can it change.
pub fn foreign_literal(
    expected: &str,
    written: &str,
    called: Option<&str>,
) -> Option<ForeignLiteral> {
    let mut help = "";
    let mut then = None;
    let reading = called == Some("decompress");
    let (note, replacement) = match (expected, written) {
        ("CompressionFormat", "deflate" | "br" | "brotli" | "lz4" | "snappy") if reading => {
            help = "where you choose how the data is stored, write it with `compress(data, 'gzip')` or `'zstd'` instead";
            (
                match written {
                    "deflate" => {
                        "Skate doesn't read raw deflate yet. `'gzip'` is deflate with a header and a checksum, so it can't read deflate without them."
                    }
                    "br" | "brotli" => {
                        "Skate doesn't read brotli yet, and neither `'gzip'` nor `'zstd'` reads brotli data."
                    }
                    _ => {
                        "Skate can't read lz4 or snappy data, and neither `'gzip'` nor `'zstd'` reads it."
                    }
                },
                None,
            )
        }
        ("CompressionFormat", "deflate") => (
            "Skate doesn't write raw deflate. `'gzip'` is deflate with a header and a checksum, and every client that accepts `deflate` accepts it.",
            Some("'gzip'"),
        ),
        ("CompressionFormat", "br" | "brotli") => (
            "Skate doesn't write brotli yet. Browsers that accept it also accept gzip, and most accept zstd.",
            Some("'zstd'"),
        ),
        ("CompressionFormat", "lz4" | "snappy") => {
            then = Some(("CompressionLevel", "'fastest'"));
            (
                "Skate has no lz4 or snappy. `'zstd'` with the level `'fastest'` is nearly as fast and much smaller.",
                Some("'zstd'"),
            )
        }
        ("CompressionFormat", "zlib") => {
            help = "where you choose how the data is stored, write it with `'gzip'` or `'zstd'` instead";
            (
                "Skate doesn't read or write the zlib format yet, and no other format reads the same bytes.",
                None,
            )
        }
        // A renamed value, handled as a renamed function is: one edit makes
        // a program written before the change work.
        ("WriteMode", "truncate") => (
            "`'truncate'` is now `'replace'`. It writes a new file, and puts the whole file in place when it's closed, so a reader never sees it empty or half-written.",
            Some("'replace'"),
        ),
        ("CompressionLevel", number) if number.bytes().all(|b| b.is_ascii_digit()) => (
            "A number would mean something different in each format: gzip's levels run from 1 to 9, and zstd's from 1 to 22.",
            Some(match number.parse::<u32>().unwrap_or(u32::MAX) {
                0..=2 => "'fastest'",
                3..=6 => "'balanced'",
                _ => "'smallest'",
            }),
        ),
        _ => return None,
    };
    Some(ForeignLiteral {
        note,
        replacement,
        help,
        then,
    })
}

/// A built-in collection, for the member habits of other languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collection {
    Text,
    Array,
    Map,
    Set,
    Iterator,
}

/// A member name from another language that a built-in type spells
/// differently: what to say about it, and the Skate member when there's
/// one, or what to write instead when there isn't.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignMember {
    pub note: &'static str,
    pub replacement: Option<&'static str>,
    pub help: &'static str,
}

/// Members that are unknown on a built-in type but common elsewhere.
pub fn foreign_member(collection: Collection, name: &str) -> Option<ForeignMember> {
    use Collection::*;
    let renamed = |note, replacement| ForeignMember {
        note,
        replacement: Some(replacement),
        help: "",
    };
    let instead = |note, help| ForeignMember {
        note,
        replacement: None,
        help,
    };
    Some(match (collection, name) {
        // An `Iterator` has no index and no length; its count comes
        // with its lazy `map` and `filter`.
        (Iterator, "enumerate") => instead(
            "Only an array has `enumerate()` for now. An `Iterator` gets it once iterators have `map` and `filter`.",
            "make an array of the items first: `items.toArray().enumerate()`",
        ),
        (Iterator, _) => return None,
        (Map, "enumerate") => instead(
            "A `Map`'s entries already come as `{ key, value }` records, and a `Map` has keys, not indexes.",
            "loop over its entries: `for (constant { key, value } in map)`",
        ),
        (Set, "enumerate") => instead(
            "Only an array has indexes: a `Set`'s items have no positions to number.",
            "make an array of its items first: `set.values.toArray().enumerate()`",
        ),
        (Array, "enumerated" | "withIndex" | "indexed" | "zipWithIndex" | "entries") => renamed(
            "An array's items come with their index from `enumerate()`, as `{ index, item }` records counted from 0.",
            "enumerate",
        ),
        (Array, "forEachIndexed") => instead(
            "Skate goes through an array with a `for` loop, and `enumerate()` gives each item's index.",
            "loop over it: `for (constant { index, item } in items.enumerate()) { … }`",
        ),
        (_, "len" | "size" | "count") => renamed(
            "The length of a text, an array, a `Map`, or a `Set` is `length`.",
            "length",
        ),
        (Text, "toUpper" | "upper" | "upcase" | "toUppercase") => {
            renamed("Text is upper-cased with `toUpperCase`.", "toUpperCase")
        }
        (Text, "toLower" | "lower" | "downcase" | "toLowercase") => {
            renamed("Text is lower-cased with `toLowerCase`.", "toLowerCase")
        }
        (Text, "strip") => renamed("Whitespace is trimmed with `trim`.", "trim"),
        (Text, "includes") => renamed("Text is searched with `contains`.", "contains"),
        (Text, "toInt" | "parseInt" | "toInteger" | "toNumber") => instead(
            "The number's type reads a number from text, as `Timestamp.parse` reads a time. It returns a `Result`, since the text may not be a number.",
            "write `integer.parse(text)`, `integer.fromHex(text)` for hexadecimal, or `decimal.parse(text)` for a decimal",
        ),
        (Text, "toDecimal" | "parseFloat" | "toFloat") => instead(
            "The number's type reads a number from text, and it returns a `Result`, since the text may not be a number.",
            "write `decimal.parse(text)`, or `integer.parse(text)` for a whole number",
        ),
        (Text, "codePointAt" | "charCodeAt" | "codePoints" | "ord") => instead(
            "A character's Unicode code point is one of `toCodePoints()`, which gives the code point of every character, in order.",
            "write `text.toCodePoints()`, and index it for one character's: `text.toCodePoints()[0]`",
        ),
        (Map | Set, "contains" | "includes" | "containsKey" | "hasKey") => {
            renamed("`Map`s and `Set`s are searched with `has`.", "has")
        }
        (Map | Set, "delete") => renamed("Entries are removed with `remove`.", "remove"),
        (Map, "put") => renamed("A `Map`'s entries are set with `set`.", "set"),
        (Set, "insert" | "push" | "append") => {
            renamed("A `Set`'s items are added with `add`.", "add")
        }
        (Array, "append" | "add") => {
            renamed("An array's items are added at the end with `push`.", "push")
        }
        (Map, "get") => instead(
            "A `Map` has no `get`: a key is read with indexing.",
            "read the key with `map[key]`, or with `map.lookup(key)` for a `Result` when it may be missing",
        ),
        (Array, "get") => instead(
            "An array has no `get`: an item is read with indexing.",
            "read the item with `items[index]`, or with `items.lookup(index)` for a `Result` when it may be missing",
        ),
        (Array, "contains" | "includes") => {
            renamed("Arrays, `Map`s, and `Set`s are searched with `has`.", "has")
        }
        (Array, "toSorted" | "sorted") => renamed(
            "An array is sorted with `sort`, which returns a new array with the items in order, and doesn't change the original.",
            "sort",
        ),
        (Array, "unshift" | "prepend") => instead(
            "An item is added at the start with `insert`.",
            "insert it at index 0: `items.insert(0, item)`",
        ),
        (Array, "splice") => instead(
            "Arrays have no `splice`: `remove` takes one item out, `insert` adds one, and `slice` copies a range.",
            "use `items.remove(index)`, `items.insert(index, item)`, or `items.slice(start, end)`",
        ),
        (Text | Array, "isEmpty") => instead(
            "There's no `isEmpty`: an empty text or array has length 0.",
            "compare the length: `x.length == 0`",
        ),
        (Map | Set, "isEmpty") => instead(
            "There's no `isEmpty`: an empty `Map` or `Set` has length 0.",
            "compare the length: `x.length == 0`",
        ),
        (Array | Map | Set, "forEach" | "each") => instead(
            "Skate goes through a collection with a `for` loop.",
            "loop over it: `for (constant item in items) { … }`",
        ),
        _ => return None,
    })
}

/// Standard-library functions renamed so that every function's name
/// starts with a verb: the type a member belongs to, as declared
/// (`Database`, `integer`), or the file a top-level function is
/// exported from (`@skate.test`); then the old name and the new one.
///
/// Each old name gets a fix where it's used, so a program written
/// before the rename is a mechanical edit from working. Members that
/// became properties need no entry: calling a property already says to
/// drop the `()`.
const RENAMED: &[(&str, &str, &str)] = &[
    ("@skate.test", "it", "test"),
    ("@skate.test", "logged", "readLog"),
    ("@skate.test", "requested", "readRequests"),
    ("Database", "all", "fetchAll"),
    ("Database", "one", "fetchOne"),
    ("Database", "oneOrNull", "fetchOneOrNull"),
    ("Json", "from", "fromData"),
    ("Json", "as", "readAs"),
    ("Secret", "of", "create"),
    ("bytes", "random", "generateRandom"),
    ("@skate.crypto", "hmac", "computeHmac"),
    (
        "@skate.crypto",
        "equalInConstantTime",
        "isEqualInConstantTime",
    ),
    ("Totp", "code", "generateCode"),
    ("Totp", "setupLink", "createSetupLink"),
    ("Environment", "all", "read"),
    ("ProfileParameters", "all", "read"),
    ("@skate.process", "profileName", "readProfileName"),
    ("integer", "quotient", "divideWhole"),
    ("Headers", "all", "getAll"),
    ("Query", "all", "getAll"),
    ("Regex", "wholeMatch", "matchWhole"),
    ("Regex", "firstMatch", "matchFirst"),
    ("Regex", "allMatches", "matchAll"),
    ("Redis", "pipeline", "sendPipeline"),
];

/// Standard-library types renamed: the file that exports the type, the
/// old name, the new one, and why, which ends the note after a comma.
/// An old name imported (E0202) or used without an import (E0206) gets
/// the new one as its fix, so `skate check --write` renames it.
const RENAMED_TYPES: &[(&str, &str, &str, &str)] = &[
    ("@skate.io", "OpenError", "FileError", ONE_FILE_ERROR),
    ("@skate.io", "RemoveError", "FileError", ONE_FILE_ERROR),
];

/// Why `OpenError` and `RemoveError` became one type.
const ONE_FILE_ERROR: &str = "the one error type for every function that works on a path: its `problem` says what went wrong";

/// What the type `old`, imported from `module`, is called now, and the
/// note saying so.
pub fn renamed_type(module: &str, old: &str) -> Option<(&'static str, String)> {
    RENAMED_TYPES
        .iter()
        .find(|(from, name, _, _)| *from == module && *name == old)
        .map(|(_, _, new, why)| (*new, format!("`{old}` is now `{new}`, {why}.")))
}

/// The file and the new name of a standard-library type that `old` used
/// to name, and the note saying so.
pub fn renamed_type_anywhere(old: &str) -> Option<(&'static str, &'static str, String)> {
    RENAMED_TYPES
        .iter()
        .find(|(_, name, _, _)| *name == old)
        .map(|(module, _, new, why)| (*module, *new, format!("`{old}` is now `{new}`, {why}.")))
}

/// Standard-library names that moved to another file: the file they
/// were imported from, the name, the file that has it now, and why it
/// moved, which ends E0202's note after a comma. An import from the old
/// file is E0202, whose fix imports the name from the new one, so
/// `skate check --write` moves the import for you.
const MOVED: &[(&str, &str, &str, &str)] = &[
    ("@skate.http", "Status", "@skate.http.status", SMALL_HTTP),
    (
        "@skate.http",
        "WebSocket",
        "@skate.http.websocket",
        SMALL_HTTP,
    ),
    (
        "@skate.http",
        "WebSocketHandler",
        "@skate.http.websocket",
        SMALL_HTTP,
    ),
    ("@skate.http", "Closed", "@skate.http.websocket", SMALL_HTTP),
    (
        "@skate.http",
        "CloseCode",
        "@skate.http.websocket",
        SMALL_HTTP,
    ),
    (
        "@skate.http",
        "WebSocketClosed",
        "@skate.http.websocket",
        SMALL_HTTP,
    ),
    (
        "@skate.http",
        "ConnectionGroups",
        "@skate.http.groups",
        SMALL_HTTP,
    ),
    (
        "@skate.http.websocket",
        "ConnectionGroups",
        "@skate.http.groups",
        "since a group holds event streams as well as WebSockets",
    ),
];

/// Why a name left `@skate.http`.
const SMALL_HTTP: &str =
    "so `@skate.http` stays small and a program that doesn't use it can leave it out";

/// The file that has `name` now, when it moved there from `module`, and
/// why it moved.
pub fn moved(module: &str, name: &str) -> Option<(&'static str, &'static str)> {
    MOVED
        .iter()
        .find(|(from, moved, _, _)| *from == module && *moved == name)
        .map(|(_, _, to, why)| (*to, *why))
}

/// What `old` is called now on `owner` (a type, or a standard-library
/// file for a top-level function), when it was renamed.
pub fn renamed(owner: &str, old: &str) -> Option<&'static str> {
    RENAMED
        .iter()
        .find(|(o, name, _)| *o == owner && *name == old)
        .map(|(_, _, new)| *new)
}

/// The file and the new name of a top-level standard-library function
/// that `old` used to name.
pub fn renamed_top_level(old: &str) -> Option<(&'static str, &'static str)> {
    RENAMED
        .iter()
        .find(|(owner, name, _)| owner.starts_with('@') && *name == old)
        .map(|(owner, _, new)| (*owner, *new))
}

/// The note every renamed name's diagnostic carries.
pub fn renamed_note(old: &str, new: &str) -> String {
    format!(
        "`{old}` is now `{new}`: every standard-library function's name starts with a verb, which says what it does."
    )
}

#[cfg(test)]
mod tests {
    use super::{MOVED, RENAMED, RENAMED_TYPES};
    use crate::{DefKind, Program, analyze};

    /// Each renamed type's new name is exported by its file, and its old
    /// one is gone: a fix that offered a type the file doesn't have, or a
    /// hint for one it still has, would be wrong.
    #[test]
    fn every_renamed_type_is_exported_under_its_new_name_only() {
        let program = Program::new();
        let analysis = analyze(&program);
        let exports = |module: &str, name: &str| {
            analysis.defs_named(name).any(|(_, def)| {
                def.exported
                    && matches!(def.kind, DefKind::Type)
                    && program.info(def.file).module == module
            })
        };
        for (module, old, new, _) in RENAMED_TYPES {
            assert!(exports(module, new), "`{module}` doesn't export `{new}`");
            assert!(!exports(module, old), "`{module}` still exports `{old}`");
        }
    }

    /// Each moved name is exported by the file the table says it moved
    /// to, and is gone from the one it left: a fix that imported it from
    /// a file that doesn't have it would be wrong.
    #[test]
    fn every_moved_name_is_where_the_table_says() {
        let program = Program::new();
        let analysis = analyze(&program);
        let exports = |module: &str, name: &str| {
            analysis
                .defs_named(name)
                .any(|(_, def)| def.exported && program.info(def.file).module == module)
        };
        for (from, name, to, _) in MOVED {
            assert!(exports(to, name), "`{to}` doesn't export `{name}`");
            assert!(!exports(from, name), "`{from}` still exports `{name}`");
        }
    }

    /// Each rename's new name is declared where the table says, and its
    /// old one is gone from there: a fix that offered a name the library
    /// doesn't have, or a hint for a name it still has, would be wrong.
    #[test]
    fn every_rename_names_what_the_library_declares() {
        let program = Program::new();
        let analysis = analyze(&program);
        let declared = |owner: &str, name: &str| {
            let (lookup, member) = if owner.starts_with('@') {
                (name.to_string(), None)
            } else {
                (format!("{owner}.{name}"), Some(name))
            };
            let associated = analysis
                .defs_named(&lookup)
                .any(|(_, def)| matches!(&def.kind, DefKind::Associated { type_name } if type_name == owner));
            let member = member.is_some_and(|member| {
                analysis.defs_named(member).any(|(_, def)| {
                    matches!(&def.kind, DefKind::SelfFunction { type_name, .. } if type_name == owner)
                })
            });
            let top_level = owner.starts_with('@')
                && analysis.defs_named(name).any(|(_, def)| {
                    def.exported
                        && def.kind == DefKind::Function
                        && program.info(def.file).module == owner
                });
            associated || member || top_level
        };
        for (owner, old, new) in RENAMED {
            assert!(
                declared(owner, new),
                "`{owner}` has no `{new}`, which `{old}` was renamed to"
            );
            assert!(
                !declared(owner, old),
                "`{owner}` still has `{old}`, renamed to `{new}`"
            );
        }
    }
}
