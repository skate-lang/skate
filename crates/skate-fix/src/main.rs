//! The `skate fix` program: applies mechanical fixes suggested by
//! diagnostics.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use skate_cli::CommonArgs;

/// Apply the mechanical, meaning-preserving fixes that diagnostics suggest
#[derive(Parser)]
#[command(name = "skate fix", bin_name = "skate fix", version)]
struct Args {
    /// File or directory to fix
    path: PathBuf,

    #[command(flatten)]
    common: CommonArgs,
}

fn main() -> ExitCode {
    let _args = Args::parse();
    skate_cli::not_implemented("fix")
}
