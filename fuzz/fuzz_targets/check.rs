//! `check` checks any text as a one-file program, `src/index.sk8`,
//! against the standard library: the checker never panics, and a
//! program it accepts with no errors compiles to bytecode that the
//! loader's verifier accepts. Code that checks but can't be lowered
//! must say so as a diagnostic (E0800), never by a panic later.
//!
//! The standard library is checked once, by the first input, and kept
//! (see `skate_semantics::analyze`), so each input after it costs only
//! its own file: still slower than `parse`, as checking is. Seeds are
//! the corpus's `.sk8` files, copied into `fuzz/corpus/check` by
//! `make fuzz`.

#![no_main]

use libfuzzer_sys::fuzz_target;
use skate_diagnostics::Level;
use skate_semantics::{Program, analyze};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let mut program = Program::new();
    program.add_file("index", "src/index.sk8", text.to_string());
    let analysis = analyze(&program);
    if analysis
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.level == Level::Error)
    {
        return;
    }
    let code = skate_compile::compile(&program, &analysis, &skate_compile::Options::default());
    if let Err(error) = skate_bytecode::verify(&code) {
        panic!("checked cleanly, and the verifier refused its bytecode: {error}\n{text}");
    }
});
