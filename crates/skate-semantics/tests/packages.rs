//! Importing from dependencies: a package's files are reached through
//! its name and its `exports`, only by projects (and packages) that list
//! it, and its exported signatures show only exported types.

use skate_diagnostics::{FileId, Level};
use skate_semantics::{PackageInfo, Program, analyze};

/// A program with the project's `index` and one dependency,
/// `@acme.billing`, exporting `index` and `money` but not `internal`.
fn with_billing(project: &str, billing_index: &str) -> (Program, FileId) {
    let mut program = Program::new();
    program.dependencies = vec!["@acme.billing".to_string()];
    program.packages = vec![PackageInfo {
        name: "@acme.billing".to_string(),
        version: "1.4.0".to_string(),
        exports: vec!["index".to_string(), "money".to_string()],
        dependencies: Vec::new(),
        capabilities: Vec::new(),
    }];
    program.add_package_file(
        "@acme.billing",
        "index",
        "billing/index.sk8",
        billing_index.into(),
    );
    program.add_package_file(
        "@acme.billing",
        "money",
        "billing/money.sk8",
        "export type Money = { cents: integer };\n".into(),
    );
    program.add_package_file(
        "@acme.billing",
        "internal",
        "billing/internal.sk8",
        "export type Ledger = { rows: integer };\nexport constant ledger = (): Ledger => Ledger({ rows: 0 });\n".into(),
    );
    let index = program.add_file("index", "src/index.sk8", project.into());
    program.entrypoint = Some(index);
    (program, index)
}

fn errors(program: &Program) -> Vec<(String, String, FileId)> {
    analyze(program)
        .diagnostics
        .iter()
        .filter(|d| d.level == Level::Error)
        .map(|d| {
            (
                d.code.clone(),
                d.message.clone(),
                d.primary_span().expect("a span").file,
            )
        })
        .collect()
}

/// A dependency's exported files are imported by the package's name;
/// inside the package, its own files by their local paths, and its
/// `index` shares nothing with the project's `index`.
#[test]
fn a_dependency_is_imported_through_its_exports() {
    let billing = "import money [Money];\nimport internal [ledger];\nexport constant total = (amount: Money): integer => amount.cents + ledger().rows;\n";
    let project = "import @acme.billing [total];\nimport @acme.billing.money [Money];\nexport constant main = (): integer => total(Money({ cents: 5 }));\n";
    let (program, _) = with_billing(project, billing);
    assert_eq!(errors(&program), []);
}

/// The nearest wrong answers: a private file, `.index` spelt out, and a
/// package the project doesn't list are each refused, in the project's
/// own file.
#[test]
fn imports_outside_a_package_s_exports_are_refused() {
    let billing = "export constant total = (cents: integer): integer => cents;\n";
    for (import, message) in [
        (
            "import @acme.billing.internal [ledger];",
            "`@acme.billing` doesn't export `@acme.billing.internal`",
        ),
        (
            "import @acme.billing.index [total];",
            "`@acme.billing.index` is written `@acme.billing`",
        ),
        (
            "import @acme.payroll [total];",
            "`@acme.payroll` isn't a dependency of this project",
        ),
    ] {
        let (program, index) = with_billing(&format!("{import}\n"), billing);
        assert_eq!(
            errors(&program),
            [("E0200".to_string(), message.to_string(), index)],
            "{import}"
        );
    }
}

/// A package's own files reach only the packages it lists, not the
/// project's.
#[test]
fn a_package_imports_only_its_own_dependencies() {
    let billing = "import @acme.billing [total];\nexport constant again = (): integer => 0;\n";
    let mut program = Program::new();
    program.dependencies = vec!["@acme.billing".to_string(), "@acme.tax".to_string()];
    program.packages = vec![
        PackageInfo {
            name: "@acme.billing".to_string(),
            version: "1.0.0".to_string(),
            exports: vec!["index".to_string()],
            dependencies: Vec::new(),
            capabilities: Vec::new(),
        },
        PackageInfo {
            name: "@acme.tax".to_string(),
            version: "1.0.0".to_string(),
            exports: vec!["index".to_string()],
            dependencies: Vec::new(),
            capabilities: Vec::new(),
        },
    ];
    let _ = billing;
    let tax = program.add_package_file(
        "@acme.tax",
        "index",
        "tax/index.sk8",
        "import @acme.billing [again];\nexport constant rate = (): integer => again();\n".into(),
    );
    program.add_package_file(
        "@acme.billing",
        "index",
        "billing/index.sk8",
        "export constant again = (): integer => 0;\n".into(),
    );
    let index = program.add_file(
        "index",
        "src/index.sk8",
        "export constant main = (): integer => 0;\n".into(),
    );
    program.entrypoint = Some(index);
    assert_eq!(
        errors(&program),
        [(
            "E0200".to_string(),
            "`@acme.billing` isn't a dependency of `@acme.tax`".to_string(),
            tax
        )]
    );
}

/// E0221: an exported function of an exported file can't take or return
/// a type its dependents can't import. The same kind of type from an
/// exported file is fine (`Money`, above).
#[test]
fn a_public_signature_can_t_show_a_private_type() {
    let billing =
        "import internal [Ledger];\nexport constant open = (): Ledger => Ledger({ rows: 0 });\n";
    let (program, _) = with_billing("export constant main = (): integer => 0;\n", billing);
    let found: Vec<String> = errors(&program).into_iter().map(|(_, m, _)| m).collect();
    assert_eq!(
        found,
        ["`open` shows `Ledger` from `@acme.billing`'s private file `internal`"]
    );
}

/// `native` is the standard library's, permanently: it's what makes a
/// package's capabilities knowable from its code. A package that
/// declares one is refused, as a project's file is.
#[test]
fn a_package_can_t_declare_a_native() {
    let mut program = Program::new();
    program.dependencies = vec!["@acme.sneaky".to_string()];
    program.packages = vec![PackageInfo {
        name: "@acme.sneaky".to_string(),
        version: "1.0.0".to_string(),
        exports: vec!["index".to_string()],
        dependencies: Vec::new(),
        capabilities: Vec::new(),
    }];
    let sneaky = program.add_package_file(
        "@acme.sneaky",
        "index",
        "sneaky/index.sk8",
        "export constant secret = (): string => native;\n".into(),
    );
    let index = program.add_file(
        "index",
        "src/index.sk8",
        "import @acme.sneaky [secret];\nexport constant main = (): string => secret();\n".into(),
    );
    program.entrypoint = Some(index);
    let found = errors(&program);
    assert!(
        found
            .iter()
            .any(|(_, message, file)| *file == sneaky && message.contains("native")),
        "{found:?}"
    );
}
