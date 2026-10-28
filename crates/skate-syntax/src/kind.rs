//! The kinds of tokens (and, later, syntax nodes) in a Skate syntax tree.
//!
//! Token kinds are listed by hand for now; node kinds join them when the
//! parser arrives.

macro_rules! syntax_kinds {
    (
        punctuation { $($punct:ident => $punct_text:literal,)* }
        keywords { $($kw:ident => $kw_text:literal,)* }
        reserved { $($res:ident => $res_text:literal,)* }
        other { $($(#[doc = $doc:literal])* $other:ident,)* }
    ) => {
        /// The kind of a token or node.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u16)]
        #[allow(non_camel_case_types)]
        pub enum SyntaxKind {
            $($punct,)*
            $($kw,)*
            $($res,)*
            $($(#[doc = $doc])* $other,)*
        }

        impl SyntaxKind {
            /// The fixed text of a punctuation, keyword or reserved-word
            /// token, if this kind has one.
            pub fn fixed_text(self) -> Option<&'static str> {
                match self {
                    $(SyntaxKind::$punct => Some($punct_text),)*
                    $(SyntaxKind::$kw => Some($kw_text),)*
                    $(SyntaxKind::$res => Some($res_text),)*
                    _ => None,
                }
            }

            /// A language keyword (`constant`, `match`, …).
            pub fn is_keyword(self) -> bool {
                matches!(self, $(SyntaxKind::$kw)|*)
            }

            /// A reserved word: not usable as a name, but kept so the
            /// compiler can explain the Skate equivalent (`class`, `new`, …).
            pub fn is_reserved(self) -> bool {
                matches!(self, $(SyntaxKind::$res)|*)
            }

            /// The keyword or reserved-word kind for `text`, if it is one.
            pub fn from_word(text: &str) -> Option<SyntaxKind> {
                match text {
                    $($kw_text => Some(SyntaxKind::$kw),)*
                    $($res_text => Some(SyntaxKind::$res),)*
                    _ => None,
                }
            }

            /// Every punctuation kind with its text, longest text first, so
            /// a lexer can take the longest match.
            pub(crate) const PUNCTUATION: &'static [(&'static str, SyntaxKind)] = &{
                let mut table = [$(($punct_text, SyntaxKind::$punct),)*];
                // Sort by descending length (insertion sort; const fn).
                let mut i = 1;
                while i < table.len() {
                    let mut j = i;
                    while j > 0 && table[j - 1].0.len() < table[j].0.len() {
                        let swap = table[j - 1];
                        table[j - 1] = table[j];
                        table[j] = swap;
                        j -= 1;
                    }
                    i += 1;
                }
                table
            };
        }
    };
}

syntax_kinds! {
    punctuation {
        L_PAREN => "(",
        R_PAREN => ")",
        L_BRACK => "[",
        R_BRACK => "]",
        L_CURLY => "{",
        R_CURLY => "}",
        COMMA => ",",
        SEMICOLON => ";",
        COLON => ":",
        DOT => ".",
        QUESTION_DOT => "?.",
        QUESTION => "?",
        QUESTION2 => "??",
        FAT_ARROW => "=>",
        DOT3 => "...",
        EQ => "=",
        EQ2 => "==",
        NEQ => "!=",
        LT => "<",
        LTEQ => "<=",
        GT => ">",
        GTEQ => ">=",
        PLUS => "+",
        MINUS => "-",
        STAR => "*",
        SLASH => "/",
        PERCENT => "%",
        PLUSEQ => "+=",
        MINUSEQ => "-=",
        STAREQ => "*=",
        SLASHEQ => "/=",
        PERCENTEQ => "%=",
        AMP2 => "&&",
        PIPE2 => "||",
        PIPE => "|",
        // Not Skate syntax, but lexed so the parser can explain the
        // alternative (`== false`).
        BANG => "!",
    }
    keywords {
        AS_KW => "as",
        BREAK_KW => "break",
        CONSTANT_KW => "constant",
        CONTINUE_KW => "continue",
        ELSE_KW => "else",
        EXPORT_KW => "export",
        EXTENDS_KW => "extends",
        FAIL_KW => "fail",
        FALSE_KW => "false",
        FOR_KW => "for",
        IF_KW => "if",
        IMPORT_KW => "import",
        IN_KW => "in",
        IS_KW => "is",
        MATCH_KW => "match",
        MUTABLE_KW => "mutable",
        NULL_KW => "null",
        RETURN_KW => "return",
        TRUE_KW => "true",
        TRY_KW => "try",
        TYPE_KW => "type",
        WHILE_KW => "while",
    }
    reserved {
        ASYNC_KW => "async",
        AWAIT_KW => "await",
        CLASS_KW => "class",
        DISCARD_KW => "discard",
        ELIF_KW => "elif",
        ELSEIF_KW => "elseif",
        FINAL_KW => "final",
        NEW_KW => "new",
        PRIVATE_KW => "private",
        PROTECTED_KW => "protected",
        PUBLIC_KW => "public",
        TYPEOF_KW => "typeof",
        WHERE_KW => "where",
    }
    other {
        /// A name: `user`, `Circle`, `panic`, `self`.
        IDENT,
        /// A type variable: `$Item`.
        TYPE_VAR,
        /// A hook name: `@add`.
        HOOK_NAME,
        /// A whole number: `42`, `1_000`, `0x1f`.
        INT_NUMBER,
        /// A number with a fractional part: `3.14`.
        FRACTION_NUMBER,
        /// A plain string: `'text'` or `"text"`, escapes kept raw.
        STRING,
        /// Spaces, tabs and line breaks.
        WHITESPACE,
        /// A `//` comment, up to (not including) the line break.
        COMMENT,
        /// The start of a template literal: an optional label and the
        /// backtick (`` sql` ``, `` ` ``).
        TEMPLATE_START,
        /// Literal text inside a template; escapes kept raw.
        TEMPLATE_TEXT,
        /// The `{` opening a hole in a template.
        HOLE_START,
        /// The `}` closing a hole in a template.
        HOLE_END,
        /// A deferred placeholder: `{$name}`.
        PLACEHOLDER,
        /// The closing backtick of a template literal.
        TEMPLATE_END,
        /// Text the lexer couldn't make sense of; always comes with an
        /// error.
        ERROR,
    }
}

impl SyntaxKind {
    /// Whitespace and comments: kept in the tree, skipped by the parser.
    pub fn is_trivia(self) -> bool {
        matches!(self, SyntaxKind::WHITESPACE | SyntaxKind::COMMENT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn punctuation_is_longest_first() {
        let lengths: Vec<usize> = SyntaxKind::PUNCTUATION
            .iter()
            .map(|(text, _)| text.len())
            .collect();
        assert!(lengths.windows(2).all(|pair| pair[0] >= pair[1]));
    }

    #[test]
    fn words() {
        assert_eq!(SyntaxKind::from_word("match"), Some(SyntaxKind::MATCH_KW));
        assert_eq!(SyntaxKind::from_word("class"), Some(SyntaxKind::CLASS_KW));
        assert_eq!(SyntaxKind::from_word("user"), None);
        assert!(SyntaxKind::MATCH_KW.is_keyword() && !SyntaxKind::MATCH_KW.is_reserved());
        assert!(SyntaxKind::CLASS_KW.is_reserved());
        assert_eq!(SyntaxKind::FAT_ARROW.fixed_text(), Some("=>"));
    }
}
