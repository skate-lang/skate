// External scanner for Skate template literals.
//
// Template text runs up to the next backtick, `{` (an interpolation or
// placeholder) or backslash (an escape, lexed by the grammar). Scanning
// it here, rather than with a regex in the grammar, stops tree-sitter
// from treating whitespace or `//` inside the text as extras.

#include "tree_sitter/parser.h"

enum TokenType {
    TEMPLATE_CHARS,
};

void *tree_sitter_skate_external_scanner_create(void) { return NULL; }
void tree_sitter_skate_external_scanner_destroy(void *payload) {}
unsigned tree_sitter_skate_external_scanner_serialize(void *payload, char *buffer) { return 0; }
void tree_sitter_skate_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {}

bool tree_sitter_skate_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid_symbols) {
    if (!valid_symbols[TEMPLATE_CHARS]) {
        return false;
    }
    lexer->result_symbol = TEMPLATE_CHARS;
    bool has_content = false;
    for (;;) {
        lexer->mark_end(lexer);
        switch (lexer->lookahead) {
            case '`':
            case '{':
                return has_content;
            case '\\': {
                // Escapes for `, { and \ are separate tokens; any other
                // backslash is ordinary text.
                if (has_content) {
                    return true;
                }
                lexer->advance(lexer, false);
                int32_t next = lexer->lookahead;
                if (next == '`' || next == '{' || next == '\\') {
                    return false;
                }
                has_content = true;
                break;
            }
            case 0:
                if (lexer->eof(lexer)) {
                    return has_content;
                }
                lexer->advance(lexer, false);
                has_content = true;
                break;
            default:
                lexer->advance(lexer, false);
                has_content = true;
                break;
        }
    }
}
