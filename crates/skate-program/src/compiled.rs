//! A compiled program as a file: what `skate build` writes (a `.sk8r`)
//! and a server loads without the source.
//!
//! The file is a header and the program: `SK8R`, the bytecode format's
//! fingerprint ([`skate_bytecode::FORMAT`]), the version of Skate that
//! wrote it, then the program encoded with `postcard` and packed with
//! zstd, always. The header isn't packed, so a file from a different
//! build of Skate is refused by its fingerprint before any of it is
//! unpacked, and says which version wrote it, so the answer ("run
//! `skate build` again with this one") is in the message. A file from
//! before packing has another fingerprint, so it's refused the same way.

use serde::{Deserialize, Serialize};
use skate_bytecode::Code;

/// The four bytes a compiled program file starts with.
const MAGIC: &[u8; 4] = b"SK8R";

/// How hard the program is packed: zstd's level 19. Packing the docs
/// site (1.8 MB) takes about 0.2 s, once per build, and leaves 15% of
/// it; unpacking is as fast at any level, under a millisecond for it.
const LEVEL: i32 = 19;

/// The largest zstd window written or read, as a power of two: 8 MiB.
/// Level 19 chooses it for a large program anyway; it's set on both
/// sides so a frame's header can't ask the reader for a larger one.
const WINDOW_LOG: u32 = 23;

/// The most a `.sk8r` unpacks to: 256 MB, over a hundred times the docs
/// site and four files at the embedding limit. A size the file claims
/// isn't trusted: unpacking stops here, so a crafted file can't take
/// more memory than this, and `skate build` refuses a larger program,
/// which nothing could read back.
pub const MAX_UNPACKED: usize = 256 << 20;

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

/// Why a program can't be written as a `.sk8r`: it's larger than
/// [`MAX_UNPACKED`] before packing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooLarge {
    pub bytes: usize,
}

impl std::fmt::Display for TooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the program is {} once built, more than the {} a `.sk8r` may hold; embed fewer or smaller files, and serve the large ones from the disk",
            skate_semantics::embed::size(self.bytes as u64),
            skate_semantics::embed::size(MAX_UNPACKED as u64)
        )
    }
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
            // The same version is another build of it: `main` before and
            // after a change to the format.
            ReadError::OtherBuild { version } if version == VERSION => write!(
                f,
                "this was built by another build of Skate {version}, whose bytecode this one can't read; run `skate build` again with this one"
            ),
            ReadError::OtherBuild { version } => write!(
                f,
                "this was built by Skate {version}, whose bytecode this Skate ({VERSION}) can't read; run `skate build` again with this version"
            ),
            ReadError::Damaged(reason) => write!(
                f,
                "this compiled program is damaged or incomplete ({reason}); run `skate build` again"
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

    /// The program as the bytes of a `.sk8r` file: the header, then the
    /// program packed with zstd. Refused past [`MAX_UNPACKED`], which no
    /// reader would unpack.
    pub fn to_bytes(&self) -> Result<Vec<u8>, TooLarge> {
        let payload = postcard::to_allocvec(self).expect("a compiled program encodes");
        if payload.len() > MAX_UNPACKED {
            return Err(TooLarge {
                bytes: payload.len(),
            });
        }
        let mut out = Vec::with_capacity(payload.len() / 4 + 64);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&skate_bytecode::FORMAT.to_le_bytes());
        let version = VERSION.as_bytes();
        out.extend_from_slice(&(version.len() as u16).to_le_bytes());
        out.extend_from_slice(version);
        Ok(pack(&payload, out))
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
        let payload = unpack(payload, MAX_UNPACKED)?;
        let (compiled, extra) = postcard::take_from_bytes(&payload)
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

/// `payload` packed as one zstd frame after `out`: with its checksum,
/// since the bytecode has no hash of its own, and its size.
fn pack(payload: &[u8], out: Vec<u8>) -> Vec<u8> {
    // Writing to memory can't fail: if it does, the library is broken.
    let broken = "packing a program into memory";
    let mut encoder = zstd::stream::write::Encoder::new(out, LEVEL).expect(broken);
    encoder.include_checksum(true).expect(broken);
    encoder.include_contentsize(true).expect(broken);
    encoder
        .set_pledged_src_size(Some(payload.len() as u64))
        .expect(broken);
    encoder.window_log(WINDOW_LOG).expect(broken);
    std::io::Write::write_all(&mut encoder, payload).expect(broken);
    encoder.finish().expect(broken)
}

/// The program packed in `payload`, which must be exactly one zstd
/// frame, unpacked to at most `max` bytes. The size the frame claims
/// isn't used: the reader stops one byte past `max`.
fn unpack(payload: &[u8], max: usize) -> Result<Vec<u8>, ReadError> {
    use std::io::Read;
    let damaged = |what: &str| ReadError::Damaged(what.to_string());
    if !payload.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        return Err(damaged(
            "the program after its header isn't packed with zstd",
        ));
    }
    match zstd::zstd_safe::find_frame_compressed_size(payload) {
        Ok(size) if size == payload.len() => {}
        Ok(size) if size < payload.len() => return Err(damaged("bytes after the program")),
        // Its blocks run past the end of the file.
        Err(code) if zstd::zstd_safe::get_error_name(code).starts_with("Src size") => {
            return Err(damaged("the program is cut short"));
        }
        _ => return Err(damaged("the packed program doesn't unpack")),
    }
    let unreadable = |_| damaged("the packed program doesn't unpack");
    let mut decoder = zstd::stream::read::Decoder::with_buffer(payload)
        .map_err(unreadable)?
        .single_frame();
    decoder.window_log_max(WINDOW_LOG).map_err(unreadable)?;
    let mut out = Vec::new();
    decoder
        .take(max as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|error| {
            if error.to_string().contains("checksum") {
                damaged("the packed program doesn't match its checksum")
            } else {
                damaged("the packed program doesn't unpack")
            }
        })?;
    if out.len() > max {
        return Err(ReadError::Damaged(format!(
            "it unpacks to more than {}, more than `skate build` writes",
            skate_semantics::embed::size(max as u64)
        )));
    }
    Ok(out)
}

fn count(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The limit is exact to the byte: `max` bytes unpack and one more
    /// doesn't, whether or not the frame says its size. A frame that
    /// claims less than it holds is damaged, not cut to its claim.
    #[test]
    fn unpacking_stops_one_byte_past_the_limit() {
        let frame = |bytes: &[u8], size: bool| {
            let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 3).unwrap();
            encoder.include_contentsize(size).unwrap();
            if size {
                encoder
                    .set_pledged_src_size(Some(bytes.len() as u64))
                    .unwrap();
            }
            std::io::Write::write_all(&mut encoder, bytes).unwrap();
            encoder.finish().unwrap()
        };
        let program: Vec<u8> = (0..1000u32).map(|n| (n * 7 % 251) as u8).collect();
        for size in [true, false] {
            assert_eq!(unpack(&frame(&program, size), 1000).unwrap(), program);
            assert_eq!(
                unpack(&frame(&program, size), 999).unwrap_err(),
                ReadError::Damaged(
                    "it unpacks to more than 999 bytes, more than `skate build` writes".to_string()
                )
            );
        }
        // A single-segment frame of under 256 bytes holds its size in the
        // byte after its descriptor: claim 10 of 200.
        let mut claims = frame(&program[..200], true);
        assert_eq!((claims[4], claims[5]), (0x20, 200));
        claims[5] = 10;
        assert_eq!(
            unpack(&claims, 1000).unwrap_err(),
            ReadError::Damaged("the packed program doesn't unpack".to_string())
        );
    }
}
