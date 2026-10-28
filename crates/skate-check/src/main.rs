//! The `skate check` program: reports errors in .sk8 files.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use skate_cli::CommonArgs;

/// Report errors in .sk8 files
#[derive(Parser)]
#[command(name = "skate check", bin_name = "skate check", version)]
struct Args {
    /// File or directory to check
    path: PathBuf,

    #[command(flatten)]
    common: CommonArgs,
}

fn main() -> ExitCode {
    let _args = Args::parse();
    skate_cli::not_implemented("check")
}
