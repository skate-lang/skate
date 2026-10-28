//! The `skate lsp` program: the Skate language server.

use std::process::ExitCode;

use clap::Parser;

/// Run the Skate language server over stdin and stdout
///
/// Editors start this themselves; it isn't meant to be run by hand.
#[derive(Parser)]
#[command(name = "skate lsp", bin_name = "skate lsp", version)]
struct Args {}

fn main() -> ExitCode {
    let _args = Args::parse();
    skate_cli::not_implemented("lsp")
}
