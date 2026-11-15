# Skate: routes scenario

`src/index.sk8` builds a `Routes` table of 20 routes at load. Seven
sections of 100 items each get a listing route and a detail route
(`/books`, `/books/:id`), whose handlers are closures holding the
section's items; five pages of text (`/`, `/about`, `/terms`,
`/privacy`, `/help`) have closures holding their text. The request is
`GET /status`, whose handler holds nothing and answers `ok` as
`text/plain`, so what it costs beyond a small response is the table
it is dispatched through.
