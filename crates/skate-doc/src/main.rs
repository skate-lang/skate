//! The `skate doc` program: prints a standard-library file's
//! documentation as a Markdown page.

use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_doc::Refusal;

/// Print a standard-library file's documentation as Markdown
///
/// The page is written from the file's doc comments: `//!` describes the
/// file and holds its recipes, and `///` each item. It's printed on
/// standard output; `make docs` writes it to `docs/<minor>/std/`.
///
///   skate doc packages/skate/command.sk8 --name @skate.command
#[derive(Parser)]
#[command(
    name = "skate doc",
    bin_name = "skate doc",
    version,
    disable_help_flag = true
)]
struct Args {
    /// The file to document, or `-` to read it from standard input
    path: PathBuf,

    /// The file's import path, such as `@skate.command`
    #[arg(long, value_name = "ID")]
    name: String,

    /// The level the page's title takes, 1 to 6; every heading below it
    /// moves down as much, stopping at `######`
    #[arg(long, value_name = "LEVEL", default_value_t = 1,
          value_parser = clap::value_parser!(u8).range(1..=6))]
    top_heading: u8,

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
    let (display, source) = match read_source(&args.path) {
        Ok(read) => read,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(exit::FAILURE);
        }
    };
    match skate_doc::render_page(&args.name, &display, &source, usize::from(args.top_heading)) {
        Ok(page) => {
            print!("{page}");
            ExitCode::from(exit::SUCCESS)
        }
        Err(Refusal::UnknownName(message)) => {
            eprintln!("error: {message}");
            ExitCode::from(exit::USAGE)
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

/// The file's name for messages, and its text.
fn read_source(path: &PathBuf) -> Result<(String, String), String> {
    if path.as_os_str() == "-" {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|error| format!("couldn't read standard input: {error}"))?;
        return Ok(("<stdin>".to_string(), text));
    }
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("couldn't read {}: {error}", path.display()))?;
    Ok((path.display().to_string(), text))
}
