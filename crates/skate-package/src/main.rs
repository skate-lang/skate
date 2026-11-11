//! The `skate package` program.

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use skate_cli::{CommonArgs, exit};
use skate_package::Options;

/// Add, remove, fetch and upgrade a project's packages
///
/// Every command checks what each package's code needs (its
/// capabilities) against what the project allows it, refuses versions
/// younger than `minimumReleaseAge`, and writes `skate.toml` and
/// `skate.lock`. Nothing a package contains is ever run: there are no
/// install scripts.
#[derive(Parser)]
#[command(
    name = "skate package",
    bin_name = "skate package",
    version,
    disable_help_flag = true
)]
struct Args {
    #[command(subcommand)]
    command: Command,

    #[command(flatten)]
    common: CommonArgs,
}

#[derive(Subcommand)]
enum Command {
    /// Add a package, or change its version: `add @acme.billing <git url> [1.4.0]`
    Add {
        /// `@scope.name`
        name: String,
        /// The repository: `https://…` or `ssh://…`
        git: String,
        /// A version (`1.4.0`, the tag `v1.4.0`) or a full commit; the
        /// newest accepted version when left out
        version: Option<String>,
        /// Grant capabilities without asking: `--allow network,files`
        #[arg(long, value_delimiter = ',')]
        allow: Option<Vec<String>>,
        /// Accept this package's version even if it's younger than
        /// `minimumReleaseAge`, to test it early
        #[arg(long)]
        skip_release_age: bool,
    },
    /// Remove a package
    Remove {
        /// `@scope.name`
        name: String,
    },
    /// Put every locked package in the cache, writing `skate.lock` if it's
    /// missing or out of date
    Fetch,
    /// Report newer versions; `--write` moves each to its newest
    /// compatible one
    Upgrade {
        /// Apply the compatible versions
        #[arg(long)]
        write: bool,
        /// Grant capabilities an upgrade newly needs, without asking
        #[arg(long, value_delimiter = ',')]
        allow: Option<Vec<String>>,
    },
}

fn main() -> ExitCode {
    let args = Args::parse();
    let here = std::env::current_dir().expect("a working directory");
    let result = skate_package::find_project(&here).and_then(|root| match args.command {
        Command::Add {
            name,
            git,
            version,
            allow,
            skip_release_age,
        } => skate_package::add(
            &root,
            &name,
            &git,
            version.as_deref(),
            &Options {
                allow,
                skip_release_age: skip_release_age.then(|| name.clone()),
                adding: Some(name.clone()),
                interactive: skate_package::interactive(),
            },
        ),
        Command::Remove { name } => skate_package::remove(&root, &name),
        Command::Fetch => skate_package::fetch(&root),
        Command::Upgrade { write, allow } => skate_package::upgrade(
            &root,
            write,
            &Options {
                allow,
                interactive: skate_package::interactive(),
                ..Options::default()
            },
        ),
    });
    match result {
        Ok(outcome) => {
            if !args.common.quiet {
                for line in outcome.lines {
                    eprintln!("{line}");
                }
            }
            ExitCode::from(exit::SUCCESS)
        }
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(exit::FAILURE)
        }
    }
}
