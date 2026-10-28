//! The `skate explain` program: explains a diagnostic code.

use std::process::ExitCode;

use clap::Parser;
use skate_cli::CommonArgs;

/// Explain a diagnostic code in detail, with examples and fixes
#[derive(Parser)]
#[command(name = "skate explain", bin_name = "skate explain", version)]
struct Args {
    /// The diagnostic code, e.g. E0001
    code: String,

    #[command(flatten)]
    common: CommonArgs,
}

fn main() -> ExitCode {
    let _args = Args::parse();
    skate_cli::not_implemented("explain")
}
