//! Embeds the standard library's declaration files
//! (`packages/skate/*.sk8` at the repository root) as the `@skate`
//! packages, so `@skate.…` imports resolve without files on disk:
//! `packages/skate/http.sk8` is `@skate.http`.

use std::fmt::Write;
use std::path::Path;

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/skate");
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .expect("packages/skate directory")
        .map(|entry| entry.expect("readable entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "sk8"))
        .map(|path| {
            path.file_stem()
                .expect("name")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    let mut code = String::from(
        "/// The standard library's files: module path and text.\npub static STD_FILES: &[(&str, &str)] = &[\n",
    );
    for name in names {
        let path = dir.join(format!("{name}.sk8"));
        println!("cargo::rerun-if-changed={}", path.display());
        writeln!(
            code,
            "    (\"@skate.{name}\", include_str!({:?})),",
            path.canonicalize().expect("path").display().to_string()
        )
        .unwrap();
    }
    code.push_str("];\n");
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("std_files.rs");
    std::fs::write(out, code).expect("write std files");
}
