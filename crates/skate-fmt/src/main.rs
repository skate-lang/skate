//! The `skate fmt` program: formats .sk8 files canonically.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use skate_cli::CommonArgs;

/// Format .sk8 files in the one canonical Skate style
#[derive(Parser)]
#[command(name = "skate fmt", bin_name = "skate fmt", version)]
struct Args {
    /// File or directory to format
    path: PathBuf,

    #[command(flatten)]
    common: CommonArgs,
}

fn main() -> ExitCode {
    let _args = Args::parse();
    skate_cli::not_implemented("fmt")
}
