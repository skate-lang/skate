//! The kinds of tokens and syntax nodes in a Skate syntax tree.
//!
//! The list itself is generated (`generated/kinds.rs`) from the token table
//! in `tests/sourcegen.rs` and the node names in `skate.ungram`.

macro_rules! syntax_kinds {
    (
        punctuation { $($punct:ident => $punct_text:literal,)* }
        keywords { $($kw:ident => $kw_text:literal,)* }
        reserved { $($res:ident => $res_text:literal,)* }
        tokens { $($(#[doc = $doc:literal])* $token:ident,)* }
        nodes { $($node:ident,)* }
    ) => {
        /// The kind of a token or node.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u16)]
        #[allow(non_camel_case_types)]
        pub enum SyntaxKind {
            $($punct,)*
            $($kw,)*
            $($res,)*
            $($(#[doc = $doc])* $token,)*
            $($node,)*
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

            /// The kind for a raw value produced by `kind as u16`.
            pub fn from_raw(raw: u16) -> SyntaxKind {
                const ALL: &[SyntaxKind] = &[
                    $(SyntaxKind::$punct,)* $(SyntaxKind::$kw,)* $(SyntaxKind::$res,)*
                    $(SyntaxKind::$token,)* $(SyntaxKind::$node,)*
                ];
                ALL[raw as usize]
            }

            /// A syntax node rather than a token.
            pub fn is_node(self) -> bool {
                false $(|| matches!(self, SyntaxKind::$node))*
            }

            /// Every node kind the grammar can produce. A test asserts
            /// that the corpus reaches all of them, so a form added to
            /// the grammar and never tested shows up as a gap.
            pub const NODES: &'static [SyntaxKind] = &[$(SyntaxKind::$node,)*];

            /// Every keyword, so a word added to the language and never
            /// used in the corpus shows up the same way.
            pub const KEYWORDS: &'static [SyntaxKind] = &[$(SyntaxKind::$kw,)*];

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

include!("generated/kinds.rs");

impl SyntaxKind {
    /// Whitespace and comments: kept in the tree, skipped by the parser.
    pub fn is_trivia(self) -> bool {
        matches!(self, SyntaxKind::WHITESPACE | SyntaxKind::COMMENT)
    }

    /// A type expression: `User`, `string[]`, `A | B`, `{ id: integer }`.
    pub fn is_type(self) -> bool {
        use SyntaxKind::*;
        matches!(
            self,
            PATH_TYPE
                | APPLIED_TYPE
                | RECORD_TYPE
                | ARRAY_TYPE
                | UNION_TYPE
                | FUNCTION_TYPE
                | LITERAL_TYPE
                | PAREN_TYPE
                | TYPE_VAR_TYPE
                | META_TYPE
        )
    }

    /// The patterns a binding declaration, parameter or `for` loop can
    /// declare with. `Type.name` (`ASSOC_PAT`) is only valid at the top
    /// level of a file; later checks report it elsewhere.
    pub fn is_declaration_pattern(self) -> bool {
        use SyntaxKind::*;
        matches!(
            self,
            IDENT_PAT | ASSOC_PAT | RECORD_PAT | ARRAY_PAT | REST_PAT
        )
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
