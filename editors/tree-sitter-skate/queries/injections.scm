; SQL and HTML inside `sql`…` and `html`…` templates. The injected text is
; the template content with holes and placeholders left out (child nodes
; are excluded by default), so holes stay highlighted as Skate.
; (Zed needs a different shape; see queries/zed/injections.scm.)

((template_literal
   start: (template_start) @_start
   (template_content) @injection.content)
 (#match? @_start "^sql`")
 (#set! injection.language "sql"))

((template_literal
   start: (template_start) @_start
   (template_content) @injection.content)
 (#match? @_start "^html`")
 (#set! injection.language "html"))
