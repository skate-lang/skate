//! The `skate explain` program: explains a diagnostic code, or every
//! setting `skate.toml` can have.

use std::process::ExitCode;

use clap::Parser;
use skate_cli::{CommonArgs, Format, Output, exit};
use skate_diagnostics::catalogue::{self, CATALOGUE};

/// Explain a diagnostic code in detail, with examples and fixes
///
/// `skate explain config` prints a `skate.toml` listing every setting
/// with what it does and its default, commented out.
#[derive(Parser)]
#[command(
    name = "skate explain",
    bin_name = "skate explain",
    version,
    disable_help_flag = true
)]
struct Args {
    /// The diagnostic code, e.g. E0101 (case and the leading E are
    /// optional), or `config` for every `skate.toml` setting
    #[arg(required_unless_present = "list")]
    code: Option<String>,

    /// List every documented code with its title
    #[arg(long, conflicts_with = "code")]
    list: bool,

    #[command(flatten)]
    common: CommonArgs,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let output = Output::detect(&args.common);
    if args.list {
        list(&output);
        return ExitCode::from(exit::SUCCESS);
    }
    // `config` is the one topic that isn't a code: no code is a word.
    if args.code.as_deref() == Some("config") {
        let example = skate_config::example();
        match output.format {
            Format::Json => println!(
                "{{\"topic\":\"config\",\"explanation\":{}}}",
                json_string(&example)
            ),
            Format::Human => print!("{example}"),
        }
        return ExitCode::from(exit::SUCCESS);
    }
    let code = normalise(args.code.as_deref().unwrap_or(""));
    match catalogue::explain(&code) {
        Some(explanation) => {
            match output.format {
                Format::Json => println!(
                    "{{\"code\":{},\"title\":{},\"explanation\":{}}}",
                    json_string(&code),
                    json_string(catalogue::title(&explanation)),
                    json_string(&explanation)
                ),
                Format::Human => print!("{explanation}"),
            }
            ExitCode::from(exit::SUCCESS)
        }
        None => {
            eprintln!("error: `{code}` isn't a documented Skate diagnostic code");
            let similar: Vec<&str> = CATALOGUE
                .iter()
                .map(|(name, _)| *name)
                .filter(|name| close(name, &code))
                .collect();
            if !similar.is_empty() {
                eprintln!("  Did you mean {}?", similar.join(", "));
            }
            eprintln!("Run `skate explain --list` to see every code.");
            ExitCode::from(exit::FAILURE)
        }
    }
}

/// `e101`, `0101` and `E0101` all mean `E0101`.
fn normalise(code: &str) -> String {
    let code = code.trim().to_uppercase();
    let (prefix, digits) = match code.chars().next() {
        Some(c) if c.is_ascii_alphabetic() => (c.to_string(), code[1..].to_string()),
        _ => ("E".to_string(), code.clone()),
    };
    if digits.chars().all(|c| c.is_ascii_digit()) && !digits.is_empty() && digits.len() < 4 {
        return format!("{prefix}{digits:0>4}");
    }
    format!("{prefix}{digits}")
}

/// Codes that differ from `code` in at most one character.
fn close(name: &str, code: &str) -> bool {
    name.len() == code.len()
        && name
            .chars()
            .zip(code.chars())
            .filter(|(a, b)| a != b)
            .count()
            <= 1
}

fn list(output: &Output) {
    match output.format {
        Format::Json => {
            let items: Vec<String> = CATALOGUE
                .iter()
                .map(|(code, explanation)| {
                    format!(
                        "{{\"code\":{},\"title\":{}}}",
                        json_string(code),
                        json_string(catalogue::title(explanation))
                    )
                })
                .collect();
            println!("[{}]", items.join(","));
        }
        Format::Human => {
            for (code, explanation) in CATALOGUE {
                println!("{code}  {}", catalogue::title(explanation));
            }
        }
    }
}

fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
