//! A compiled program: the bytecode, and what's needed to run it. It's
//! only ever in memory. What `skate build` writes is the source it's
//! compiled from ([`mod@crate::bundle`]).

use serde::{Deserialize, Serialize};
use skate_bytecode::Code;

/// This Skate's version, which a built file's header names.
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A compiled program, without the source it came from.
#[derive(Debug, Clone)]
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
#[derive(Debug, Clone, PartialEq)]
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
#[derive(Debug, Clone, PartialEq)]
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
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// A `skate.toml` built into a compiled program.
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
            .help("create the file that `[project] entrypoint` names in `skate.toml`, which is `src/index.sk8` by default");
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
            [one, other] => {
                help.push_str(&format!(", importing {one} and {other} from `@skate.http`"));
            }
            [rest @ .., last] => help.push_str(&format!(
                ", importing {}, and {last} from `@skate.http`",
                rest.join(", ")
            )),
        }
        skate_diagnostics::Diagnostic::error("E0727", format!("{file} has nothing to serve"))
            .note("The server serves the `Application` that the entrypoint exports as `app`. It holds the function that answers a request, and the context that every request is given.")
            .help(help)
    }
}

/// A package in a compiled program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledPackage {
    pub name: String,
    pub version: String,
    /// Its tree hash (`tools/lock-file#tree-hash`); empty for a
    /// library read in place through a path dependency, which the lock
    /// records by its folder alone.
    pub hash: String,
    pub capabilities: Vec<String>,
}

impl Compiled {
    /// What the program is, in a line: what `skate check app.sk8r` prints
    /// after who built it, and a listing starts with after who compiled
    /// it. Only the project's own files and functions are counted, not
    /// the standard library's.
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
        // Shows why a `.sk8r` grew, from 40 KB to 9 MB for example.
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
            "{serves}, {}, {}{packages}{embedded}",
            count(own.len(), "file"),
            count(functions, "function")
        )
    }

    /// A short name for the code, the first 12 hex digits of a SHA-256
    /// of the bytecode and what's needed to call it, without the
    /// `skate.toml` built into a `.sk8r`: the server's log names the code it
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
}

fn count(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}
