//! Prints a file's syntax tree: `cargo run -p skate-syntax --example tree -- file.sk8`.

fn main() {
    let path = std::env::args().nth(1).expect("a .sk8 file");
    let text = std::fs::read_to_string(path).expect("readable");
    print!("{}", skate_syntax::parse(&text).debug_tree());
}
