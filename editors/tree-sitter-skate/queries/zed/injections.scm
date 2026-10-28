; SQL and HTML inside `sql`…` and `html`…` templates, for Zed.
;
; Zed injects a content node's whole range, children included, so this
; captures each text fragment separately and groups the fragments of one
; template with `@injection.host`: the embedded language sees the template
; text without its holes, and holes stay highlighted as Skate.

((template_literal
   label: (identifier) @_label
   (template_content
     (template_fragment) @injection.content)) @injection.host
 (#eq? @_label "sql")
 (#set! injection.language "sql"))

((template_literal
   label: (identifier) @_label
   (template_content
     (template_fragment) @injection.content)) @injection.host
 (#eq? @_label "html")
 (#set! injection.language "html"))
