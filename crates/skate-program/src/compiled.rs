//! A compiled program as a file: what `skate build` writes (a `.sk8r`)
//! and a server loads without the source.
//!
//! The file is a header and the program: `SK8R`, the bytecode format's
//! fingerprint ([`skate_bytecode::FORMAT`]), the version of Skate that
//! wrote it, then the program encoded with `postcard`. A file from a
//! different build of Skate is refused by its fingerprint before any of
//! it is read, and says which version wrote it, so the answer ("build it
//! again with this one") is in the message.

use serde::{Deserialize, Serialize};
use skate_bytecode::Code;

/// The four bytes a compiled program file starts with.
const MAGIC: &[u8; 4] = b"SK8R";

/// The Skate version that wrote a file, for the message when another
/// can't read it.
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A compiled program, without the source it came from.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Compiled {
    pub code: Code,
    /// Each file's import path and its file name (`lib.users`,
    /// `src/lib/users.sk8`), for finding a function by file.
    pub files: Vec<(String, String)>,
    /// The entrypoint's import path, if the project has one.
    pub entrypoint: Option<String>,
    /// The entrypoint's exported `app`, the `Application` a server
    /// serves, by its index among the top-level constants; or, when
    /// there's none, what to add.
    pub app: Result<u32, NoApp>,
    /// The packages compiled in, as the lock recorded them: a built
    /// program says exactly which code it holds and what that code may
    /// do, with no cache or lock beside it.
    pub packages: Vec<CompiledPackage>,
    /// The project's `skate.toml` as it was built, which a server runs a
    /// `.sk8r` under: a built program is the code and its reviewed
    /// settings, and a deployment adds only environment variables and
    /// `--profile`. `None` only for a program compiled to run at once
    /// from source, which reads the file itself.
    pub config: Option<CompiledConfig>,
    /// The scripts `skate.toml` declares, in its order: what `skate run
    /// app.sk8r <name>` runs.
    pub scripts: Vec<CompiledScript>,
}

/// A script the program holds: a file's exported `main`, and what its
/// command line takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompiledScript {
    /// Its name under `[scripts]`, or `None` for a file run by its path.
    pub name: Option<String>,
    /// Its file's import path and file name.
    pub module: String,
    pub file: String,
    /// `main`'s symbol in the bytecode.
    pub main: String,
    pub parameters: Vec<ScriptParameter>,
    /// `main` returns a `Result`, so it can fail, not only panic.
    pub returns_result: bool,
    /// `main`'s `///` comment, as Markdown: the top of `--help`.
    pub doc: Option<String>,
}

/// One of a script's parameters: one command-line argument.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptParameter {
    pub name: String,
    /// What its text is read as, by the decoder a form's fields use.
    pub ty: skate_bytecode::TypeDesc,
    /// The type as the program writes it, for `--help` and a refusal.
    pub shown: String,
    /// Its default, when it has one: then it's an option, given as
    /// `--name value` or left out. Without one it's positional.
    pub default: Option<ScriptDefault>,
}

/// A script parameter's default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptDefault {
    /// The symbol of the function computing it from the parameters
    /// before it.
    pub function: String,
    /// As written, for `--help`.
    pub written: String,
}

impl ScriptParameter {
    /// Whether it's a flag: `--name` alone means `true`.
    pub fn is_flag(&self) -> bool {
        use skate_bytecode::TypeDesc;
        let boolean = |ty: &TypeDesc| matches!(ty, TypeDesc::Bool | TypeDesc::BoolLiteral(_));
        match &self.ty {
            TypeDesc::Union(members) => members
                .iter()
                .all(|m| boolean(m) || matches!(m, TypeDesc::Null)),
            ty => boolean(ty),
        }
    }

    /// Whether it repeats: an array, given once per value.
    pub fn repeats(&self) -> bool {
        matches!(self.ty, skate_bytecode::TypeDesc::Array(_))
    }
}

/// A `skate.toml` carried in a compiled program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompiledConfig {
    pub text: String,
    /// SHA-256 of `text`, checked when the program is read: a changed
    /// byte would run under settings nobody reviewed.
    pub hash: [u8; 32],
}

impl CompiledConfig {
    pub fn new(text: String) -> CompiledConfig {
        let hash = skate_semantics::embed::sha256(text.as_bytes());
        CompiledConfig { text, hash }
    }
}

/// Why a program has nothing to serve: its entrypoint exports no `app`.
/// Not judged by `skate check`, which doesn't know which command will
/// run the file (a library's `src/index.sk8` has none); `skate serve`
/// and `skate build` refuse it (E0727).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoApp {
    /// The entrypoint's file name, or `None` when the project has none.
    pub file: Option<String>,
    /// The line that serves it, built from what the file has.
    pub line: String,
    /// A function the line uses that the file doesn't have yet, written
    /// out, when it has none of the request's shape.
    pub function: Option<String>,
    /// What the line needs from `@skate.http` that the file doesn't
    /// import.
    pub imports: Vec<String>,
}

impl NoApp {
    /// E0727, as `skate serve` and `skate build` refuse the program.
    pub fn diagnostic(&self) -> skate_diagnostics::Diagnostic {
        let Some(file) = &self.file else {
            return skate_diagnostics::Diagnostic::error(
                "E0727",
                "the project has nothing to serve",
            )
            .note("The server serves the `Application` that the entrypoint exports as `app`, and the project has no entrypoint.")
            .help("create the file `[project] entrypoint` names in `skate.toml`: `src/index.sk8`, unless it names another");
        };
        let mut help = format!("add `{}` to {file}", self.line);
        if let Some(function) = &self.function {
            help.push_str(&format!(", with the function it serves: `{function}`"));
        }
        let imports: Vec<String> = self
            .imports
            .iter()
            .map(|name| format!("`{name}`"))
            .collect();
        match imports.as_slice() {
            [] => {}
            [one] => help.push_str(&format!(", importing {one} from `@skate.http`")),
            [rest @ .., last] => help.push_str(&format!(
                ", importing {} and {last} from `@skate.http`",
                rest.join(", ")
            )),
        }
        skate_diagnostics::Diagnostic::error("E0727", format!("{file} has nothing to serve"))
            .note("The server serves the `Application` that the entrypoint exports as `app`: it holds the context every request is given and the function that answers one.")
            .help(help)
    }
}

/// A package in a compiled program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompiledPackage {
    pub name: String,
    pub version: String,
    /// Its tree hash (`docs/0.4/tools/lock-file.md`); empty for a
    /// library read in place through a path dependency, which the lock
    /// records by its folder alone.
    pub hash: String,
    pub capabilities: Vec<String>,
}

/// Why a file couldn't be read as a compiled program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// It doesn't start with `SK8R`.
    NotCompiled,
    /// Another build of Skate wrote it.
    OtherBuild { version: String },
    /// The header is right and the rest isn't: damaged or cut short.
    Damaged(String),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::NotCompiled => write!(
                f,
                "this isn't a compiled Skate program: one starts with `SK8R`, as `skate build` writes it"
            ),
            ReadError::OtherBuild { version } => write!(
                f,
                "this was built by Skate {version}, whose bytecode this Skate ({VERSION}) can't read; build it again with this version"
            ),
            ReadError::Damaged(reason) => write!(
                f,
                "this compiled program is damaged or incomplete ({reason}); build it again"
            ),
        }
    }
}

impl Compiled {
    /// What the program is, in a line: what `skate check app.sk8r` prints
    /// and a listing starts with. Only the project's own files and
    /// functions are counted, not the standard library's.
    pub fn describe(&self) -> String {
        let own: Vec<&str> = self
            .files
            .iter()
            .filter(|(module, _)| !module.starts_with('@'))
            .map(|(_, name)| name.as_str())
            .collect();
        let functions = self
            .code
            .functions
            .iter()
            .filter(|f| {
                f.native.is_none()
                    && self
                        .code
                        .files
                        .get(f.file as usize)
                        .is_some_and(|file| own.contains(&file.as_str()))
            })
            .count();
        let serves = match &self.app {
            Ok(_) => "serves `app`",
            Err(_) => "no `app` to serve",
        };
        let packages = if self.packages.is_empty() {
            String::new()
        } else {
            format!(", {}", count(self.packages.len(), "package"))
        };
        // So a `.sk8r` that jumped from 40 KB to 9 MB explains itself.
        let embedded = if self.code.embedded.is_empty() {
            String::new()
        } else {
            let bytes: usize = self.code.embedded.iter().map(|f| f.contents.len()).sum();
            format!(
                ", {} ({})",
                count(self.code.embedded.len(), "embedded file"),
                skate_semantics::embed::size(bytes as u64)
            )
        };
        format!(
            "bytecode from Skate {VERSION}, {serves}, {}, {}{packages}{embedded}",
            count(own.len(), "file"),
            count(functions, "function")
        )
    }

    /// A short name for the code, the first 12 hex digits of a SHA-256
    /// of the bytecode and what's needed to call it, without the
    /// `skate.toml` a `.sk8r` carries: the server's log names the code it
    /// runs by it, so a reload says whether the code changed. Moving a
    /// line changes it, since the bytecode records where each
    /// instruction came from.
    pub fn version(&self) -> String {
        let code = postcard::to_allocvec(&(&self.code, &self.files, &self.entrypoint, &self.app))
            .expect("a compiled program encodes");
        skate_semantics::embed::sha256(&code)[..6]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// The program as the bytes of a `.sk8r` file.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&skate_bytecode::FORMAT.to_le_bytes());
        let version = VERSION.as_bytes();
        out.extend_from_slice(&(version.len() as u16).to_le_bytes());
        out.extend_from_slice(version);
        let payload = postcard::to_allocvec(self).expect("a compiled program encodes");
        out.extend_from_slice(&payload);
        out
    }

    /// Reads the bytes of a `.sk8r` file. The bytecode isn't verified
    /// here; loading it does that, as for any program.
    pub fn from_bytes(bytes: &[u8]) -> Result<Compiled, ReadError> {
        let rest = bytes.strip_prefix(MAGIC).ok_or(ReadError::NotCompiled)?;
        let damaged = |what: &str| ReadError::Damaged(what.to_string());
        let (format, rest) = rest
            .split_at_checked(8)
            .ok_or_else(|| damaged("no format"))?;
        let (length, rest) = rest
            .split_at_checked(2)
            .ok_or_else(|| damaged("no version"))?;
        let length = u16::from_le_bytes([length[0], length[1]]) as usize;
        let (version, payload) = rest
            .split_at_checked(length)
            .ok_or_else(|| damaged("the version is cut short"))?;
        let format = u64::from_le_bytes(format.try_into().expect("eight bytes"));
        if format != skate_bytecode::FORMAT {
            return Err(ReadError::OtherBuild {
                version: String::from_utf8_lossy(version).into_owned(),
            });
        }
        let (compiled, extra) = postcard::take_from_bytes(payload)
            .map_err(|error| ReadError::Damaged(error.to_string()))?;
        if !extra.is_empty() {
            return Err(damaged("bytes after the program"));
        }
        let compiled: Compiled = compiled;
        if let Some(config) = &compiled.config
            && skate_semantics::embed::sha256(config.text.as_bytes()) != config.hash
        {
            return Err(damaged("its `skate.toml` doesn't match its hash"));
        }
        // An embedded file is served as it was read: bytes changed since
        // would go out under the old `ETag`.
        for file in &compiled.code.embedded {
            if skate_semantics::embed::sha256(&file.contents) != file.hash {
                return Err(ReadError::Damaged(format!(
                    "the embedded file `{}` doesn't match its hash",
                    file.path
                )));
            }
        }
        Ok(compiled)
    }
}

fn count(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}
