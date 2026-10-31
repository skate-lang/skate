; Highlighting for Skate. Capture names follow the common tree-sitter
; conventions shared by Zed, Neovim and Helix.
;
; Where two patterns capture the same node the later one wins, so this
; file reads from general to specific: the catch-alls come first and
; everything below narrows them. Putting a catch-all last instead would
; silently undo every pattern above it.

; The catch-alls. Without the first, a mention of a name that is neither
; a declaration, a parameter nor a call -- which is most mentions -- has
; nothing to colour it and renders as plain text.
(identifier) @variable
(property_identifier) @property
(hook_name) @function.special

(comment) @comment

; Literals
(string) @string
(escape_sequence) @string.escape
(number) @number
[(true) (false)] @boolean
(null) @constant.builtin

; Templates: the label and backticks, text, and holes
(template_start) @string.special
(template_literal label: (identifier) @string.special)
(template_literal "`" @string.special)
(template_fragment) @string
(template_placeholder) @string.special.symbol
(template_hole ["{" "}"] @punctuation.special)

; Types
(type_identifier) @type
(type_variable) @type
((type_identifier) @type.builtin
  (#any-of? @type.builtin
    "string" "integer" "float" "decimal" "boolean" "void" "never"
    "s8" "s16" "s32" "s64" "u8" "u16" "u32" "u64" "f32" "f64"
    "Result" "Map" "Set" "Iterator" "Text" "Data" "Self"))

; Declarations and names, narrowing the catch-alls above.
;
; A `property_identifier` and an `import_path` are both built from plain
; identifiers, so the catch-all above would colour their insides as
; variables and win on the inner node. These put them back.
;
; A `property_identifier` wraps an `identifier` in some positions and is
; a leaf in others, which is why the patterns below that narrow one are
; written twice, once for each shape. One grammar for both would let
; them be written once.
(property_identifier (identifier) @property)
(import_path (identifier) @module)
(binding_declaration pattern: (identifier) @variable)
(binding_declaration pattern: (identifier) @function value: (lambda_expression))
(parameter (identifier) @variable.parameter)
(field_declaration name: (property_identifier) @property)
(associated_name (property_identifier) @function)
(associated_name (property_identifier (identifier) @function))
(import_path namespace: (hook_name) @module)

; Calls
(call_expression function: (identifier) @function.call)
(call_expression
  function: (member_expression property: (property_identifier) @function.method.call))
(call_expression
  function: (member_expression property: (property_identifier (identifier) @function.method.call)))
((identifier) @function.builtin
  (#any-of? @function.builtin "panic" "ok" "failure"))

; Keywords
[
  "import" "export" "type" "constant" "mutable" "property" "extends" "as"
  "if" "else" "for" "in" "while" "match" "is" "try"
  "return" "fail"
] @keyword
(break_expression) @keyword
(continue_expression) @keyword
(else_pattern) @keyword

; Operators and punctuation
[
  "=" "==" "!=" "<" "<=" ">" ">=" "+" "-" "*" "/" "%"
  "+=" "-=" "*=" "/=" "%=" "&&" "||" "??" "!" "|" "=>" "?" "..."
] @operator
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["," ";" "." "?." ":"] @punctuation.delimiter
