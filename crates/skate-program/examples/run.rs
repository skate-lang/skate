//! Loads a project and prints what its `main` returns:
//! `cargo run -p skate-program --example run -- path/to/project`.

fn main() {
    let path = std::env::args().nth(1).expect("a project directory");
    let config = std::path::Path::new(&path).join("skate.toml");
    let project = skate_semantics::Project::from_config(&config).expect("a project");
    let loaded = match skate_program::load(&project) {
        Ok(loaded) => loaded,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let main = loaded
        .entry_function("main")
        .expect("a `main` in the entrypoint");
    let mut session = loaded.session(skate_vm::Limits::default());
    match session.call(main, Vec::new()) {
        Ok(value) => println!("{}", session.render(&value)),
        Err(trap) => {
            eprintln!("{trap}");
            std::process::exit(1);
        }
    }
}
