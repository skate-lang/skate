# Skate: routes scenario

`src/index.sk8` builds a `Routes` table of 20 routes at load. Seven
sections of 100 items each get a listing route and a detail route
(`/books`, `/books/:id`), whose handlers are closures that hold the
section's items. Five pages of text (`/`, `/about`, `/terms`,
`/privacy`, and `/help`) have closures that hold their text. The request
is `GET /status`, whose handler holds nothing and answers `ok` as
`text/plain`. So the scenario measures the cost of a small response and
of the route table.
