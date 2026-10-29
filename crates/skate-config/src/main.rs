//! The `skate config` program: the annotated `skate.toml`.

use clap::Parser;

/// Show the settings `skate.toml` can have
///
/// With `--example`, prints a `skate.toml` listing every setting with
/// what it does and its default, commented out.
#[derive(Parser)]
#[command(name = "skate config", bin_name = "skate config", version)]
struct Args {
    /// Print the annotated `skate.toml`
    #[arg(long, required = true)]
    example: bool,
}

fn main() {
    let args = Args::parse();
    if args.example {
        print!("{}", skate_config::example());
    }
}
