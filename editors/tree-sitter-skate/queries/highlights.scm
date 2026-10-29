; Highlighting for Skate. Capture names follow the common tree-sitter
; conventions shared by Zed, Neovim and Helix.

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
    "s8" "s16" "s32" "s64" "s128" "u8" "u16" "u32" "u64" "u128" "f32" "f64"
    "Result" "Map" "Set" "Iterator" "Text" "Data" "Self"))

; Declarations and names
(binding_declaration pattern: (identifier) @function value: (lambda_expression))
(binding_declaration pattern: (identifier) @variable)
(associated_name (property_identifier) @function)
(import_path namespace: (hook_name) @module)
(hook_name) @function.special
(parameter (identifier) @variable.parameter)
(property_identifier) @property
(field_declaration name: (property_identifier) @property)

; Calls
(call_expression function: (identifier) @function.call)
(call_expression
  function: (member_expression property: (property_identifier) @function.method.call))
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
