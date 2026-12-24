//! Cycles between top-level constants.
//!
//! Top-level constants are computed once (per load in web mode, at program
//! start when compiled), in dependency order. A value depends on the
//! values it reads and on the top-level functions it calls — following
//! those functions' bodies. Merely mentioning a function (passing it,
//! storing it) adds no dependency, since creating a function runs
//! nothing. Functions may refer to each other freely.
//!
//! This catches the cycles that can be proven from the code. Subtler ones
//! (a value passed to a higher-order function that calls it) are caught
//! when the values are computed.

use std::collections::HashMap;
use std::ops::Range;

use skate_diagnostics::Diagnostic;

use crate::collect::{Tables, span};
use crate::resolve::Needs;
use crate::{Analysis, DefId, DefKind, Program};

pub(crate) fn report(
    _program: &Program,
    _tables: &Tables,
    needs: &HashMap<DefId, Needs>,
    analysis: &mut Analysis,
) {
    // Edges: definition → (dependency, where it's used).
    let mut edges: HashMap<DefId, Vec<(DefId, Range<usize>)>> = HashMap::new();
    for (id, need) in needs {
        let list = edges.entry(*id).or_default();
        list.extend(need.reads.iter().cloned());
        list.extend(need.calls.iter().cloned());
    }
    let mut nodes: Vec<DefId> = edges.keys().copied().collect();
    nodes.sort();

    for component in strongly_connected(&nodes, &edges) {
        let has_value = component
            .iter()
            .any(|id| analysis.def(*id).kind == DefKind::Value);
        let self_loop = component.len() == 1
            && edges
                .get(&component[0])
                .is_some_and(|list| list.iter().any(|(target, _)| *target == component[0]));
        if !has_value || (component.len() == 1 && !self_loop) {
            continue;
        }
        let mut members = component.clone();
        members.sort();
        let first = members
            .iter()
            .copied()
            .find(|id| analysis.def(*id).kind == DefKind::Value)
            .expect("a value in the cycle");
        let names: Vec<String> = members
            .iter()
            .map(|id| format!("`{}`", analysis.def(*id).name))
            .collect();
        if self_loop {
            report_self_loop(analysis, first, &edges[&first]);
            continue;
        }
        let first_def = analysis.def(first).clone();
        let mut diagnostic = Diagnostic::error(
            "E0209",
            format!(
                "these top-level constants depend on each other: {}",
                names.join(", ")
            ),
        )
        .primary(
            span(first_def.file, first_def.name_range.clone()),
            "computing this needs itself",
        );
        for member in &members {
            for (target, at) in edges.get(member).into_iter().flatten() {
                if members.contains(target) {
                    let from = &analysis.def(*member).name;
                    let to = &analysis.def(*target).name;
                    let verb = if analysis.def(*target).kind == DefKind::Function {
                        "calls"
                    } else {
                        "reads"
                    };
                    diagnostic = diagnostic.secondary(
                        span(analysis.def(*member).file, at.clone()),
                        format!("`{from}` {verb} `{to}` here"),
                    );
                }
            }
        }
        analysis.diagnostics.push(
            diagnostic
                .note("Top-level constants are computed once, in the order they depend on each other. Values that need each other have no such order.")
                .help("if one of them only needs the other later, move that use into a function, which runs only when it's called"),
        );
    }
}

/// A value that reads itself: `constant loop = loop;`.
fn report_self_loop(analysis: &mut Analysis, id: DefId, uses: &[(DefId, Range<usize>)]) {
    let def = analysis.def(id).clone();
    let name = &def.name;
    let mut diagnostic =
        Diagnostic::error("E0209", format!("`{name}` is defined in terms of itself")).primary(
            span(def.file, def.name_range.clone()),
            "computing this needs itself",
        );
    for (_, at) in uses.iter().filter(|(target, _)| *target == id) {
        diagnostic = diagnostic.secondary(
            span(def.file, at.clone()),
            format!("`{name}` reads itself here"),
        );
    }
    analysis.diagnostics.push(
        diagnostic
            .note(
                "A top-level constant is computed once, and can't be read until it has been computed.",
            )
            .help(format!(
                "give it a value that doesn't mention `{name}`, or make it a function"
            )),
    );
}

/// Tarjan's algorithm: the strongly connected components of the graph.
fn strongly_connected(
    nodes: &[DefId],
    edges: &HashMap<DefId, Vec<(DefId, Range<usize>)>>,
) -> Vec<Vec<DefId>> {
    struct State<'a> {
        edges: &'a HashMap<DefId, Vec<(DefId, Range<usize>)>>,
        index: HashMap<DefId, usize>,
        low: HashMap<DefId, usize>,
        on_stack: HashMap<DefId, bool>,
        stack: Vec<DefId>,
        next: usize,
        components: Vec<Vec<DefId>>,
    }
    fn visit(state: &mut State<'_>, node: DefId) {
        state.index.insert(node, state.next);
        state.low.insert(node, state.next);
        state.next += 1;
        state.stack.push(node);
        state.on_stack.insert(node, true);
        let targets: Vec<DefId> = state
            .edges
            .get(&node)
            .into_iter()
            .flatten()
            .map(|(target, _)| *target)
            .collect();
        for target in targets {
            if !state.index.contains_key(&target) {
                visit(state, target);
                let low = state.low[&node].min(state.low[&target]);
                state.low.insert(node, low);
            } else if state.on_stack.get(&target).copied().unwrap_or(false) {
                let low = state.low[&node].min(state.index[&target]);
                state.low.insert(node, low);
            }
        }
        if state.low[&node] == state.index[&node] {
            let mut component = Vec::new();
            while let Some(member) = state.stack.pop() {
                state.on_stack.insert(member, false);
                component.push(member);
                if member == node {
                    break;
                }
            }
            state.components.push(component);
        }
    }
    let mut state = State {
        edges,
        index: HashMap::new(),
        low: HashMap::new(),
        on_stack: HashMap::new(),
        stack: Vec::new(),
        next: 0,
        components: Vec::new(),
    };
    for node in nodes {
        if !state.index.contains_key(node) {
            visit(&mut state, *node);
        }
    }
    state.components
}
