//! Functions lowered while the checker tries out an operand's type keep
//! their own source locations. `1 + total` lowers `total`'s initializer,
//! and with it `scaled`'s parameter default, inside that try; their spans
//! were once cut back with it, and later code reused the ids, so stack
//! traces put them at unrelated places. The feature's other cases are in
//! `corpus/features/application` (`bare`).

use skate_semantics::ir::SpanId;
use skate_semantics::{Program, analyze};

const SOURCE: &str = "\
constant main = (): integer => {
    return 1 + total + unrelated();
};

constant unrelated = (): integer => 10 * 20 - 30;

constant total = scaled(4);

constant scaled = (n: integer, factor: integer = 3 * 2): integer => n * factor;
";

/// The source text at each span a function's body refers to, without
/// repeats, in order of where they start, outermost first.
fn located(name: &str) -> Vec<&'static str> {
    let mut program = Program::new();
    program.add_file("index", "src/index.sk8", SOURCE.to_string());
    let analysis = analyze(&program);
    assert!(
        analysis.diagnostics.is_empty(),
        "{:?}",
        analysis.diagnostics
    );
    let module = &analysis.module;
    let function = module
        .functions
        .iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("no function {name}"));
    let body = format!("{:?}", function.body);
    let mut ranges: Vec<_> = body
        .split("SpanId(")
        .skip(1)
        .map(|rest| {
            let id: u32 = rest[..rest.find(')').unwrap()].parse().unwrap();
            module.span(SpanId(id)).1.clone()
        })
        .collect();
    ranges.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    ranges.dedup();
    ranges.into_iter().map(|r| &SOURCE[r]).collect()
}

#[test]
fn a_global_lowered_in_a_peek_is_located_at_its_initializer() {
    assert_eq!(located("total"), ["scaled(4)", "4"]);
}

#[test]
fn a_default_lowered_in_a_peek_is_located_at_its_expression() {
    assert_eq!(located("scaled#default.factor"), ["3 * 2", "3", "2"]);
}
