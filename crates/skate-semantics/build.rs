//! Embeds the standard library's declaration files
//! (`packages/skate/**/*.sk8` at the repository root) as the `@skate`
//! packages, so `@skate.…` imports resolve without files on disk:
//! `packages/skate/http.sk8` is `@skate.http`, and a file in a folder is
//! named by its path, as a package's are: `packages/skate/http/status.sk8`
//! is `@skate.http.status`.

use std::fmt::Write;
use std::path::{Path, PathBuf};

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/skate");
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    find_files(&dir, &dir, &mut files);
    files.sort();
    let mut code = String::from(
        "/// The standard library's files: module path and text.\npub static STD_FILES: &[(&str, &str)] = &[\n",
    );
    for (module, path) in files {
        println!("cargo::rerun-if-changed={}", path.display());
        writeln!(
            code,
            "    (\"@skate.{module}\", include_str!({:?})),",
            path.canonicalize().expect("path").display().to_string()
        )
        .unwrap();
    }
    code.push_str("];\n");
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("std_files.rs");
    std::fs::write(out, code).expect("write std files");
}

/// Every `.sk8` file under `dir`, with its dotted path from `root`
/// (`http.status`), each folder watched for a file added to it.
fn find_files(root: &Path, dir: &Path, files: &mut Vec<(String, PathBuf)>) {
    println!("cargo::rerun-if-changed={}", dir.display());
    for entry in std::fs::read_dir(dir).expect("packages/skate directory") {
        let path = entry.expect("readable entry").path();
        if path.is_dir() {
            find_files(root, &path, files);
        } else if path.extension().is_some_and(|extension| extension == "sk8") {
            let relative = path
                .strip_prefix(root)
                .expect("under packages/skate")
                .with_extension("");
            let module: Vec<String> = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            files.push((module.join("."), path));
        }
    }
}
