//! A built program as a file: what `skate build` writes (a `.sk8r`) and
//! a server runs without the project's folder.
//!
//! It holds the program's **source**, not its bytecode: the files that
//! the entrypoint and the scripts reach, the project's and its
//! packages', with every file they embed, their message files, and
//! `skate.toml`. The Skate that runs it compiles it, with its own
//! standard library. So a file runs on any patch of the minor version
//! that built it, and a fix to the library reaches it with no rebuild.
//!
//! The file is a header and the program: `SK8R`, the format's number
//! ([`FORMAT`]), the version of Skate that wrote it, the most the
//! program unpacks to (`[project] buildSize`), then the program encoded
//! with `postcard` and packed with zstd, always. The header isn't
//! packed, so a file from another minor version is refused, by name,
//! before any of it is unpacked.
//!
//! **The types here are the format.** `postcard` writes no field names,
//! so a change to a field's type or place changes what a file means. A
//! patch release never changes them. When a minor version does, change
//! [`FORMAT`] with it; `tests/bundles.rs` reads a file kept from before.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use skate_diagnostics::Diagnostic;
use skate_semantics::embed::{Embedded, sha256};
use skate_semantics::{MessageFile, PackageInfo, Program, Project};

use crate::compiled::{Compiled, CompiledConfig, CompiledPackage, VERSION};
use crate::{LoadError, Tests};

/// The four bytes a built program starts with.
const MAGIC: &[u8; 4] = b"SK8R";

/// The number of the format the types below make. Skate 0.4 and before
/// wrote a 64-bit hash of its bytecode's types in the same place, so
/// each tells the other's file from its own.
pub const FORMAT: u64 = 1;

/// How hard the program is packed: zstd's level 19. Packing takes a
/// moment, once per build; unpacking is as fast at any level.
const LEVEL: i32 = 19;

/// The largest zstd window written or read, as a power of two: 8 MiB.
/// Level 19 chooses it for a large program anyway; it's set on both
/// sides so a frame's header can't ask the reader for a larger one.
const WINDOW_LOG: u32 = 23;

/// A program as `skate build` wrote it.
#[derive(Debug, Clone, PartialEq)]
pub struct Bundle {
    /// The version of Skate that built it, from its header.
    pub built_by: String,
    pub contents: Contents,
}

/// What a `.sk8r` holds after its header.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contents {
    /// The project's `skate.toml` as it was built, which the program runs
    /// under: a deployment adds only environment variables and
    /// `--profile`.
    pub config: CompiledConfig,
    /// The packages the project's own files may import.
    pub dependencies: Vec<String>,
    /// The packages whose files it holds.
    pub packages: Vec<BundledPackage>,
    pub files: Vec<BundledFile>,
    /// The entrypoint, by its index in `files`.
    pub entrypoint: Option<u32>,
    /// The scripts `skate.toml` declares, by name, each file by its index
    /// in `files`.
    pub scripts: Vec<(String, u32)>,
    pub embedded: Vec<BundledEmbed>,
    pub messages: Vec<BundledMessages>,
}

/// A `.sk8` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundledFile {
    /// The package it's from; `None` for the project's own.
    pub package: Option<String>,
    /// Its dotted path in the project or the package: `lib.users`.
    pub module: String,
    /// Its name in messages: `src/lib/users.sk8`.
    pub name: String,
    pub text: String,
}

/// A package, as the lock recorded it: a built program says exactly which
/// code it holds and what that code may do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundledPackage {
    pub name: String,
    pub version: String,
    /// The files a dependent may import.
    pub exports: Vec<String>,
    /// The packages its own files may import.
    pub dependencies: Vec<String>,
    /// What its manifest declares it needs.
    pub declared: Vec<String>,
    /// Its tree hash; empty for a library read in place through a path
    /// dependency.
    pub hash: String,
    /// What its code was found to use when it was locked, or, for a
    /// library read in place, when it was built.
    pub capabilities: Vec<String>,
}

/// A file that an `embedFile` or `embedFiles` call names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundledEmbed {
    /// The path or pattern as the call writes it.
    pub written: String,
    pub path: String,
    /// The package whose file embeds it; `None` for the project's.
    pub package: Option<String>,
    pub hash: [u8; 32],
    #[serde(with = "skate_bytecode::code_bytes")]
    pub contents: Vec<u8>,
}

/// A message file that an `addMessages` call reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundledMessages {
    /// The package whose file reads it; `None` for the project's.
    pub package: Option<String>,
    /// The prefix as the call writes it: `i18n/pages`.
    pub prefix: String,
    pub locale: String,
    /// `i18n/pages.fr.mf2`.
    pub path: String,
    pub text: String,
}

/// Why a program can't be written as a `.sk8r`: it's larger before
/// packing than `limit`, its `[project] buildSize`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooLarge {
    pub bytes: u64,
    pub limit: u64,
}

impl std::fmt::Display for TooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use skate_config::{LARGEST_BUILD_SIZE, show_size};
        let size = skate_semantics::embed::size(self.bytes);
        if self.bytes > LARGEST_BUILD_SIZE {
            return write!(
                f,
                "the program is {size} once built, more than the {} a `.sk8r` may hold; embed fewer or smaller files, and serve the large ones from the disk",
                show_size(LARGEST_BUILD_SIZE)
            );
        }
        // The size it needs, rounded up to a whole unit so the line reads
        // as one a person would write.
        let per: u64 = if self.bytes >= 1 << 20 {
            1 << 20
        } else {
            1 << 10
        };
        let needed = self.bytes.div_ceil(per).saturating_mul(per);
        let needed = show_size(needed.min(LARGEST_BUILD_SIZE));
        write!(
            f,
            "the program is {size} once built, more than `[project] buildSize = '{}'` allows; to build it, write `buildSize = '{needed}'` under `[project]` in `skate.toml`, or embed fewer or smaller files",
            show_size(self.limit)
        )
    }
}

/// Why a file couldn't be read as a built program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// It doesn't start with `SK8R`.
    NotBuilt,
    /// It was built for another minor version of Skate, by `version`.
    OtherMinor { version: String },
    /// Another build of this minor version wrote it, in a form this one
    /// can't read: `main` before and after a change to the format.
    OtherFormat { version: String },
    /// The header is right and the rest isn't: damaged or cut short.
    Damaged(String),
    /// It unpacks past `allowed`, the most this reader takes, and was
    /// built to unpack to `declared`, which is more: built with a raised
    /// `buildSize`.
    LargerThanAllowed { declared: u64, allowed: u64 },
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::NotBuilt => write!(
                f,
                "this isn't a built Skate program: one starts with `SK8R`, as `skate build` writes it"
            ),
            ReadError::OtherMinor { version } => write!(
                f,
                "this was built by Skate {version}, and this is Skate {VERSION}. A `.sk8r` runs only on the minor version of Skate that built it: serve it with Skate {}, or move its project to Skate {} and run `skate build` again",
                minor(version),
                minor(VERSION)
            ),
            ReadError::OtherFormat { version } => write!(
                f,
                "this was built by another build of Skate {version}, in a form that this one ({VERSION}) can't read; run `skate build` again with this one"
            ),
            ReadError::Damaged(reason) => write!(
                f,
                "this `.sk8r` is damaged or incomplete ({reason}); run `skate build` again"
            ),
            ReadError::LargerThanAllowed { declared, allowed } => write!(
                f,
                "this was built with `buildSize = '{}'` and unpacks to more than the {} read here",
                skate_config::show_size(*declared),
                skate_config::show_size(*allowed)
            ),
        }
    }
}

/// The minor version of `version`: `0.5` of `0.5.2`.
pub(crate) fn minor(version: &str) -> &str {
    match version.match_indices('.').nth(1) {
        Some((at, _)) => &version[..at],
        None => version,
    }
}

/// Where a built program's paths would start, for a program that needs a
/// folder to name: no folder has this name, and nothing reads it.
const NO_FOLDER: &str = "<built>";

fn folder_of(package: Option<&str>) -> std::path::PathBuf {
    match package {
        Some(package) => std::path::Path::new(NO_FOLDER).join(package),
        None => std::path::PathBuf::from(NO_FOLDER),
    }
}

/// `error`, the errors in a built program's source, with E0786 after them
/// when another patch of Skate built it: that one compiled the source,
/// so whoever deployed the file can go back to it.
fn explain(mut error: LoadError, built_by: &str) -> LoadError {
    if let LoadError::Diagnostics { diagnostics, .. } = &mut error
        && built_by != VERSION
    {
        diagnostics.push(
            Diagnostic::error(
                "E0786",
                format!("Skate {VERSION} can't compile this `.sk8r`, which Skate {built_by} built"),
            )
            .note("A `.sk8r` holds the program's source, and the Skate that runs it compiles it. A patch release should accept everything that an earlier one did, so this may be a bug in Skate.")
            .help(format!("run it with Skate {built_by} for now. Then fix the errors above in its project, and run `skate build` with Skate {VERSION}")),
        );
    }
    error
}

/// Checks a project and compiles it, as `skate build` does, and gives
/// what the `.sk8r` holds with the program compiled from it. An error
/// anywhere in it refuses the build, so what's written compiles.
pub fn bundle(project: &Project) -> Result<(Bundle, Compiled), LoadError> {
    let (mut compiled, program) =
        crate::compile_with(project, &skate_compile::Options::default(), Tests::LeaveOut)?;
    skate_bytecode::verify(&compiled.code).map_err(LoadError::Compiler)?;
    let config = crate::read_config(project)?;
    compiled.config = Some(config.clone());

    let own: Vec<_> = program.infos.iter().filter(|info| !info.is_std).collect();
    let index = |id| {
        own.iter()
            .position(|info| info.id == id)
            .map(|at| at as u32)
    };
    let files = own
        .iter()
        .map(|info| {
            let file = program.files.get(info.id);
            BundledFile {
                package: info.package.clone(),
                module: match &info.package {
                    Some(package) => info.module[package.len() + 1..].to_string(),
                    None => info.module.clone(),
                },
                name: file.name.clone(),
                text: file.text.clone(),
            }
        })
        .collect();
    // Only what the files kept read: a file left out may have read more.
    let mut messages = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for info in &own {
        for id in program.message_files_read_by(info.id) {
            if !seen.insert(id) {
                continue;
            }
            let Some(found) = program.message_files.iter().find(|m| m.id == id) else {
                continue;
            };
            let file = program.files.get(id);
            messages.push(BundledMessages {
                package: info.package.clone(),
                prefix: found.prefix.clone(),
                locale: found.locale.clone(),
                path: file.name.clone(),
                text: file.text.clone(),
            });
        }
    }
    let packages = compiled
        .packages
        .iter()
        .filter_map(|package| {
            let info = program.package(&package.name)?;
            Some(BundledPackage {
                name: info.name.clone(),
                version: info.version.clone(),
                exports: info.exports.clone(),
                dependencies: info.dependencies.clone(),
                declared: info.capabilities.clone(),
                hash: package.hash.clone(),
                capabilities: package.capabilities.clone(),
            })
        })
        .collect();
    let contents = Contents {
        config,
        dependencies: program.dependencies.clone(),
        packages,
        files,
        entrypoint: program.entrypoint.and_then(index),
        scripts: program
            .scripts
            .iter()
            .filter_map(|(name, id)| Some((name.clone(), index(*id)?)))
            .collect(),
        embedded: compiled
            .code
            .embedded
            .iter()
            .map(|file| BundledEmbed {
                written: file.written.clone(),
                path: file.path.clone(),
                package: file.package.clone(),
                hash: file.hash,
                contents: file.contents.clone(),
            })
            .collect(),
        messages,
    };
    let bundle = Bundle {
        built_by: VERSION.to_string(),
        contents,
    };
    Ok((bundle, compiled))
}

impl Bundle {
    /// Compiles the program with this Skate and its standard library,
    /// reading nothing from the disk.
    pub fn compile(self) -> Result<(Compiled, Program), LoadError> {
        let built_by = self.built_by.clone();
        let (program, packages, config) = self.into_program();
        let analysis = skate_semantics::analyze(&program);
        let options = skate_compile::Options::default();
        let (mut compiled, mut program) = crate::find_errors(&program, &analysis)
            .and_then(|()| crate::compile_checked(packages, program, &analysis, &options))
            .map_err(|error| explain(error, &built_by))?;
        skate_bytecode::verify(&compiled.code).map_err(LoadError::Compiler)?;
        compiled.config = Some(config);
        // The bytecode has its own copy of them, and there's no folder.
        program.recorded = None;
        program.root = None;
        program.package_roots.clear();
        Ok((compiled, program))
    }

    /// Checks the program as [`compile`](Self::compile) does, giving what
    /// the checker made of it: the intermediate representation.
    pub fn analyze(self) -> Result<(Program, skate_semantics::Analysis), LoadError> {
        let built_by = self.built_by.clone();
        let (program, _, _) = self.into_program();
        let analysis = skate_semantics::analyze(&program);
        crate::find_errors(&program, &analysis).map_err(|error| explain(error, &built_by))?;
        Ok((program, analysis))
    }

    fn into_program(self) -> (Program, Vec<CompiledPackage>, CompiledConfig) {
        let Contents {
            config,
            dependencies,
            packages,
            files,
            entrypoint,
            scripts,
            embedded,
            messages,
        } = self.contents;
        let mut program = Program::new();
        program.dependencies = dependencies;
        program.root = Some(folder_of(None));
        let mut compiled_packages = Vec::new();
        for package in packages {
            program
                .package_roots
                .push((package.name.clone(), folder_of(Some(&package.name))));
            compiled_packages.push(CompiledPackage {
                name: package.name.clone(),
                version: package.version.clone(),
                hash: package.hash,
                capabilities: package.capabilities,
            });
            program.packages.push(PackageInfo {
                name: package.name,
                version: package.version,
                exports: package.exports,
                dependencies: package.dependencies,
                capabilities: package.declared,
            });
        }
        let ids: Vec<_> = files
            .into_iter()
            .map(|file| match &file.package {
                Some(package) => {
                    program.add_package_file(package, &file.module, &file.name, file.text)
                }
                None => program.add_file(&file.module, &file.name, file.text),
            })
            .collect();
        program.entrypoint = entrypoint.map(|at| ids[at as usize]);
        program.scripts = scripts
            .into_iter()
            .map(|(name, at)| (name, ids[at as usize]))
            .collect();
        for file in messages {
            let id = program.files.add(file.path, file.text);
            program.message_files.push(MessageFile {
                id,
                root: folder_of(file.package.as_deref()),
                prefix: file.prefix,
                locale: file.locale,
            });
        }
        program.recorded = Some(Arc::new(
            embedded
                .into_iter()
                .map(|file| Embedded {
                    written: file.written,
                    path: file.path,
                    package: file.package,
                    contents: file.contents,
                    hash: file.hash,
                })
                .collect(),
        ));
        (program, compiled_packages, config)
    }

    /// The program as the bytes of a `.sk8r` file: the header, recording
    /// `limit` (`[project] buildSize`) as the most it unpacks to, then
    /// the program packed with zstd. Refused past `limit`, and past
    /// [`skate_config::LARGEST_BUILD_SIZE`] whatever `limit` says, which
    /// no reader would unpack.
    pub fn to_bytes(&self, limit: u64) -> Result<Vec<u8>, TooLarge> {
        let limit = limit.min(skate_config::LARGEST_BUILD_SIZE);
        let payload = postcard::to_allocvec(&self.contents).expect("a built program encodes");
        if payload.len() as u64 > limit {
            return Err(TooLarge {
                bytes: payload.len() as u64,
                limit,
            });
        }
        let mut out = Vec::with_capacity(payload.len() / 4 + 64);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT.to_le_bytes());
        let version = self.built_by.as_bytes();
        out.extend_from_slice(&(version.len() as u16).to_le_bytes());
        out.extend_from_slice(version);
        out.extend_from_slice(&limit.to_le_bytes());
        Ok(pack(&payload, out))
    }

    /// Reads the bytes of a `.sk8r` file, unpacking at most `allowed`
    /// bytes, or less when the header records less. Every command passes
    /// [`skate_config::LARGEST_BUILD_SIZE`], trusting the size the
    /// program was built with. A header recording more than the largest
    /// is damaged. The source isn't checked here; compiling it does that.
    pub fn from_bytes(bytes: &[u8], allowed: u64) -> Result<Bundle, ReadError> {
        let rest = bytes.strip_prefix(MAGIC).ok_or(ReadError::NotBuilt)?;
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
        let version = String::from_utf8_lossy(version).into_owned();
        // The version first: it's what a person can act on.
        if minor(&version) != minor(VERSION) {
            return Err(ReadError::OtherMinor { version });
        }
        let format = u64::from_le_bytes(format.try_into().expect("eight bytes"));
        if format != FORMAT {
            return Err(ReadError::OtherFormat { version });
        }
        let (declared, payload) = payload
            .split_at_checked(8)
            .ok_or_else(|| damaged("no size"))?;
        let declared = u64::from_le_bytes(declared.try_into().expect("eight bytes"));
        let largest = skate_config::LARGEST_BUILD_SIZE;
        if declared > largest {
            return Err(ReadError::Damaged(format!(
                "its header says it unpacks to as much as {}, more than the {} a `.sk8r` may hold",
                skate_config::show_size(declared),
                skate_config::show_size(largest)
            )));
        }
        // Unpacking stops at the smaller of the two. Past the header's,
        // the file is damaged; past only this reader's, it was built
        // larger than this reader takes.
        let Some(payload) = unpack(payload, declared.min(allowed))? else {
            return Err(if declared > allowed {
                ReadError::LargerThanAllowed { declared, allowed }
            } else {
                ReadError::Damaged(format!(
                    "it unpacks to more than the {} its header records",
                    skate_config::show_size(declared)
                ))
            });
        };
        let (contents, extra) = postcard::take_from_bytes::<Contents>(&payload)
            .map_err(|error| ReadError::Damaged(error.to_string()))?;
        if !extra.is_empty() {
            return Err(damaged("bytes after the program"));
        }
        contents.check().map_err(ReadError::Damaged)?;
        Ok(Bundle {
            built_by: version,
            contents,
        })
    }
}

impl Contents {
    /// What must hold before it's compiled: the settings and embedded
    /// files match their hashes, every index and package named is there,
    /// and no file passes for one of the standard library's, which `skate
    /// check app.sk8r` leaves out of its report.
    fn check(&self) -> Result<(), String> {
        if sha256(self.config.text.as_bytes()) != self.config.hash {
            return Err("its `skate.toml` doesn't match its hash".to_string());
        }
        // An embedded file is served as it was read: bytes changed since
        // would go out under the old `ETag`.
        for file in &self.embedded {
            if sha256(&file.contents) != file.hash {
                return Err(format!(
                    "the embedded file `{}` doesn't match its hash",
                    file.path
                ));
            }
        }
        let mut modules = std::collections::HashSet::new();
        for file in &self.files {
            if file.name.starts_with('<') || (file.package.is_none() && file.module.contains('@')) {
                return Err(format!(
                    "`{}` is named as a file of the standard library is",
                    file.name
                ));
            }
            if !modules.insert((&file.package, &file.module)) {
                return Err(format!("it holds `{}` twice", file.name));
            }
        }
        let indexes = self.scripts.iter().map(|(_, at)| at);
        if indexes
            .chain(&self.entrypoint)
            .any(|&at| at as usize >= self.files.len())
        {
            return Err("it names a file that it doesn't hold".to_string());
        }
        let named = self
            .files
            .iter()
            .map(|file| &file.package)
            .chain(self.embedded.iter().map(|file| &file.package))
            .chain(self.messages.iter().map(|file| &file.package));
        for package in named.flatten() {
            if !self.packages.iter().any(|p| &p.name == package) {
                return Err(format!(
                    "it holds a file of `{package}`, which isn't one of its packages"
                ));
            }
        }
        Ok(())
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
/// frame, unpacked to at most `max` bytes, or `None` when it holds more.
/// The size the frame claims isn't used: the reader stops one byte past
/// `max`.
fn unpack(payload: &[u8], max: u64) -> Result<Option<Vec<u8>>, ReadError> {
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
        .take(max.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|error| {
            if error.to_string().contains("checksum") {
                damaged("the packed program doesn't match its checksum")
            } else {
                damaged("the packed program doesn't unpack")
            }
        })?;
    Ok((out.len() as u64 <= max).then_some(out))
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
            assert_eq!(
                unpack(&frame(&program, size), 1000).unwrap(),
                Some(program.clone())
            );
            assert_eq!(unpack(&frame(&program, size), 999).unwrap(), None);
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
