; SQL and HTML inside `sql`…` and `html`…` templates. The injected text is
; the template content with holes and placeholders left out (child nodes
; are excluded by default), so holes stay highlighted as Skate.
; (Zed needs a different shape; see queries/zed/injections.scm.)

((template_literal
   label: (identifier) @_label
   (template_content) @injection.content)
 (#eq? @_label "sql")
 (#set! injection.language "sql"))

((template_literal
   label: (identifier) @_label
   (template_content) @injection.content)
 (#eq? @_label "html")
 (#set! injection.language "html"))
