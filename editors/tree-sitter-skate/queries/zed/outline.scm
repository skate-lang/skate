; The outline panel and breadcrumbs: a file's top-level declarations.

(source_file
  (type_declaration
    "export"? @context
    "type" @context
    name: (type_identifier) @name) @item)

(source_file
  (binding_declaration
    "export"? @context
    ["constant" "mutable"] @context
    pattern: [(identifier) (hook_name) (associated_name)] @name) @item)
