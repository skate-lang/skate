//! Where a stack trace says each frame is: a call is located at the
//! name it calls, so the calls of one chain each have their own line
//! and column, while something that stops inside an argument is
//! located at that argument. Every trace in `corpus/vm/err` shows the
//! same; these expectations are written by hand.

use skate_semantics::Project;
use skate_vm::Limits;

/// What stops `main` in a project whose `src/index.sk8` is `index`.
fn stop(index: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), index).unwrap();
    let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
    let loaded = skate_program::load(&project).unwrap_or_else(|error| panic!("{error}"));
    let main = loaded.entry_function("main").expect("a `main`");
    match loaded
        .run(Limits::default().enable_checks())
        .call(main, Vec::new())
    {
        Ok(value) => panic!("`main` returned {value:?}"),
        Err(trap) => trap.to_string(),
    }
}

const COUNTER: &str = "type Counter = { count: integer };

constant bump = (self: Counter, by: integer): Counter => {
    if (by < 0) {
        panic('a step back');
    }
    return Counter({ count: self.count + by });
};

constant start = (): Counter => Counter({ count: 0 });
";

/// The second `bump` of a chain stops: its frame is at that `bump`, on
/// the chain's third line, not at `start` where the chain begins.
#[test]
fn a_call_in_a_chain_is_located_at_its_own_name() {
    let index = format!(
        "{COUNTER}
export constant main = (): integer => start()
    .bump(1)
    .bump(-1)
    .count;
"
    );
    assert_eq!(
        stop(&index),
        "a step back
    at bump (src/index.sk8:5:9)
    at main (src/index.sk8:14:6)"
    );
}

/// A plain call is at the function it calls (`back`, column 43), and
/// in `back` the call that stops is at `bump` (column 51), not at
/// `start`, where its expression starts.
#[test]
fn a_plain_call_is_located_at_the_function_it_calls() {
    let index = format!(
        "{COUNTER}
constant back = (by: integer): integer => start().bump(by).count;

export constant main = (): integer => 1 + back(-1);
"
    );
    assert_eq!(
        stop(&index),
        "a step back
    at bump (src/index.sk8:5:9)
    at back (src/index.sk8:12:51)
    at main (src/index.sk8:14:43)"
    );
}

/// A remainder by zero in an argument stops at the division, not at the
/// call it was an argument of.
#[test]
fn what_stops_in_an_argument_is_located_at_the_argument() {
    let index = format!(
        "{COUNTER}
constant zero = (): integer => 0;

export constant main = (): integer => start()
    .bump(1)
    .bump(10 % zero())
    .count;
"
    );
    assert_eq!(
        stop(&index),
        "`10 % 0` divides by zero
    at main (src/index.sk8:16:11)"
    );
}
