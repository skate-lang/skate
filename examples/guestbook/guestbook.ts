// The guestbook in TypeScript, as an Express app would usually be written:
// Express for routing, Node's own node:sqlite for the database, zod to
// check the body, express-session for the signer's name. For comparison
// with src/index.sk8.
//
// express-session keeps sessions in memory unless it's given a store
// from another package; its own warns that it isn't for production.
//
//   npm install express express-session zod
//   npm install -D typescript tsx @types/express @types/express-session
//   SECRET=... npx tsx guestbook.ts

import { STATUS_CODES } from "node:http";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import express, { type NextFunction, type Request, type Response } from "express";
import session from "express-session";
import { z } from "zod";

const db = new DatabaseSync(path.join(import.meta.dirname, "guestbook.sqlite"));
db.exec(`
  CREATE TABLE IF NOT EXISTS entries (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    body TEXT NOT NULL
  )
`);

interface Entry {
  id: number;
  title: string;
  body: string;
}

const listEntries = db.prepare("SELECT id, title, body FROM entries ORDER BY id DESC");
const findEntry = db.prepare("SELECT id, title, body FROM entries WHERE id = ?");
const insertEntry = db.prepare(
  "INSERT INTO entries (title, body) VALUES (?, ?) RETURNING id, title, body",
);

// The shape and the rules of a new entry; zod reports every issue at once.
const NewEntry = z.object({
  title: z.string().refine((title) => title.trim() !== "", "can't be empty"),
  body: z.string().refine((body) => body.trim() !== "", "can't be empty"),
  name: z.string().optional(),
});

// What a session holds, declared by merging into the library's type.
declare module "express-session" {
  interface SessionData {
    name: string;
  }
}

// A client's mistake: a status, and the issues as [pointer, detail].
class HttpError extends Error {
  constructor(
    readonly status: number,
    message: string,
    readonly issues: [string, string][] = [],
  ) {
    super(message);
  }
}

function escapeHtml(text: string): string {
  return text
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

function layout(title: string, content: string): string {
  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${escapeHtml(title)}</title>
<link rel="icon" href="/favicon.svg">
<link rel="stylesheet" href="/bootstrap.min.css">
</head>
<body>
<main class="container py-4">
    <h1 class="mb-4">${escapeHtml(title)}</h1>
    ${content}
</main>
</body>
</html>`;
}

function homePage(entries: Entry[], visitor: string | undefined): string {
  const list =
    entries.length === 0
      ? "<p>Nobody has signed yet.</p>"
      : `<ul class="list-group">${entries
          .map((e) => `<li class="list-group-item"><a href="/entries/${e.id}">${escapeHtml(e.title)}</a></li>`)
          .join("")}</ul>`;
  return layout(
    "Guestbook",
    `${visitor === undefined ? "" : `<p class="lead">Welcome back, ${escapeHtml(visitor)}!</p>`}
    <form method="post" action="/entries" class="vstack gap-3 mb-4">
        <label class="form-label">Your name <input class="form-control" name="name" value="${escapeHtml(visitor ?? "")}"></label>
        <label class="form-label">Title <input class="form-control" name="title" required></label>
        <label class="form-label">Message <textarea class="form-control" name="body" required></textarea></label>
        <button class="btn btn-primary align-self-start" type="submit">Sign</button>
    </form>
    ${list}`,
  );
}

function entryPage(entry: Entry): string {
  return layout(entry.title, `<p>${escapeHtml(entry.body)}</p>
    <a class="btn btn-outline-secondary" href="/">Back to the guestbook</a>`);
}

const app = express();

// Every response says not to guess its type from its contents.
app.use((_req: Request, res: Response, next: NextFunction) => {
  res.set("X-Content-Type-Options", "nosniff");
  next();
});

// Parses JSON and urlencoded bodies; JSON that isn't valid becomes a
// SyntaxError with status 400.
app.use(express.json(), express.urlencoded({ extended: false }));

// `secure: false` for plain HTTP on localhost; behind HTTPS, set it.
// `saveUninitialized: false` starts a session only once one is written.
app.use(
  session({
    secret: process.env.SECRET!,
    resave: false,
    saveUninitialized: false,
    cookie: { httpOnly: true, sameSite: "lax", secure: false, maxAge: 14 * 24 * 60 * 60 * 1000 },
  }),
);

app.get("/", (req: Request, res: Response) => {
  res.type("html").send(homePage(listEntries.all() as unknown as Entry[], req.session.name));
});

// Bootstrap's stylesheet and the icon. `sendFile` sends each with an
// ETag and answers 304 to a browser that already has it; `no-cache`
// makes the browser ask each time, rather than Express's `max-age=0`.
const sendAsset = (file: string) => (_req: Request, res: Response) => {
  res.sendFile(path.join(import.meta.dirname, "assets", file), {
    cacheControl: false,
    headers: { "Cache-Control": "no-cache" },
  });
};
app.get("/bootstrap.min.css", sendAsset("bootstrap/bootstrap.min.css"));
app.get("/favicon.svg", sendAsset("favicon.svg"));

// Express 5's patterns have no constraints, so the id is checked here.
// `Request<{ id: string }>` names the route's one parameter: a bare
// `Request` types every parameter as a string or a list of them.
app.get("/entries/:id", (req: Request<{ id: string }>, res: Response, next: NextFunction) => {
  if (!/^(0|[1-9][0-9]*)$/.test(req.params.id)) return next();
  const entry = findEntry.get(Number(req.params.id)) as Entry | undefined;
  if (entry === undefined) throw new HttpError(404, `no entry ${req.params.id}`);
  res.type("html").send(entryPage(entry));
});

app.post("/entries", (req: Request, res: Response) => {
  const fromForm = req.is("application/x-www-form-urlencoded") !== false;
  if (!fromForm && !req.is("application/json")) {
    const found = req.get("content-type");
    throw new HttpError(415, `the request's body should be a form or JSON, but its content type is \`${found}\``);
  }
  const parsed = NewEntry.safeParse(req.body ?? {});
  if (!parsed.success) {
    const issues = parsed.error.issues.map(
      (issue) => [`/${issue.path.join("/")}`, issue.message] as [string, string],
    );
    throw new HttpError(422, issues.map(([pointer, detail]) => `\`${pointer}\` ${detail}`).join("; "), issues);
  }
  const signed = insertEntry.get(parsed.data.title.trim(), parsed.data.body);
  const name = parsed.data.name?.trim();
  if (name) req.session.name = name;
  if (fromForm) return res.redirect(303, "/");
  res.status(201).json(signed);
});

app.all("/entries", (_req: Request, res: Response, next: NextFunction) => {
  res.set("Allow", "POST");
  next(new HttpError(405, "this page answers POST"));
});

app.use((req: Request, _res: Response, next: NextFunction) => {
  next(new HttpError(404, `no page at ${req.path}`));
});

// A client's mistake gets its status: RFC 9457 problem details for a
// JSON client, plain text for anyone else. Anything else is a bare 500,
// so no details leak.
app.use((err: unknown, req: Request, res: Response, _next: NextFunction) => {
  if (err instanceof SyntaxError && "status" in err && err.status === 400) {
    err = new HttpError(400, `invalid JSON: ${err.message}`);
  }
  if (!(err instanceof HttpError)) {
    console.error(err);
    return res.status(500).end();
  }
  if (!req.is("application/json")) {
    return res.status(err.status).type("text/plain").send(err.message);
  }
  res.status(err.status).type("application/problem+json").json({
    title: STATUS_CODES[err.status],
    status: err.status,
    detail: err.message,
    ...(err.issues.length > 0 && {
      errors: err.issues.map(([pointer, detail]) => ({ pointer, detail })),
    }),
  });
});

app.listen(8080, "127.0.0.1");
