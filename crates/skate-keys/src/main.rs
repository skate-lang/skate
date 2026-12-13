//! The `skate keys` program: makes a new key for `@skate.crypto`, so a
//! deployment needs no other tool. macOS's `openssl` (LibreSSL) can't
//! make an ML-DSA key at all.
//!
//! A key is printed, not written to a file: it belongs in the
//! deployment's environment or secret store, and where that is isn't
//! this program's to guess.

use std::process::ExitCode;

use clap::{Parser, ValueEnum};
use skate_cli::{CommonArgs, Format, exit};

/// Make a new key for `@skate.crypto`
///
/// `skate keys encryption` prints a key for `EncryptionKey.parse`: 32
/// random bytes in base64. `skate keys signing` prints an ML-DSA-87 key
/// pair for `SigningKey.parse` and `VerifyingKey.parse`: the private key,
/// then the public one, as PEM. Keep a private key in the environment or
/// a secret store, never in the project.
#[derive(Parser)]
#[command(
    name = "skate keys",
    bin_name = "skate keys",
    version,
    disable_help_flag = true
)]
struct Args {
    /// The kind of key: `encryption` or `signing`
    #[arg(value_enum)]
    kind: Kind,

    #[command(flatten)]
    common: CommonArgs,
}

#[derive(ValueEnum, Clone, Copy)]
enum Kind {
    /// A key for `EncryptionKey.parse`
    Encryption,
    /// An ML-DSA-87 key pair for `SigningKey.parse` and `VerifyingKey.parse`
    Signing,
}

fn main() -> ExitCode {
    let args = Args::parse();
    // A key is text a person copies into a secret store: refused, not
    // ignored, so a script asking for JSON isn't handed a PEM.
    if args.common.format == Format::Json {
        eprintln!(
            "error: `skate keys` prints a key as text and has no JSON form: leave out `--format json`"
        );
        return ExitCode::from(exit::USAGE);
    }
    let made = match args.kind {
        Kind::Encryption => skate_std::new_encryption_key().map(|key| format!("{key}\n")),
        Kind::Signing => {
            skate_std::new_signing_key().map(|(private, public)| format!("{private}{public}"))
        }
    };
    match made {
        Ok(text) => {
            print!("{text}");
            if !args.common.quiet && matches!(args.kind, Kind::Signing) {
                eprintln!(
                    "The first block is the private key: keep it secret, in the environment or a secret store. The second is the public key, for whoever checks the signatures."
                );
            }
            ExitCode::from(exit::SUCCESS)
        }
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(exit::FAILURE)
        }
    }
}
