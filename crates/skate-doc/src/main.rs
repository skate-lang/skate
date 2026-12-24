//! The `skate doc` program: prints a file's documentation as a Markdown
//! page, a project's file or the standard library's.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_doc::Refusal;

/// Print a file's documentation as Markdown
///
/// The page comes from the file's doc comments: `//!` describes the file
/// and holds its recipes, and `///` describes each item. The page's
/// title is the file's import path in its project (the nearest
/// `skate.toml` above the file whose source folder holds it). The
/// command checks the whole project first, then prints the page on
/// standard output.
///
///   skate doc src/lib/users.sk8
///
/// A standard-library file is named by its path under `packages/skate/`;
/// `make docs` writes each one's page to `docs/<minor>/std/`.
#[derive(Parser)]
#[command(
    name = "skate doc",
    bin_name = "skate doc",
    version,
    disable_help_flag = true
)]
struct Args {
    /// The `.sk8` file to document
    path: PathBuf,

    /// The heading level of the page's title, 1 to 6. Every heading below
    /// it moves down by as many levels, stopping at `######`
    #[arg(long, value_name = "LEVEL", default_value_t = 1,
          value_parser = clap::value_parser!(u8).range(1..=6))]
    top_heading: u8,

    /// Gone: a page is named by its file's path. Refused with that fix.
    #[arg(long, value_name = "ID", hide = true)]
    name: Option<String>,

    #[command(flatten)]
    common: CommonArgs,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let output = Output::detect(&args.common);
    if output.format == Format::Json {
        eprintln!(
            "error: `skate doc` writes Markdown, and has no JSON form yet: leave out `--format json`"
        );
        return ExitCode::from(exit::USAGE);
    }
    if let Some(name) = &args.name {
        eprintln!(
            "error: `--name` was removed: a page is named by where its file is, so leave out \
             `--name {name}` and give the file's path alone, `skate doc {}`",
            args.path.display()
        );
        return ExitCode::from(exit::USAGE);
    }
    match skate_doc::render_page(&args.path, usize::from(args.top_heading)) {
        Ok(page) => {
            print!("{page}");
            ExitCode::from(exit::SUCCESS)
        }
        Err(Refusal::Path(message)) => {
            eprintln!("error: {message}");
            ExitCode::from(exit::USAGE)
        }
        Err(Refusal::Unreadable(message)) => {
            eprintln!("error: {message}");
            ExitCode::from(exit::FAILURE)
        }
        Err(Refusal::Problems { files, diagnostics }) => {
            skate_cli::report(&diagnostics, &files, &output);
            if !output.quiet {
                eprintln!("No page was written: fix the problems above and run `skate doc` again.");
            }
            ExitCode::from(exit::FAILURE)
        }
    }
}
