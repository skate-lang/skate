//! Generates `src/generated/kinds.rs` and `src/generated/ast.rs` from the
//! token table below and `skate.ungram`, and checks the committed files
//! are up to date.
//!
//! After changing the grammar or the token table, regenerate with:
//!
//! ```sh
//! UPDATE_GENERATED=1 cargo test -p skate-syntax --test sourcegen
//! ```

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use ungrammar::{Grammar, Node, Rule};

/// Punctuation tokens: text and kind name.
const PUNCTUATION: &[(&str, &str)] = &[
    ("(", "L_PAREN"),
    (")", "R_PAREN"),
    ("[", "L_BRACK"),
    ("]", "R_BRACK"),
    ("{", "L_CURLY"),
    ("}", "R_CURLY"),
    (",", "COMMA"),
    (";", "SEMICOLON"),
    (":", "COLON"),
    (".", "DOT"),
    ("?.", "QUESTION_DOT"),
    ("?", "QUESTION"),
    ("??", "QUESTION2"),
    ("=>", "FAT_ARROW"),
    ("...", "DOT3"),
    ("=", "EQ"),
    ("==", "EQ2"),
    ("!=", "NEQ"),
    ("<", "LT"),
    ("<=", "LTEQ"),
    (">", "GT"),
    (">=", "GTEQ"),
    ("+", "PLUS"),
    ("-", "MINUS"),
    ("*", "STAR"),
    ("/", "SLASH"),
    ("%", "PERCENT"),
    ("+=", "PLUSEQ"),
    ("-=", "MINUSEQ"),
    ("*=", "STAREQ"),
    ("/=", "SLASHEQ"),
    ("%=", "PERCENTEQ"),
    ("&&", "AMP2"),
    ("||", "PIPE2"),
    ("|", "PIPE"),
    // Not Skate syntax, but lexed so the parser can explain `== false`.
    ("!", "BANG"),
];

const KEYWORDS: &[&str] = &[
    "as", "break", "constant", "continue", "defer", "else", "export", "extends", "fail", "false",
    "for", "if", "import", "in", "is", "match", "mutable", "null", "return", "true", "try", "type",
    "while",
];

/// Not usable as names, but kept so the compiler can explain the Skate
/// equivalent.
const RESERVED: &[&str] = &[
    "async",
    "await",
    "class",
    "discard",
    "elif",
    "elseif",
    "final",
    "new",
    "private",
    "protected",
    "public",
    "typeof",
    "where",
];

/// Tokens without fixed text: kind name and documentation.
const TOKENS: &[(&str, &str)] = &[
    ("IDENT", "A name: `user`, `Circle`, `panic`, `self`."),
    ("TYPE_VAR", "A type variable: `$Item`."),
    ("HOOK_NAME", "A hook name: `@add`."),
    ("INT_NUMBER", "A whole number: `42`, `1_000`, `0x1f`."),
    (
        "FRACTION_NUMBER",
        "A number with a fractional part: `3.14`.",
    ),
    (
        "STRING",
        "A plain string: `'text'` or `\"text\"`, escapes kept raw.",
    ),
    ("WHITESPACE", "Spaces, tabs and line breaks."),
    (
        "COMMENT",
        "A `//` comment, up to (not including) the line break.",
    ),
    (
        "TEMPLATE_START",
        "The start of a template literal: an optional label and the backtick.",
    ),
    (
        "TEMPLATE_TEXT",
        "Literal text inside a template; escapes kept raw.",
    ),
    (
        "INTERPOLATION_START",
        "The `{` opening an interpolation in a template.",
    ),
    (
        "INTERPOLATION_END",
        "The `}` closing an interpolation in a template.",
    ),
    ("PLACEHOLDER", "A deferred placeholder: `{$name}`."),
    (
        "TEMPLATE_END",
        "The closing backtick of a template literal.",
    ),
    (
        "ERROR",
        "Text that couldn't be lexed or parsed; always comes with an error.",
    ),
    (
        "EOF",
        "The end of the input, as seen by the parser; never in a tree.",
    ),
];

fn keyword_kind(word: &str) -> String {
    format!("{}_KW", word.to_uppercase())
}

/// The `SyntaxKind` name for a token written in the grammar.
fn token_kind(name: &str) -> String {
    if let Some((_, kind)) = PUNCTUATION.iter().find(|(text, _)| *text == name) {
        return kind.to_string();
    }
    if KEYWORDS.contains(&name) || RESERVED.contains(&name) {
        return keyword_kind(name);
    }
    let upper = name.to_uppercase();
    if TOKENS.iter().any(|(kind, _)| *kind == upper) {
        return upper;
    }
    panic!("unknown token '{name}' in skate.ungram");
}

fn screaming_snake(camel: &str) -> String {
    let mut out = String::new();
    for (i, c) in camel.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_uppercase());
    }
    out
}

fn snake(camel: &str) -> String {
    screaming_snake(camel).to_lowercase()
}

/// A Rust-safe accessor name for a node type.
fn accessor(node: &str, many: bool) -> String {
    match (node, many) {
        ("Type", false) => "ty".to_string(),
        ("Type", true) => "types".to_string(),
        (node, false) => snake(node),
        (node, true) => format!("{}s", snake(node)),
    }
}

fn token_accessor(kind: &str) -> String {
    format!("{}_token", kind.trim_end_matches("_KW").to_lowercase())
}

#[derive(Debug)]
enum Field {
    /// A child node; `index` is its position among children of the same
    /// type when the type appears more than once (labelled positions).
    Node {
        name: String,
        ty: String,
        many: bool,
        index: Option<usize>,
    },
    Token {
        kind: String,
    },
    /// A labelled alternative of tokens, like `op:('+' | '-')`.
    TokenAlt {
        name: String,
        kinds: Vec<String>,
    },
}

fn is_enum(grammar: &Grammar, rule: &Rule) -> Option<Vec<String>> {
    let Rule::Alt(alternatives) = rule else {
        return None;
    };
    alternatives
        .iter()
        .map(|alternative| match alternative {
            Rule::Node(node) => Some(grammar[*node].name.clone()),
            _ => None,
        })
        .collect()
}

fn count_nodes(rule: &Rule, node: Node, count: &mut usize) {
    match rule {
        Rule::Node(n) if *n == node => *count += 1,
        Rule::Labeled { rule, .. } | Rule::Opt(rule) | Rule::Rep(rule) => {
            count_nodes(rule, node, count)
        }
        Rule::Seq(rules) | Rule::Alt(rules) => {
            for rule in rules {
                count_nodes(rule, node, count);
            }
        }
        _ => {}
    }
}

fn lower(
    grammar: &Grammar,
    top: &Rule,
    rule: &Rule,
    many: bool,
    fields: &mut Vec<Field>,
    seen: &mut Vec<(Node, usize)>,
) {
    match rule {
        Rule::Labeled { label, rule } => match &**rule {
            Rule::Node(node) => {
                let ty = grammar[*node].name.clone();
                let mut occurrences = 0;
                count_nodes(top, *node, &mut occurrences);
                let index = next_index(seen, *node);
                fields.push(Field::Node {
                    name: label.clone(),
                    ty,
                    many,
                    index: (occurrences > 1).then_some(index),
                });
            }
            Rule::Alt(alternatives) => {
                let kinds = alternatives
                    .iter()
                    .map(|alternative| match alternative {
                        Rule::Token(token) => token_kind(&grammar[*token].name),
                        other => panic!("label `{label}` on a non-token alternative: {other:?}"),
                    })
                    .collect();
                fields.push(Field::TokenAlt {
                    name: label.clone(),
                    kinds,
                });
            }
            other => lower(grammar, top, other, many, fields, seen),
        },
        Rule::Node(node) => {
            let ty = grammar[*node].name.clone();
            next_index(seen, *node);
            if let Some(Field::Node { many: existing, .. }) = fields
                .iter_mut()
                .find(|field| matches!(field, Field::Node { ty: t, index: None, .. } if *t == ty))
            {
                // `A (',' A)*`: one accessor returning all of them.
                *existing |= many;
                if many {
                    rename_to_plural(fields, &ty);
                }
                return;
            }
            fields.push(Field::Node {
                name: accessor(&ty, many),
                ty,
                many,
                index: None,
            });
        }
        Rule::Token(token) => {
            let kind = token_kind(&grammar[*token].name);
            if !fields
                .iter()
                .any(|field| matches!(field, Field::Token { kind: k } if *k == kind))
            {
                fields.push(Field::Token { kind });
            }
        }
        Rule::Seq(rules) | Rule::Alt(rules) => {
            for rule in rules {
                lower(grammar, top, rule, many, fields, seen);
            }
        }
        Rule::Opt(rule) => lower(grammar, top, rule, many, fields, seen),
        Rule::Rep(rule) => lower(grammar, top, rule, true, fields, seen),
    }
}

fn next_index(seen: &mut Vec<(Node, usize)>, node: Node) -> usize {
    match seen.iter_mut().find(|(n, _)| *n == node) {
        Some((_, count)) => {
            *count += 1;
            *count - 1
        }
        None => {
            seen.push((node, 1));
            0
        }
    }
}

fn rename_to_plural(fields: &mut [Field], ty: &str) {
    for field in fields {
        if let Field::Node {
            name,
            ty: t,
            index: None,
            ..
        } = field
            && t == ty
        {
            *name = accessor(ty, true);
        }
    }
}

fn generate_kinds(grammar: &Grammar) -> String {
    let mut out = String::from(
        "// Generated by tests/sourcegen.rs from its token table and skate.ungram.\n\
         // Do not edit; regenerate with `UPDATE_GENERATED=1 cargo test -p skate-syntax --test sourcegen`.\n\n\
         syntax_kinds! {\n    punctuation {\n",
    );
    for (text, kind) in PUNCTUATION {
        writeln!(out, "        {kind} => {text:?},").unwrap();
    }
    out.push_str("    }\n    keywords {\n");
    for word in KEYWORDS {
        writeln!(out, "        {} => {word:?},", keyword_kind(word)).unwrap();
    }
    out.push_str("    }\n    reserved {\n");
    for word in RESERVED {
        writeln!(out, "        {} => {word:?},", keyword_kind(word)).unwrap();
    }
    out.push_str("    }\n    tokens {\n");
    for (kind, doc) in TOKENS {
        writeln!(
            out,
            "        #[doc = {:?}]\n        {kind},",
            format!(" {doc}")
        )
        .unwrap();
    }
    out.push_str("    }\n    nodes {\n");
    for node in grammar.iter() {
        let data = &grammar[node];
        if is_enum(grammar, &data.rule).is_none() {
            writeln!(out, "        {},", screaming_snake(&data.name)).unwrap();
        }
    }
    out.push_str("    }\n}\n");
    out
}

fn generate_ast(grammar: &Grammar) -> String {
    let mut out = String::from(
        "// Generated by tests/sourcegen.rs from skate.ungram.\n\
         // Do not edit; regenerate with `UPDATE_GENERATED=1 cargo test -p skate-syntax --test sourcegen`.\n\n\
         #![allow(clippy::all)]\n\n\
         use rowan::ast::{AstChildren, AstNode, support};\n\n\
         use crate::{SkateLanguage, SyntaxKind::{self, *}, SyntaxNode, SyntaxToken};\n\n",
    );
    for node in grammar.iter() {
        let data = &grammar[node];
        let name = &data.name;
        if let Some(variants) = is_enum(grammar, &data.rule) {
            generate_enum(&mut out, name, &variants);
            continue;
        }
        let kind = screaming_snake(name);
        let mut fields = Vec::new();
        lower(
            grammar,
            &data.rule,
            &data.rule,
            false,
            &mut fields,
            &mut Vec::new(),
        );
        writeln!(
            out,
            "#[derive(Debug, Clone, PartialEq, Eq, Hash)]\npub struct {name} {{ pub(crate) syntax: SyntaxNode }}\n\n\
             impl AstNode for {name} {{\n\
                 type Language = SkateLanguage;\n\
                 fn can_cast(kind: SyntaxKind) -> bool {{ kind == {kind} }}\n\
                 fn cast(syntax: SyntaxNode) -> Option<Self> {{ Self::can_cast(syntax.kind()).then_some(Self {{ syntax }}) }}\n\
                 fn syntax(&self) -> &SyntaxNode {{ &self.syntax }}\n\
             }}\n"
        )
        .unwrap();
        writeln!(out, "impl {name} {{").unwrap();
        for field in &fields {
            match field {
                Field::Node {
                    name,
                    ty,
                    many: true,
                    ..
                } => writeln!(
                    out,
                    "pub fn {name}(&self) -> AstChildren<{ty}> {{ support::children(&self.syntax) }}"
                ),
                Field::Node {
                    name,
                    ty,
                    many: false,
                    index: Some(index),
                } => writeln!(
                    out,
                    "pub fn {name}(&self) -> Option<{ty}> {{ support::children(&self.syntax).nth({index}) }}"
                ),
                Field::Node {
                    name,
                    ty,
                    many: false,
                    index: None,
                } => writeln!(
                    out,
                    "pub fn {name}(&self) -> Option<{ty}> {{ support::child(&self.syntax) }}"
                ),
                Field::Token { kind } => writeln!(
                    out,
                    "pub fn {}(&self) -> Option<SyntaxToken> {{ support::token(&self.syntax, {kind}) }}",
                    token_accessor(kind)
                ),
                Field::TokenAlt { name, kinds } => writeln!(
                    out,
                    "pub fn {name}(&self) -> Option<SyntaxToken> {{ self.syntax.children_with_tokens().filter_map(|element| element.into_token()).find(|token| matches!(token.kind(), {})) }}",
                    kinds.join(" | ")
                ),
            }
            .unwrap();
        }
        out.push_str("}\n\n");
    }
    out
}

fn generate_enum(out: &mut String, name: &str, variants: &[String]) {
    writeln!(
        out,
        "#[derive(Debug, Clone, PartialEq, Eq, Hash)]\npub enum {name} {{"
    )
    .unwrap();
    for variant in variants {
        writeln!(out, "    {variant}({variant}),").unwrap();
    }
    out.push_str("}\n\n");
    let kinds: Vec<String> = variants.iter().map(|v| screaming_snake(v)).collect();
    writeln!(
        out,
        "impl AstNode for {name} {{\n    type Language = SkateLanguage;\n    fn can_cast(kind: SyntaxKind) -> bool {{ matches!(kind, {}) }}",
        kinds.join(" | ")
    )
    .unwrap();
    out.push_str("    fn cast(syntax: SyntaxNode) -> Option<Self> {\n        let node = match syntax.kind() {\n");
    for (variant, kind) in variants.iter().zip(&kinds) {
        writeln!(
            out,
            "            {kind} => {name}::{variant}({variant} {{ syntax }}),"
        )
        .unwrap();
    }
    out.push_str("            _ => return None,\n        };\n        Some(node)\n    }\n");
    out.push_str("    fn syntax(&self) -> &SyntaxNode {\n        match self {\n");
    for variant in variants {
        writeln!(out, "            {name}::{variant}(it) => &it.syntax,").unwrap();
    }
    out.push_str("        }\n    }\n}\n\n");
}

fn rustfmt(code: &str) -> String {
    let mut child = Command::new("rustfmt")
        .args(["--edition", "2024"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("rustfmt must be installed to run the generator");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(code.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "rustfmt failed on generated code");
    String::from_utf8(output.stdout).unwrap()
}

fn check_or_update(path: &Path, expected: &str) {
    let actual = std::fs::read_to_string(path).unwrap_or_default();
    if actual == expected {
        return;
    }
    if std::env::var_os("UPDATE_GENERATED").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, expected).unwrap();
        return;
    }
    panic!(
        "{} is out of date.\nRegenerate it with:\n    UPDATE_GENERATED=1 cargo test -p skate-syntax --test sourcegen",
        path.display()
    );
}

#[test]
fn generated_code_is_up_to_date() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let grammar: Grammar = std::fs::read_to_string(root.join("skate.ungram"))
        .unwrap()
        .parse()
        .expect("skate.ungram parses");

    let mut names = BTreeSet::new();
    for node in grammar.iter() {
        assert!(
            names.insert(grammar[node].name.clone()),
            "duplicate node {}",
            grammar[node].name
        );
    }

    check_or_update(
        &root.join("src/generated/kinds.rs"),
        &rustfmt(&generate_kinds(&grammar)),
    );
    check_or_update(
        &root.join("src/generated/ast.rs"),
        &rustfmt(&generate_ast(&grammar)),
    );
}
