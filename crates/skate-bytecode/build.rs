//! The bytecode format's fingerprint: a hash of the source of every type
//! a compiled program file holds, so a file is read only by the build of
//! Skate whose types wrote it. Generated rather than a number someone
//! bumps by hand, which is the number nobody remembers to bump.
//!
//! Strict: a change to a comment in these files changes it too, and
//! files built before it are refused. Refusing a file that would have
//! read correctly costs a rebuild; reading one that doesn't would run a
//! different program.

use std::path::Path;

// `compiled.rs` holds what a `.sk8r` carries beside the bytecode (its
// files, packages and settings): a change there changes the file too.
const SOURCES: &[&str] = &[
    "src/op.rs",
    "src/code.rs",
    "../skate-html/src/lib.rs",
    "../skate-program/src/compiled.rs",
];

fn main() {
    // FNV-1a: stable across Rust versions, unlike `DefaultHasher`.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for source in SOURCES {
        println!("cargo:rerun-if-changed={source}");
        let text = std::fs::read(Path::new(source)).expect("a source of the bytecode format");
        for byte in source.bytes().chain(text) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    let out = Path::new(&std::env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("format.rs");
    std::fs::write(
        out,
        format!("/// The bytecode format's fingerprint (see `build.rs`).\npub const FORMAT: u64 = {hash:#018x};\n"),
    )
    .expect("the fingerprint is written");
}
