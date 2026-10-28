; Text objects for Vim mode.

(lambda_expression
  body: (_) @function.inside) @function.around

(type_declaration
  value: (_) @class.inside) @class.around

(comment)+ @comment.around
