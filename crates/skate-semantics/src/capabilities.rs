//! What each package's code can do by itself: its capabilities, inferred
//! from the standard-library functions it reaches.
//!
//! This is sound because only the standard library may declare a
//! `native` (`resolve.rs`): a package has no other way to reach the
//! machine, so what it reaches through `@skate` is an upper bound on what
//! it can do. Using a value it was handed (a `Database` the app
//! configured) needs nothing: only opening one does.

use std::collections::BTreeMap;
use std::ops::Range;

use skate_diagnostics::FileId;

use crate::ir::FunctionId;
use skate_diagnostics::{Diagnostic, Span};

use crate::{Analysis, Program};

/// One reason a package needs a capability: the standard-library
/// function reached, and the package's own function that reaches it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    pub capability: &'static str,
    /// `Database.configure`.
    pub through: String,
    /// The package's function, and where it's declared.
    pub function: String,
    pub file: FileId,
    pub at: Range<usize>,
}

/// The capabilities a standard-library function needs. Only the ones
/// that reach out of the program are listed; everything else, a value's
/// own operations included, needs none.
pub fn classify(symbol: &str) -> &'static [&'static str] {
    match symbol {
        // Opening a database: its URL decides whether it's a file or a
        // server, often only at run time, so both.
        "@skate.sql.Database.configure" => &["network", "files"],
        // Making an HTTP client: it's bound to a destination it will
        // reach. Sending through one the app made needs nothing, as for
        // a `Database`.
        "@skate.http.HttpClient.configure" => &["network"],
        "@skate.process.Environment.all"
        | "@skate.process.Environment.decode"
        | "@skate.process.ProfileParameters.all"
        | "@skate.process.ProfileParameters.decode" => &["environment"],
        "@skate.log.log" => &["log"],
        _ if symbol.starts_with("@skate.crypto.") => &["crypto"],
        "@skate.bytes.bytes.random" => &["crypto"],
        _ => &[],
    }
}

/// The key [`capabilities`] uses for the project's own files.
pub const PROJECT: &str = "";

/// For each package in the program, and the project itself under
/// [`PROJECT`], every capability its own code needs, with its first use.
pub fn capabilities(program: &Program, analysis: &Analysis) -> BTreeMap<String, Vec<Use>> {
    let module = &analysis.module;
    // `None` for the standard library; the project is `PROJECT`.
    let owner = |id: FunctionId| -> Option<String> {
        let info = program.info(module.function(id).file);
        if info.is_std {
            None
        } else {
            Some(info.package.clone().unwrap_or_default())
        }
    };
    let mut found: BTreeMap<String, Vec<Use>> = BTreeMap::new();
    found.insert(PROJECT.to_string(), Vec::new());
    for package in &program.packages {
        found.insert(package.name.clone(), Vec::new());
    }
    for (index, _) in module.functions.iter().enumerate() {
        let root = FunctionId(index as u32);
        let Some(package) = owner(root) else {
            continue;
        };
        // A test file's needs are the project's tests', not its code's.
        if program.info(module.function(root).file).is_test {
            continue;
        }
        // Follow the package's own functions and the standard library's,
        // not another package's: that one's needs are its own.
        let reached = crate::reach::reachable_from(module, &[root], &|id| {
            owner(id).is_none_or(|p| p == package)
        });
        let function = module.function(root);
        let Some(def) = function.def else {
            continue;
        };
        let def = analysis.def(def);
        for (id, reached) in reached.iter().enumerate() {
            if !reached {
                continue;
            }
            let symbol = module.symbol(FunctionId(id as u32));
            for &capability in classify(symbol) {
                let uses = found.entry(package.clone()).or_default();
                if uses.iter().any(|u| u.capability == capability) {
                    continue;
                }
                uses.push(Use {
                    capability,
                    through: symbol
                        .trim_start_matches('@')
                        .splitn(3, '.')
                        .nth(2)
                        .unwrap_or(symbol)
                        .to_string(),
                    function: def.name.clone(),
                    file: def.file,
                    at: def.name_range.clone(),
                });
            }
        }
    }
    found
}

/// What `skate check` confirms about capabilities, against `config`: a
/// library's `capabilities` are exactly what its own code needs (E0714),
/// and each dependency, with everything it pulls in, needs no more than
/// it's allowed (E0715).
pub fn check(
    program: &Program,
    analysis: &Analysis,
    config: &skate_config::Config,
) -> Vec<Diagnostic> {
    let found = capabilities(program, analysis);
    let mut diagnostics = Vec::new();
    let names = |uses: &[Use]| -> Vec<&'static str> {
        let mut list: Vec<&'static str> = uses.iter().map(|u| u.capability).collect();
        list.sort();
        list
    };
    if let Some(package) = &config.package {
        let needed = names(&found[PROJECT]);
        let mut declared: Vec<&str> = package.capabilities.iter().map(String::as_str).collect();
        declared.sort();
        if needed != declared {
            let mut diagnostic = Diagnostic::error(
                "E0714",
                format!(
                    "`{}` declares capabilities [{}], and its code needs [{}]",
                    package.name,
                    declared.join(", "),
                    needed.join(", ")
                ),
            )
            .primary(package.span, "in `[package]`")
            .note("A library's `capabilities` tell the projects that use it what its code can do by itself, so they're checked against the code: they have to match exactly.");
            for used in &found[PROJECT] {
                diagnostic = diagnostic.secondary(
                    Span {
                        file: used.file,
                        start: used.at.start,
                        end: used.at.end,
                    },
                    format!("{} through `{}`", used.capability, used.through),
                );
            }
            let list = needed
                .iter()
                .map(|c| format!("'{c}'"))
                .collect::<Vec<_>>()
                .join(", ");
            diagnostics.push(diagnostic.help(format!("write `capabilities = [{list}]`")));
        }
    }
    for dependency in &config.dependencies {
        // Its own needs and those of everything it pulls in.
        let mut needed: BTreeMap<&'static str, (String, &Use)> = BTreeMap::new();
        let mut stack = vec![(dependency.name.clone(), dependency.name.clone())];
        let mut seen = Vec::new();
        while let Some((name, chain)) = stack.pop() {
            if seen.contains(&name) {
                continue;
            }
            seen.push(name.clone());
            for used in found.get(&name).map(Vec::as_slice).unwrap_or(&[]) {
                needed
                    .entry(used.capability)
                    .or_insert((chain.clone(), used));
            }
            if let Some(info) = program.package(&name) {
                for child in &info.dependencies {
                    stack.push((child.clone(), format!("{chain} → {child}")));
                }
            }
        }
        let missing: Vec<&'static str> = needed
            .keys()
            .copied()
            .filter(|c| !dependency.allow.iter().any(|a| a == c))
            .collect();
        if missing.is_empty() {
            continue;
        }
        let mut diagnostic = Diagnostic::error(
            "E0715",
            format!(
                "`{}` needs {}, which it isn't allowed",
                dependency.name,
                missing.join(", ")
            ),
        )
        .primary(dependency.allow_span, "what it's allowed")
        .note("A dependency's `allow` covers it and every package it pulls in: what they can do by themselves has to fit inside it.");
        for capability in &missing {
            let (chain, used) = &needed[capability];
            diagnostic = diagnostic.secondary(
                Span {
                    file: used.file,
                    start: used.at.start,
                    end: used.at.end,
                },
                format!("{chain}: {capability} through `{}`", used.through),
            );
        }
        diagnostics.push(diagnostic.help(format!(
            "grant it with `skate package add {} {} --allow {}`, or don't use it",
            dependency.name,
            dependency.git,
            needed.keys().copied().collect::<Vec<_>>().join(",")
        )));
    }
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::classify;

    /// Compression takes bytes and gives bytes, reaching nothing outside
    /// the program, so a package using it stays pure. Pinned so a later
    /// prefix rule can't sweep it in; the crypto line beside it shows
    /// the assertion can fail.
    #[test]
    fn compression_needs_no_capability() {
        assert!(classify("@skate.compression.compress").is_empty());
        assert!(classify("@skate.compression.decompress").is_empty());
        assert_eq!(classify("@skate.crypto.hash"), ["crypto"]);
    }

    /// Making a client reaches the network; using one that was handed in
    /// doesn't, as opening a database does and querying one doesn't.
    #[test]
    fn making_an_http_client_needs_network() {
        assert_eq!(classify("@skate.http.HttpClient.configure"), ["network"]);
        assert!(classify("@skate.http.HttpClient.send").is_empty());
    }
}
