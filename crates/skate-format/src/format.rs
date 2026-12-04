//! Turns a syntax tree into a document, one function per kind of node.
//!
//! Every token goes through [`Formatter::tok`] (or [`Formatter::skip`] for
//! tokens the formatter rewrites or drops), which also emits the comments
//! around it: comments on their own lines before the token, and a comment
//! after it on the same line. That way every comment is printed exactly
//! once, wherever it sits in the tree.

use std::collections::HashMap;

use skate_syntax::SyntaxKind::{self, *};
use skate_syntax::{SyntaxNode, SyntaxToken, trimmed_range};

use crate::doc::{Doc, arrow_body as arrow_body_doc, concat, group, indent, text};

/// A comment and what's around it in the source.
#[derive(Debug, Clone)]
struct Comment {
    text: String,
    /// A blank line separates it from what comes before.
    blank_before: bool,
}

#[derive(Default)]
struct TokenComments {
    /// Comments on their own lines before the token.
    leading: Vec<Comment>,
    /// A comment after the token on the same line.
    trailing: Option<String>,
    /// A blank line before the token (or its first leading comment).
    blank_before: bool,
    /// A blank line between the last leading comment and the token.
    blank_after_leading: bool,
}

pub(crate) struct Formatter {
    /// Comments by the start offset of the token they belong to.
    comments: HashMap<u32, TokenComments>,
    /// Comments after the last token of the file.
    end_comments: Vec<Comment>,
    /// How many comments have been printed (checked against the total).
    emitted: usize,
    total: usize,
}

fn start(token: &SyntaxToken) -> u32 {
    token.text_range().start().into()
}

fn significant_tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
}

/// The significant child elements (nodes and non-trivia tokens) of a node.
/// How many method calls make a chain worth laying out call by call:
/// two read fine either way, and keep the layout they had.
const CHAIN: usize = 3;

/// The calls of a method chain, outermost first: each a `FIELD_EXPR`
/// callee (`… .require`) and its `CALL_EXPR`. Stops at the first callee
/// that isn't a member, which is the chain's base.
fn chain_links(node: &SyntaxNode) -> Vec<(SyntaxNode, SyntaxNode)> {
    let mut links = Vec::new();
    let mut at = node.clone();
    while at.kind() == CALL_EXPR {
        let Some(callee) = at.first_child().filter(|c| c.kind() == FIELD_EXPR) else {
            break;
        };
        links.push((callee.clone(), at.clone()));
        match callee.first_child() {
            Some(base) => at = base,
            None => break,
        }
    }
    links
}

fn children(node: &SyntaxNode) -> Vec<skate_syntax::SyntaxElement> {
    node.children_with_tokens()
        .filter(|element| !element.kind().is_trivia())
        .collect()
}

fn child_token(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|element| element.into_token())
        .find(|token| token.kind() == kind)
}

fn child_nodes(node: &SyntaxNode) -> Vec<SyntaxNode> {
    node.children().collect()
}

impl Formatter {
    pub(crate) fn new(root: &SyntaxNode) -> Self {
        let mut comments: HashMap<u32, TokenComments> = HashMap::new();
        let mut pending: Vec<Comment> = Vec::new();
        let mut previous: Option<SyntaxToken> = None;
        let mut newline_since_previous = true;
        let mut newlines_before = 0;
        let mut total = 0;
        for token in root
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
        {
            match token.kind() {
                WHITESPACE => {
                    let newlines = token.text().matches('\n').count();
                    if newlines > 0 {
                        newline_since_previous = true;
                    }
                    newlines_before += newlines;
                }
                COMMENT => {
                    total += 1;
                    let text = token.text().trim_end().to_string();
                    match &previous {
                        Some(prev) if !newline_since_previous && pending.is_empty() => {
                            comments.entry(start(prev)).or_default().trailing = Some(text);
                        }
                        _ => pending.push(Comment {
                            text,
                            blank_before: newlines_before >= 2,
                        }),
                    }
                    newlines_before = 0;
                    newline_since_previous = false;
                }
                _ => {
                    let entry = comments.entry(start(&token)).or_default();
                    entry.blank_before = match pending.first() {
                        Some(first) => first.blank_before,
                        None => newlines_before >= 2,
                    };
                    entry.blank_after_leading = !pending.is_empty() && newlines_before >= 2;
                    entry.leading = std::mem::take(&mut pending);
                    previous = Some(token);
                    newline_since_previous = false;
                    newlines_before = 0;
                }
            }
        }
        Formatter {
            comments,
            end_comments: pending,
            emitted: 0,
            total,
        }
    }

    pub(crate) fn all_comments_emitted(&self) -> bool {
        self.emitted == self.total
    }

    /// The comments that go before a token, as a document.
    fn leading(&mut self, token: &SyntaxToken) -> Doc {
        let Some(entry) = self.comments.get_mut(&start(token)) else {
            return concat(vec![]);
        };
        let leading = std::mem::take(&mut entry.leading);
        let blank_after = std::mem::take(&mut entry.blank_after_leading);
        self.emitted += leading.len();
        let mut docs = Vec::new();
        if !leading.is_empty() {
            docs.push(Doc::FreshLine);
        }
        for (i, comment) in leading.into_iter().enumerate() {
            if i > 0 && comment.blank_before {
                docs.push(Doc::HardLine);
            }
            docs.push(text(comment.text));
            docs.push(Doc::HardLine);
        }
        if blank_after {
            docs.push(Doc::HardLine);
        }
        concat(docs)
    }

    fn trailing(&mut self, token: &SyntaxToken) -> Doc {
        match self
            .comments
            .get_mut(&start(token))
            .and_then(|entry| entry.trailing.take())
        {
            Some(comment) => {
                self.emitted += 1;
                Doc::LineSuffix(format!(" {comment}"))
            }
            None => concat(vec![]),
        }
    }

    /// The comments on their own lines before a closing bracket, each
    /// starting a new line, for the caller to print indented inside the
    /// brackets rather than at the bracket's indentation. `None` when
    /// there are none. After items (`after_items`), a blank line before
    /// the first comment is kept.
    fn closing_comments(&mut self, token: &SyntaxToken, after_items: bool) -> Option<Doc> {
        let entry = self.comments.get_mut(&start(token))?;
        if entry.leading.is_empty() {
            return None;
        }
        let leading = std::mem::take(&mut entry.leading);
        // A blank line before the bracket itself isn't kept.
        entry.blank_after_leading = false;
        self.emitted += leading.len();
        let mut docs = Vec::new();
        for (i, comment) in leading.into_iter().enumerate() {
            docs.push(Doc::HardLine);
            if comment.blank_before && (i > 0 || after_items) {
                docs.push(Doc::HardLine);
            }
            docs.push(text(comment.text));
        }
        Some(concat(docs))
    }

    /// The comments on their own lines above a statement or an item,
    /// printed before its document rather than inside it, so that the
    /// line they end doesn't break the groups of its first line
    /// (`first ??\n    panic('a')` under a comment).
    fn comments_above(&mut self, element: &skate_syntax::SyntaxElement) -> Doc {
        match first_token(element) {
            Some(token) => self.leading(&token),
            None => concat(vec![]),
        }
    }

    /// Whether a comment follows this token on its line.
    fn has_trailing(&self, token: &SyntaxToken) -> bool {
        self.comments
            .get(&start(token))
            .is_some_and(|entry| entry.trailing.is_some())
    }

    /// Whether comments on their own lines come before this token.
    fn has_leading(&self, token: &SyntaxToken) -> bool {
        self.comments
            .get(&start(token))
            .is_some_and(|entry| !entry.leading.is_empty())
    }

    /// Whether a blank line came before this token in the source.
    fn blank_before(&self, token: &SyntaxToken) -> bool {
        self.comments
            .get(&start(token))
            .is_some_and(|entry| entry.blank_before)
    }

    /// A token as written, with its comments.
    /// A token as written, except that a name is written composed
    /// (NFC), the spelling Skate compares names in.
    fn tok(&mut self, token: &SyntaxToken) -> Doc {
        let written = if is_name_token(token.kind()) {
            skate_syntax::names::normalized(token.text()).into_owned()
        } else {
            token.text().to_string()
        };
        self.tok_as(token, written)
    }

    /// A token printed as `replacement`, with its comments.
    fn tok_as(&mut self, token: &SyntaxToken, replacement: String) -> Doc {
        let leading = self.leading(token);
        let trailing = self.trailing(token);
        concat(vec![leading, text(replacement), trailing])
    }

    /// Only a token's comments (the token itself is dropped or rewritten).
    fn skip(&mut self, token: &SyntaxToken) -> Doc {
        let leading = self.leading(token);
        let trailing = self.trailing(token);
        concat(vec![leading, trailing])
    }

    /// A template literal: its label touching the backtick
    /// (`` sql`…` ``), and the template itself exactly as written.
    fn template(&mut self, node: &SyntaxNode) -> Doc {
        match node.children().find(|child| child.kind() == NAME_REF) {
            Some(label) => {
                let label = self.node(&label);
                concat(vec![label, self.verbatim(node, 1)])
            }
            None => self.verbatim(node, 0),
        }
    }

    /// A node exactly as written, without its first `skip` tokens: its
    /// text from the first to the last token, with its comments counted.
    fn verbatim(&mut self, node: &SyntaxNode, skip: usize) -> Doc {
        let tokens: Vec<SyntaxToken> = significant_tokens(node).skip(skip).collect();
        let (Some(first), Some(last)) = (tokens.first(), tokens.last()) else {
            return concat(vec![]);
        };
        let leading = self.leading(first);
        let trailing = self.trailing(last);
        let inner_comments = node
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| {
                token.kind() == COMMENT
                    && token.text_range().start() > first.text_range().start()
                    && token.text_range().end() <= last.text_range().start()
            })
            .count();
        self.emitted += inner_comments;
        for token in &tokens[1..] {
            if let Some(entry) = self.comments.get_mut(&start(token)) {
                entry.leading.clear();
            }
        }
        for token in &tokens[..tokens.len() - 1] {
            if let Some(entry) = self.comments.get_mut(&start(token)) {
                entry.trailing = None;
            }
        }
        // As written, except that the names in it (a placeholder's, or
        // one in an interpolation) are written composed, as everywhere
        // else.
        let (from, to) = (first.text_range().start(), last.text_range().end());
        let written: String = node
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.text_range().start() >= from && token.text_range().end() <= to)
            .map(|token| {
                if is_name_token(token.kind()) {
                    skate_syntax::names::normalized(token.text()).into_owned()
                } else {
                    token.text().to_string()
                }
            })
            .collect();
        concat(vec![leading, text(&written), trailing])
    }

    /// Formats any node by its kind.
    pub(crate) fn node(&mut self, node: &SyntaxNode) -> Doc {
        match node.kind() {
            SOURCE_FILE => self.source_file(node),
            IMPORT_DECL => self.import_decl(node),
            IMPORT_LIST => self.list(node, L_BRACK, R_BRACK, false),
            IMPORT_ITEM | RECORD_PAT_FIELD => self.spaced(node),
            RENAME => self.rename(node),
            TYPE_DECL => self.type_decl(node),
            GENERIC_PARAM_LIST | GENERIC_ARG_LIST => self.list(node, LT, GT, false),
            EXTENDS_CLAUSE => self.extends_clause(node),
            BINDING_DECL => self.binding_decl(node),
            TYPE_ANNOTATION | RET_TYPE => self.annotation(node),
            EXPR_STMT => self.expr_stmt(node),
            POSTFIX_IF => self.spaced(node),
            ASSIGN_STMT => self.assign_stmt(node),
            IF_STMT | ELSE_BRANCH | WHILE_STMT | DEFER_STMT => self.spaced(node),
            FOR_STMT => self.for_stmt(node),
            CONDITION | PAREN_EXPR | PAREN_TYPE => self.tight(node),
            RECORD_PAT | RECORD_TYPE | OBJECT_EXPR => self.list(node, L_CURLY, R_CURLY, true),
            ARRAY_PAT | ARRAY_EXPR => self.list(node, L_BRACK, R_BRACK, false),
            BINDING_PAT => self.binding_pat(node),
            RECORD_TYPE_FIELD | OBJECT_FIELD | NAMED_ARG => self.field(node),
            RECORD_TYPE_GETTER | RECORD_TYPE_SETTER | PRIVACY => self.spaced(node),
            UNION_TYPE => self.union_type(node),
            FUNCTION_TYPE | MATCH_ARM | DEFAULT => self.spaced(node),
            TYPE_VAR_TYPE | META_TYPE | IS_EXPR | TYPE_ARG_EXPR => self.spaced(node),
            LITERAL => self.literal(node),
            PREFIX_EXPR => self.prefix_expr(node),
            BIN_EXPR => self.bin_expr(node),
            TERNARY_EXPR => self.ternary(node),
            ARG_LIST => self.arg_list(node),
            PARAM_LIST => self.list(node, L_PAREN, R_PAREN, false),
            PARAM => self.param(node),
            LAMBDA_EXPR => self.lambda(node),
            MATCH_EXPR => self.match_expr(node),
            BLOCK_EXPR => self.block(node),
            RETURN_EXPR => self.return_expr(node),
            FAIL_EXPR => self.spaced(node),
            // `$Params = {}`: a default, spaced like an assignment.
            GENERIC_PARAM => self.spaced(node),
            TEMPLATE_LITERAL => self.template(node),
            CALL_EXPR if chain_links(node).len() >= CHAIN => self.chain(node),
            // Names, paths, calls, fields, indexing, spreads, simple
            // patterns and types: their parts sit next to each other.
            _ => self.tight(node),
        }
    }

    /// A chain of method calls, `Validator.create(T).require(…).require(…)`:
    /// on one line if it fits, otherwise one call per line, indented
    /// under where the chain starts. A chain that starts with a type's
    /// name keeps its first call there (`Validator.create(T)`), since
    /// that's what makes the value the rest work on.
    fn chain(&mut self, node: &SyntaxNode) -> Doc {
        let links = chain_links(node);
        let head = links
            .last()
            .and_then(|(field, _)| field.first_child())
            .expect("a chain has a base");
        let keeps_first = head.kind() == NAME_REF
            && head
                .text()
                .to_string()
                .trim()
                .starts_with(char::is_uppercase);
        let mut first = vec![self.node(&head)];
        let mut rest = Vec::new();
        for (i, (field, call)) in links.iter().rev().enumerate() {
            let mut link = Vec::new();
            for element in children(field).iter().skip(1) {
                link.push(self.element(element));
            }
            for element in children(call).iter().skip(1) {
                link.push(self.element(element));
            }
            if i == 0 && keeps_first {
                first.push(concat(link));
            } else {
                rest.push(Doc::SoftLine);
                rest.push(concat(link));
            }
        }
        first.push(indent(rest));
        group(first)
    }

    /// An element: a node formatted by kind, or a token as written.
    fn element(&mut self, element: &skate_syntax::SyntaxElement) -> Doc {
        match element {
            rowan::NodeOrToken::Node(node) => self.node(node),
            rowan::NodeOrToken::Token(token) => self.tok(token),
        }
    }

    /// All parts directly next to each other: `a.b`, `f(x)`, `User[]`.
    fn tight(&mut self, node: &SyntaxNode) -> Doc {
        let docs = children(node)
            .iter()
            .map(|element| self.element(element))
            .collect();
        concat(docs)
    }

    /// All parts separated by single spaces, except before `;`, `,`, and
    /// type annotations: `if (x) { … } else { … }`, `x is Type`.
    fn spaced(&mut self, node: &SyntaxNode) -> Doc {
        let mut docs = Vec::new();
        for (i, element) in children(node).iter().enumerate() {
            let no_space = matches!(
                element.kind(),
                SEMICOLON | COMMA | TYPE_ANNOTATION | RET_TYPE
            );
            if i > 0 && !no_space {
                docs.push(text(" "));
            }
            docs.push(self.element(element));
        }
        concat(docs)
    }

    /// `: Type`
    fn annotation(&mut self, node: &SyntaxNode) -> Doc {
        let mut docs = Vec::new();
        for element in children(node) {
            docs.push(self.element(&element));
            if matches!(element.kind(), COLON | MUTABLE_KW) {
                docs.push(text(" "));
            }
        }
        concat(docs)
    }

    /// A comma-separated list between `open` and `close`. Flat lists have
    /// no trailing comma (and, with `spaces`, spaces inside the brackets:
    /// `{ a, b }`); broken lists put each item on its own line with a
    /// trailing comma.
    fn list(
        &mut self,
        node: &SyntaxNode,
        open: SyntaxKind,
        close: SyntaxKind,
        spaces: bool,
    ) -> Doc {
        let mut open_doc = concat(vec![]);
        let mut close_doc = concat(vec![]);
        let mut opener_comment = false;
        let mut closing = None;
        let mut items: Vec<(Doc, bool)> = Vec::new();
        let mut separators = Vec::new();
        // In a record type, a member written over several lines (a getter
        // or setter with a block body) stands apart: a blank line before
        // and after it, its setter kept directly under it.
        let groups = if node.kind() == RECORD_TYPE {
            member_groups(node)
        } else {
            HashMap::new()
        };
        let mut after_block_member = false;
        for element in children(node) {
            match element {
                rowan::NodeOrToken::Token(ref token) if token.kind() == open => {
                    opener_comment = self.has_trailing(token);
                    open_doc = self.tok(token);
                }
                rowan::NodeOrToken::Token(ref token) if token.kind() == close => {
                    closing = self.closing_comments(token, !items.is_empty());
                    close_doc = self.tok(token);
                }
                rowan::NodeOrToken::Token(ref token) if token.kind() == COMMA => {
                    separators.push(self.skip(token));
                }
                other => {
                    let group = other
                        .as_node()
                        .and_then(|n| groups.get(&trimmed_range(n).start))
                        .copied();
                    let blank = match group {
                        // A setter under its member: never apart from it.
                        Some(Group::Setter) => false,
                        Some(Group::Member { multiline }) => {
                            let blank = first_token(&other).is_some_and(|t| self.blank_before(&t))
                                || multiline
                                || after_block_member;
                            after_block_member = multiline;
                            blank
                        }
                        None => {
                            let blank = first_token(&other).is_some_and(|t| self.blank_before(&t))
                                || after_block_member;
                            after_block_member = false;
                            blank
                        }
                    };
                    let comments = self.comments_above(&other);
                    let doc = concat(vec![comments, self.element(&other)]);
                    items.push((doc, blank && !items.is_empty()));
                }
            }
        }
        if items.is_empty() {
            // Only comments inside: on their own lines, indented.
            if closing.is_none() && !opener_comment {
                return concat(vec![open_doc, concat(separators), close_doc]);
            }
            return concat(vec![
                open_doc,
                concat(separators),
                indent(vec![closing.unwrap_or_else(|| concat(vec![]))]),
                Doc::HardLine,
                close_doc,
            ]);
        }
        // A record type with a getter's function holds code, so it's
        // always one entry per line.
        let has_getter = node.kind() == RECORD_TYPE
            && node.children().any(|c| {
                matches!(c.kind(), RECORD_TYPE_GETTER | RECORD_TYPE_SETTER)
                    && c.children().any(|f| f.kind() == LAMBDA_EXPR)
            });
        let edge = if has_getter {
            Doc::HardLine
        } else if spaces {
            Doc::Line
        } else {
            Doc::SoftLine
        };
        let mut inner = vec![edge.clone()];
        let count = items.len();
        let mut separators = separators.into_iter();
        for (i, (item, blank)) in items.into_iter().enumerate() {
            if i > 0 {
                inner.push(Doc::Line);
                if blank {
                    inner.push(Doc::SoftLine);
                }
            }
            inner.push(item);
            if i + 1 < count {
                inner.push(text(","));
                if let Some(separator) = separators.next() {
                    inner.push(separator);
                }
            } else {
                inner.push(Doc::IfBreak(","));
                if let Some(separator) = separators.next() {
                    inner.push(separator);
                }
            }
        }
        // Comments after the last item, which break the list.
        if let Some(closing) = closing {
            inner.push(closing);
        }
        group(vec![open_doc, indent(inner), edge, close_doc])
    }

    /// Statements one per line, keeping at most one blank line between
    /// them.
    fn statements(&mut self, statements: &[SyntaxNode]) -> Doc {
        let mut docs = Vec::new();
        for (i, statement) in statements.iter().enumerate() {
            if i > 0 {
                docs.push(Doc::HardLine);
                if first_token(&rowan::NodeOrToken::Node(statement.clone()))
                    .is_some_and(|token| self.blank_before(&token))
                {
                    docs.push(Doc::HardLine);
                }
            }
            let element = rowan::NodeOrToken::Node(statement.clone());
            docs.push(self.comments_above(&element));
            docs.push(self.node(statement));
        }
        concat(docs)
    }

    fn source_file(&mut self, node: &SyntaxNode) -> Doc {
        let statements = child_nodes(node);
        let mut docs = vec![self.statements(&statements)];
        let end = std::mem::take(&mut self.end_comments);
        self.emitted += end.len();
        for (i, comment) in end.into_iter().enumerate() {
            if !statements.is_empty() || i > 0 {
                docs.push(Doc::HardLine);
                if comment.blank_before {
                    docs.push(Doc::HardLine);
                }
            }
            docs.push(text(comment.text));
        }
        concat(docs)
    }

    fn import_decl(&mut self, node: &SyntaxNode) -> Doc {
        self.spaced(node)
    }

    fn rename(&mut self, node: &SyntaxNode) -> Doc {
        self.spaced(node)
    }

    fn type_decl(&mut self, node: &SyntaxNode) -> Doc {
        let mut docs = Vec::new();
        for (i, element) in children(node).iter().enumerate() {
            // A union laid out one alternative per line starts its own.
            let attached = matches!(element.kind(), SEMICOLON | GENERIC_PARAM_LIST)
                || element
                    .as_node()
                    .is_some_and(|node| self.union_has_comments(node));
            if i > 0 && !attached {
                docs.push(text(" "));
            }
            // The body breaks on its own: it mustn't split the header's
            // `<…>` (or `extends` list) for its own length, whether it's a
            // record or an alias's function type.
            if matches!(element.kind(), RECORD_TYPE | FUNCTION_TYPE) {
                docs.push(Doc::MayEndLine);
            }
            docs.push(self.element(element));
        }
        concat(docs)
    }

    fn extends_clause(&mut self, node: &SyntaxNode) -> Doc {
        let mut docs = Vec::new();
        for element in children(node) {
            match element.kind() {
                COMMA => docs.push(text(", ")),
                EXTENDS_KW => {
                    docs.push(self.element(&element));
                    docs.push(text(" "));
                }
                _ => docs.push(self.element(&element)),
            }
        }
        concat(docs)
    }

    fn binding_decl(&mut self, node: &SyntaxNode) -> Doc {
        self.spaced(node)
    }

    fn expr_stmt(&mut self, node: &SyntaxNode) -> Doc {
        self.spaced(node)
    }

    fn assign_stmt(&mut self, node: &SyntaxNode) -> Doc {
        self.spaced(node)
    }

    fn for_stmt(&mut self, node: &SyntaxNode) -> Doc {
        // `for (constant item in items) { … }`
        let mut docs = Vec::new();
        let mut previous: Option<SyntaxKind> = None;
        for element in children(node) {
            let kind = element.kind();
            let space = !matches!(
                (previous, kind),
                (None, _) | (Some(L_PAREN), _) | (_, R_PAREN)
            );
            if space {
                docs.push(text(" "));
            }
            docs.push(self.element(&element));
            previous = Some(kind);
        }
        concat(docs)
    }

    fn binding_pat(&mut self, node: &SyntaxNode) -> Doc {
        // `name: Type`
        self.annotation(node)
    }

    /// `name: value`, `name = value`, `name: Type`, a shorthand
    /// field or a spread. Quoted keys that are valid names lose their
    /// quotes.
    fn field(&mut self, node: &SyntaxNode) -> Doc {
        let mut docs = Vec::new();
        for (i, element) in children(node).into_iter().enumerate() {
            match element.kind() {
                COLON | PRIVACY => {
                    docs.push(self.element(&element));
                    docs.push(text(" "));
                }
                EQ => {
                    docs.push(text(" "));
                    docs.push(self.element(&element));
                    docs.push(text(" "));
                }
                // A field's default, `theme: string = 'light'`, which
                // spaces its own `=`.
                DEFAULT => {
                    docs.push(text(" "));
                    docs.push(self.element(&element));
                }
                // Only the key (the field's first part) may lose its quotes.
                LITERAL if node.kind() == OBJECT_FIELD && i == 0 => {
                    let literal = element.as_node().expect("literal is a node").clone();
                    docs.push(self.object_key(&literal));
                }
                _ => docs.push(self.element(&element)),
            }
        }
        concat(docs)
    }

    /// A quoted object key, without quotes when it's a plain name.
    fn object_key(&mut self, literal: &SyntaxNode) -> Doc {
        let Some(token) = child_token(literal, STRING) else {
            return self.literal(literal);
        };
        let raw = token.text();
        let inner = &raw[1..raw.len().saturating_sub(1)];
        // A key is text and keeps its spelling, so only one already
        // composed may lose its quotes: as a name it would be composed.
        let plain_name =
            skate_syntax::names::is_name(inner) && skate_syntax::names::normalized(inner) == inner;
        if plain_name {
            self.tok_as(&token, inner.to_string())
        } else {
            self.literal(literal)
        }
    }

    /// Whether comments sit on their own lines among a union's
    /// alternatives (doc comments, usually): then each alternative goes
    /// on its own line, the first one too, below the `=`.
    fn union_has_comments(&self, node: &SyntaxNode) -> bool {
        node.kind() == UNION_TYPE
            && children(node).iter().any(|element| {
                let token = match element {
                    skate_syntax::SyntaxElement::Token(token) => Some(token.clone()),
                    skate_syntax::SyntaxElement::Node(node) => significant_tokens(node).next(),
                };
                token.is_some_and(|token| {
                    self.comments
                        .get(&start(&token))
                        .is_some_and(|entry| !entry.leading.is_empty())
                })
            })
    }

    /// A union with comments among its alternatives, one per line.
    fn union_type_broken(&mut self, node: &SyntaxNode) -> Doc {
        let mut docs = vec![Doc::HardLine];
        for element in children(node) {
            if element.kind() == PIPE {
                docs.push(Doc::HardLine);
                docs.push(self.element(&element));
                docs.push(text(" "));
            } else {
                docs.push(self.element(&element));
            }
        }
        indent(docs)
    }

    fn union_type(&mut self, node: &SyntaxNode) -> Doc {
        if self.union_has_comments(node) {
            return self.union_type_broken(node);
        }
        let mut first = Vec::new();
        let mut rest = Vec::new();
        for element in children(node) {
            if element.kind() == PIPE {
                rest.push(Doc::Line);
                rest.push(self.element(&element));
                rest.push(text(" "));
            } else if rest.is_empty() && first.is_empty() {
                first.push(self.element(&element));
            } else {
                rest.push(self.element(&element));
            }
        }
        group(vec![concat(first), indent(rest)])
    }

    /// Literals: strings use single quotes.
    fn literal(&mut self, node: &SyntaxNode) -> Doc {
        let Some(token) = node
            .children_with_tokens()
            .filter_map(|element| element.into_token())
            .find(|token| !token.kind().is_trivia())
        else {
            return concat(vec![]);
        };
        if token.kind() == STRING && token.text().starts_with('"') {
            let normalised = single_quoted(token.text());
            return self.tok_as(&token, normalised);
        }
        // Numbers, keywords, and negative numbers in patterns (`-1`).
        self.tight(node)
    }

    fn prefix_expr(&mut self, node: &SyntaxNode) -> Doc {
        let mut docs = Vec::new();
        for element in children(node) {
            let is_try = element.kind() == TRY_KW;
            docs.push(self.element(&element));
            if is_try {
                docs.push(text(" "));
            }
        }
        concat(docs)
    }

    /// `left op right`, breaking after the operator when it doesn't fit.
    /// A chain of operators whose first operand ends in a closing
    /// bracket (`find(…) ?? panic('git')`) is `bracket_chain`'s.
    fn bin_expr(&mut self, node: &SyntaxNode) -> Doc {
        if leftmost_operand(node).is_some_and(|first| ends_in_closing_bracket(&first)) {
            let (first, tail) = self.bracket_chain(node);
            return concat(vec![first, tail]);
        }
        let parts = children(node);
        let mut docs = Vec::new();
        let mut rest = Vec::new();
        let mut seen_op = false;
        for element in &parts {
            if !seen_op && element.as_token().is_some() {
                seen_op = true;
                docs.push(text(" "));
                docs.push(self.element(element));
                rest.push(Doc::Line);
            } else if seen_op {
                rest.push(self.element(element));
            } else {
                docs.push(self.element(element));
            }
        }
        docs.push(indent(rest));
        group(docs)
    }

    /// A chain of operators whose first operand ends in a closing
    /// bracket, as that operand and the rest: the rest is grouped
    /// without the operand, so when the operand breaks inside
    /// (`find(\n…\n)`) the operators and operands after it stay on its
    /// last line if they fit there: `) ?? panic('git')`. The operand is
    /// measured up to the operator after it, as in any chain, so one
    /// that fits keeps its line and the chain breaks after operators.
    fn bracket_chain(&mut self, node: &SyntaxNode) -> (Doc, Doc) {
        let mut docs = Vec::new();
        let mut first = concat(vec![]);
        let mut seen_op = false;
        for element in &children(node) {
            if !seen_op && element.as_token().is_some() {
                seen_op = true;
                docs.push(text(" "));
                docs.push(self.element(element));
                docs.push(Doc::MayEndLine);
            } else if seen_op {
                let right = self.element(element);
                docs.push(indent(vec![Doc::Line, right]));
            } else {
                match element {
                    rowan::NodeOrToken::Node(left) if left.kind() == BIN_EXPR => {
                        let (operand, tail) = self.bracket_chain(left);
                        first = operand;
                        docs.push(tail);
                    }
                    _ => first = self.element(element),
                }
            }
        }
        (first, group(docs))
    }

    fn ternary(&mut self, node: &SyntaxNode) -> Doc {
        let mut docs = Vec::new();
        let mut branches = Vec::new();
        for element in children(node) {
            match element.kind() {
                QUESTION | COLON => {
                    branches.push(Doc::Line);
                    branches.push(self.element(&element));
                    branches.push(text(" "));
                }
                _ if branches.is_empty() => docs.push(self.element(&element)),
                _ => branches.push(self.element(&element)),
            }
        }
        docs.push(indent(branches));
        group(docs)
    }

    /// Arguments. A single lambda, object or array argument, or a block
    /// lambda last after simple arguments, hugs the parentheses:
    /// `items.map((item) => { … })`, `describe('x', () => { … })`.
    fn arg_list(&mut self, node: &SyntaxNode) -> Doc {
        // A comment before `)` needs a line inside the list, so the
        // arguments are listed one per line rather than hugged.
        if child_token(node, R_PAREN).is_some_and(|token| self.has_leading(&token)) {
            return self.list(node, L_PAREN, R_PAREN, false);
        }
        if let Some(opener) = hugs_last_literal(node) {
            return self.hug_last(node, opener);
        }
        if !hugs_arguments(node) {
            return self.list(node, L_PAREN, R_PAREN, false);
        }
        let mut docs = Vec::new();
        for element in children(node) {
            match element.kind() {
                COMMA => {
                    let token = element.as_token().expect("comma token").clone();
                    let comments = self.skip(&token);
                    if !is_last_comma(node, &token) {
                        docs.push(text(","));
                        docs.push(comments);
                        docs.push(text(" "));
                    } else {
                        docs.push(comments);
                    }
                }
                _ => docs.push(self.element(&element)),
            }
        }
        concat(docs)
    }

    /// `send(url, { … })`: the arguments before the last on the call's
    /// line and the record or array breaking inside, when that much
    /// fits; one argument per line when it doesn't.
    fn hug_last(&mut self, node: &SyntaxNode, opener: &'static str) -> Doc {
        let last = child_nodes(node).last().cloned().expect("a last argument");
        let mut before = Vec::new();
        let mut after = Vec::new();
        let mut seen_last = false;
        for element in children(node) {
            let into = if seen_last { &mut after } else { &mut before };
            match element.kind() {
                COMMA => {
                    let token = element.as_token().expect("comma token").clone();
                    let comments = self.skip(&token);
                    if !is_last_comma(node, &token) {
                        into.push(text(","));
                        into.push(comments);
                        into.push(text(" "));
                    } else {
                        into.push(comments);
                    }
                }
                _ if element.as_node() == Some(&last) => {
                    seen_last = true;
                    after.push(self.element(&element));
                }
                _ => into.push(self.element(&element)),
            }
        }
        let fallback = self.list(node, L_PAREN, R_PAREN, false);
        Doc::HugLast {
            before,
            opener,
            last: Box::new(concat(after)),
            fallback: Box::new(fallback),
        }
    }

    fn param(&mut self, node: &SyntaxNode) -> Doc {
        let mut docs = Vec::new();
        for (i, element) in children(node).iter().enumerate() {
            if i > 0 && matches!(element.kind(), RENAME | DEFAULT) {
                docs.push(text(" "));
            }
            docs.push(self.element(element));
        }
        concat(docs)
    }

    /// `(params): Type => body`. A block whose only statement is
    /// `return value;` becomes `=> value` (`=> ({ … })` for an object).
    fn lambda(&mut self, node: &SyntaxNode) -> Doc {
        let mut docs = Vec::new();
        let mut after_arrow = false;
        for element in children(node) {
            match element.kind() {
                FAT_ARROW => {
                    docs.push(text(" "));
                    docs.push(self.element(&element));
                    after_arrow = true;
                }
                BLOCK_EXPR => {
                    let block = element.as_node().expect("block is a node").clone();
                    match lone_return_value(&block) {
                        Some(value) => {
                            let body = self.lone_return(&block, &value);
                            docs.push(arrow_body(&value, body));
                        }
                        None => {
                            docs.push(text(" "));
                            docs.push(self.block(&block));
                        }
                    }
                }
                _ if after_arrow => {
                    let body = self.element(&element);
                    match element.as_node() {
                        Some(value) => docs.push(arrow_body(value, body)),
                        None => docs.extend([text(" "), body]),
                    }
                }
                _ => docs.push(self.element(&element)),
            }
        }
        concat(docs)
    }

    fn lone_return(&mut self, block: &SyntaxNode, value: &SyntaxNode) -> Doc {
        // Tokens of the block other than the value's are dropped; they
        // have no comments (checked by `lone_return_value`).
        for token in significant_tokens(block) {
            if !value.text_range().contains_range(token.text_range()) {
                self.skip(&token);
            }
        }
        let doc = self.node(value);
        if value.kind() == OBJECT_EXPR {
            concat(vec![text("("), doc, text(")")])
        } else {
            doc
        }
    }

    fn match_expr(&mut self, node: &SyntaxNode) -> Doc {
        // `match (value) {` then one arm per line, each with a comma.
        let mut head = Vec::new();
        let mut arms = Vec::new();
        let mut close = concat(vec![]);
        let mut in_arms = false;
        for element in children(node) {
            match element.kind() {
                L_CURLY => {
                    head.push(text(" "));
                    head.push(self.element(&element));
                    in_arms = true;
                }
                R_CURLY => {
                    let token = element.as_token().expect("brace token").clone();
                    let after_arms = !arms.is_empty();
                    if let Some(closing) = self.closing_comments(&token, after_arms) {
                        arms.push(closing);
                    }
                    close = self.tok(&token);
                }
                COMMA => {
                    let token = element.as_token().expect("comma token").clone();
                    arms.push(self.skip(&token));
                }
                MATCH_ARM => {
                    arms.push(Doc::HardLine);
                    arms.push(self.element(&element));
                    arms.push(text(","));
                }
                MATCH_KW => {
                    head.push(self.element(&element));
                    head.push(text(" "));
                }
                _ if !in_arms => head.push(self.element(&element)),
                _ => arms.push(self.element(&element)),
            }
        }
        concat(vec![concat(head), indent(arms), Doc::HardLine, close])
    }

    fn block(&mut self, node: &SyntaxNode) -> Doc {
        let open = child_token(node, L_CURLY);
        let close = child_token(node, R_CURLY);
        let statements = child_nodes(node);
        let opener_comment = open.as_ref().is_some_and(|token| self.has_trailing(token));
        let open = open.map_or(concat(vec![]), |token| self.tok(&token));
        let body = if statements.is_empty() {
            concat(vec![])
        } else {
            concat(vec![Doc::HardLine, self.statements(&statements)])
        };
        // Comments before `}`, after the statements or alone in the
        // block, are indented like statements.
        let closing = close
            .as_ref()
            .and_then(|token| self.closing_comments(token, !statements.is_empty()));
        let close = close.map_or(concat(vec![]), |token| self.tok(&token));
        if statements.is_empty() && closing.is_none() && !opener_comment {
            return concat(vec![open, close]);
        }
        concat(vec![
            open,
            indent(vec![body, closing.unwrap_or_else(|| concat(vec![]))]),
            Doc::HardLine,
            close,
        ])
    }

    /// `return failure(x)` is written `fail x`.
    fn return_expr(&mut self, node: &SyntaxNode) -> Doc {
        if let Some(argument) = failure_argument(node) {
            let return_token = child_token(node, RETURN_KW).expect("return keyword");
            let call = child_nodes(node).remove(0);
            let fail = self.tok_as(&return_token, "fail".to_string());
            for token in significant_tokens(&call) {
                if !argument.text_range().contains_range(token.text_range()) {
                    self.skip(&token);
                }
            }
            let value = self.node(&argument);
            return concat(vec![fail, text(" "), value]);
        }
        self.spaced(node)
    }
}

/// An expression body after `=>`: on the same line when it fits, else on
/// the next, indented, so a short parameter list stays on one line rather
/// than being split to make room. A body that opens a block of its own
/// (`match`, an object, an array, a lambda, a template written over
/// several lines) stays on the `=>` line and breaks inside, as a block
/// body does, and so does `native`.
fn arrow_body(value: &SyntaxNode, body: Doc) -> Doc {
    // `=> ({ … })`: the parentheses only let an object be a body.
    let mut value = value.clone();
    while value.kind() == PAREN_EXPR {
        match value.children().next() {
            Some(inner) => value = inner,
            None => break,
        }
    }
    let opens_block = match value.kind() {
        MATCH_EXPR | OBJECT_EXPR | ARRAY_EXPR | LAMBDA_EXPR => true,
        TEMPLATE_LITERAL => value.text().to_string().contains('\n'),
        // A standard-library declaration's `native` says where the body
        // is; alone on a line it would read as an expression.
        NAME_REF => value.text() == "native",
        _ => false,
    };
    if opens_block {
        return concat(vec![text(" "), body]);
    }
    // `=> Request({`: a call that hugs its last argument can break inside
    // it, so when it doesn't fit on the next line either it stays on the
    // `=>` line like a block.
    // Only an argument that is printed as a block: a lambda whose block
    // is a lone `return` is printed as an expression, and an expression
    // lambda moves to the next line with its call, as any body does.
    let breaks_inside = |arg: &SyntaxNode| match arg.kind() {
        OBJECT_EXPR | ARRAY_EXPR => true,
        LAMBDA_EXPR => arg
            .children()
            .find(|child| child.kind() == BLOCK_EXPR)
            .is_some_and(|block| lone_return_value(&block).is_none()),
        _ => false,
    };
    let hugging_call = value.kind() == CALL_EXPR
        && value
            .children()
            .find(|child| child.kind() == ARG_LIST)
            .is_some_and(|list| {
                hugs_arguments(&list) && child_nodes(&list).last().is_some_and(breaks_inside)
            });
    arrow_body_doc(body, hugging_call)
}

/// A record or array literal last, after simple arguments: its opener,
/// for `HugLast`. Simple means names, literals and field reads, with no
/// call, lambda, record or array inside: `send(url, {` reads as one
/// thing, while `assertEqual(readLog().map(…), [` hides the data at the
/// end of a long line, so it keeps one argument per line. (Alone, a
/// literal is `hugs_arguments`'s.)
fn hugs_last_literal(list: &SyntaxNode) -> Option<&'static str> {
    let args = child_nodes(list);
    let simple = |arg: &SyntaxNode| {
        !std::iter::once(arg.clone())
            .chain(arg.descendants())
            .any(|d| matches!(d.kind(), CALL_EXPR | LAMBDA_EXPR | OBJECT_EXPR | ARRAY_EXPR))
    };
    match args.as_slice() {
        [before @ .., last] if !before.is_empty() && before.iter().all(simple) => {
            match last.kind() {
                OBJECT_EXPR => Some("{"),
                ARRAY_EXPR => Some("["),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether an argument list hugs its last argument: one object, array or
/// lambda alone, or a block lambda after plain arguments. The call's line
/// then ends inside that argument, `f({` or `f(a, (x) => {`.
fn hugs_arguments(list: &SyntaxNode) -> bool {
    let args = child_nodes(list);
    let huggable = |arg: &SyntaxNode| matches!(arg.kind(), LAMBDA_EXPR | OBJECT_EXPR | ARRAY_EXPR);
    let block_lambda = |arg: &SyntaxNode| {
        arg.kind() == LAMBDA_EXPR && arg.children().any(|child| child.kind() == BLOCK_EXPR)
    };
    match args.as_slice() {
        [only] => huggable(only),
        [before @ .., last] => block_lambda(last) && !before.iter().any(huggable),
        [] => false,
    }
}

/// The first operand of a chain of operators: `a` in `a + b - c`.
fn leftmost_operand(node: &SyntaxNode) -> Option<SyntaxNode> {
    let mut at = node.children().next()?;
    while at.kind() == BIN_EXPR {
        at = at.children().next()?;
    }
    Some(at)
}

/// Whether an operand ends in a bracket of its own, a call's `)`, an
/// array's `]` or a record's `}`, so that when it breaks its last line
/// is short. A ternary's last bracket is its last branch's.
fn ends_in_closing_bracket(operand: &SyntaxNode) -> bool {
    operand.kind() != TERNARY_EXPR
        && significant_tokens(operand)
            .last()
            .is_some_and(|token| matches!(token.kind(), R_PAREN | R_BRACK | R_CURLY))
}

fn first_token(element: &skate_syntax::SyntaxElement) -> Option<SyntaxToken> {
    match element {
        rowan::NodeOrToken::Token(token) => Some(token.clone()),
        rowan::NodeOrToken::Node(node) => significant_tokens(node).next(),
    }
}

fn is_last_comma(node: &SyntaxNode, comma: &SyntaxToken) -> bool {
    !node
        .children()
        .any(|child| child.text_range().start() > comma.text_range().start())
}

/// The value of a block that is exactly `{ return value; }` with no
/// comments inside.
pub(crate) fn lone_return_value(block: &SyntaxNode) -> Option<SyntaxNode> {
    let has_comments = block
        .descendants_with_tokens()
        .any(|element| element.kind() == COMMENT);
    if has_comments {
        return None;
    }
    let [statement] = child_nodes(block).try_into().ok()?;
    if statement.kind() != EXPR_STMT || statement.children().count() != 1 {
        return None;
    }
    let return_expr = statement.children().next()?;
    if return_expr.kind() != RETURN_EXPR {
        return None;
    }
    let value = return_expr.children().next()?;
    // `return failure(x)` stays a block so it can become `fail x`.
    (failure_argument(&return_expr).is_none()).then_some(value)
}

/// For `return failure(x)` (one positional argument), the `x`.
pub(crate) fn failure_argument(return_expr: &SyntaxNode) -> Option<SyntaxNode> {
    let call = return_expr.children().next()?;
    if call.kind() != CALL_EXPR {
        return None;
    }
    let mut parts = call.children();
    let callee = parts.next()?;
    let args = parts.next()?;
    if callee.kind() != NAME_REF || callee.text() != "failure" || args.kind() != ARG_LIST {
        return None;
    }
    let [argument] = child_nodes(&args).try_into().ok()?;
    (argument.kind() != NAMED_ARG).then_some(argument)
}

/// Whether a token of this kind is a name, or holds one after a sigil
/// (`$Item`, `{$name}`).
pub(crate) fn is_name_token(kind: SyntaxKind) -> bool {
    matches!(kind, IDENT | TYPE_VAR | PLACEHOLDER | HOOK_NAME)
}

/// Rewrites a double-quoted string with single quotes: `"it's"` →
/// `'it\'s'`, `"say \"hi\""` → `'say "hi"'`. Other escapes stay as written.
pub(crate) fn single_quoted(raw: &str) -> String {
    let inner = &raw[1..raw.len().saturating_sub(1)];
    let mut out = String::from("'");
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('"') => out.push('"'),
                Some(next) => {
                    out.push('\\');
                    out.push(next);
                }
                None => out.push('\\'),
            },
            '\'' => out.push_str("\\'"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// Where an entry of a record type's body stands in its member: the
/// member's own entry, or a setter under it.
#[derive(Clone, Copy)]
enum Group {
    Member { multiline: bool },
    Setter,
}

/// Each entry of a record type's body, by start: a member and the
/// setter directly under it are one group, written over several lines
/// when either has a block body.
fn member_groups(body: &SyntaxNode) -> HashMap<usize, Group> {
    let entries: Vec<SyntaxNode> = body
        .children()
        .filter(|c| {
            matches!(
                c.kind(),
                RECORD_TYPE_FIELD | RECORD_TYPE_GETTER | RECORD_TYPE_SETTER
            )
        })
        .collect();
    let name = |n: &SyntaxNode| {
        n.children()
            .find(|c| c.kind() == NAME)
            .map(|c| c.text().to_string())
    };
    let mut groups = HashMap::new();
    let mut at = 0;
    while at < entries.len() {
        let member = &entries[at];
        let mut end = at + 1;
        while end < entries.len()
            && entries[end].kind() == RECORD_TYPE_SETTER
            && member.kind() != RECORD_TYPE_SETTER
            && name(&entries[end]) == name(member)
        {
            end += 1;
        }
        let multiline = entries[at..end].iter().any(is_block_member);
        groups.insert(trimmed_range(member).start, Group::Member { multiline });
        for setter in &entries[at + 1..end] {
            groups.insert(trimmed_range(setter).start, Group::Setter);
        }
        at = end;
    }
    groups
}

/// `getter size: integer = (self) => { … }`: a getter or setter whose
/// body is a block, which always spans several lines.
fn is_block_member(node: &SyntaxNode) -> bool {
    matches!(node.kind(), RECORD_TYPE_GETTER | RECORD_TYPE_SETTER)
        && node
            .children()
            .find(|c| c.kind() == LAMBDA_EXPR)
            .and_then(|lambda| lambda.children().last())
            .is_some_and(|body| body.kind() == BLOCK_EXPR)
}
