; Matching brackets, including the braces of template interpolations.

("(" @open ")" @close)
("[" @open "]" @close)
("{" @open "}" @close)
((template_literal (template_start) @open "`" @close)
 (#set! rainbow.exclude))
