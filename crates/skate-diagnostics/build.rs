//! Embeds the diagnostic code catalogue (`codes/*.md`) into the crate.

use std::fmt::Write;
use std::path::Path;

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("codes");
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut entries: Vec<String> = std::fs::read_dir(&dir)
        .expect("codes directory")
        .map(|entry| entry.expect("readable entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
        .map(|path| {
            path.file_stem()
                .expect("file name")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    entries.sort();

    let mut code = String::from(
        "/// Every documented code and its Markdown explanation, sorted.\npub static CATALOGUE: &[(&str, &str)] = &[\n",
    );
    for name in entries {
        let path = dir.join(format!("{name}.md"));
        println!("cargo::rerun-if-changed={}", path.display());
        writeln!(
            code,
            "    ({name:?}, include_str!({:?})),",
            path.display().to_string()
        )
        .unwrap();
    }
    code.push_str("];\n");
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("catalogue.rs");
    std::fs::write(out, code).expect("write catalogue");
}
