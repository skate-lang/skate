; SQL, HTML, XML, and regular expressions inside `sql`…`, `html`…`,
; `xml`…`, and `regex`…` templates, for Zed.
;
; Zed injects a content node's whole range, children included, so this
; captures each text fragment separately and groups the fragments of one
; template with `@injection.host`: the embedded language sees the template
; text without its interpolations, and interpolations stay highlighted as
; Skate.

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

((template_literal
   label: (identifier) @_label
   (template_content
     (template_fragment) @injection.content)) @injection.host
 (#eq? @_label "xml")
 (#set! injection.language "xml"))

((template_literal
   label: (identifier) @_label
   (template_content
     (template_fragment) @injection.content)) @injection.host
 (#eq? @_label "regex")
 (#set! injection.language "regex"))
