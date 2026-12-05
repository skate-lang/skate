; SQL, HTML, XML, and regular expressions inside `sql`…`, `html`…`,
; `xml`…`, and `regex`…` templates. The injected text is the template
; content with interpolations and placeholders left out
; (child nodes are excluded by default), so interpolations stay
; highlighted as Skate. (Zed needs a different shape; see
; queries/zed/injections.scm.)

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

((template_literal
   label: (identifier) @_label
   (template_content) @injection.content)
 (#eq? @_label "xml")
 (#set! injection.language "xml"))

((template_literal
   label: (identifier) @_label
   (template_content) @injection.content)
 (#eq? @_label "regex")
 (#set! injection.language "regex"))
