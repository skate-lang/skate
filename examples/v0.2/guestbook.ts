// The guestbook in TypeScript, as an Express app would usually be written:
// Express for routing, better-sqlite3 for the database, zod to check the
// JSON body. For comparison with src/index.sk8; not run or tested.
//
//   npm install express better-sqlite3 zod
//   npm install -D typescript @types/express @types/better-sqlite3
//   npx tsx guestbook.ts

import path from "node:path";
import Database from "better-sqlite3";
import express, { type NextFunction, type Request, type Response } from "express";
import { z } from "zod";

const db = new Database(path.join(import.meta.dirname, "guestbook.sqlite"));
db.exec(`
  CREATE TABLE IF NOT EXISTS entries (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    message TEXT NOT NULL
  )
`);

interface Entry {
  id: number;
  name: string;
  message: string;
}

const listEntries = db.prepare<[], Entry>(
  "SELECT id, name, message FROM entries ORDER BY id DESC",
);
const insertEntry = db.prepare<[string, string], Entry>(
  "INSERT INTO entries (name, message) VALUES (?, ?) RETURNING id, name, message",
);

const NewEntry = z.object({
  name: z.string(),
  message: z.string(),
});

class HttpError extends Error {
  constructor(
    readonly status: number,
    message: string,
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

function page(entries: Entry[]): string {
  const list =
    entries.length === 0
      ? "<p>Nobody has signed yet.</p>"
      : `<ul>${entries
          .map((e) => `<li><strong>${escapeHtml(e.name)}</strong>: ${escapeHtml(e.message)}</li>`)
          .join("")}</ul>`;
  return `<!DOCTYPE html>
<html lang="en">
<head><meta charset="utf-8"><title>Guestbook</title></head>
<body>
    <h1>Guestbook</h1>
    ${list}
</body>
</html>`;
}

const app = express();

// Parses JSON bodies sent as application/json or any +json type; a body
// that isn't valid JSON becomes a SyntaxError with status 400.
app.use(express.json({ type: ["application/json", "application/*+json"] }));

app.get("/", (_req: Request, res: Response) => {
  res.type("html").send(page(listEntries.all()));
});

app.post("/entries", (req: Request, res: Response) => {
  if (!req.is(["application/json", "application/*+json"])) {
    const found = req.get("content-type");
    throw new HttpError(
      415,
      found
        ? `the request's body should be \`application/json\`, but its content type is \`${found}\``
        : "the request's body should be `application/json`, but it has no content type",
    );
  }
  // A body of the wrong shape throws a ZodError: a 500, as in the Skate
  // version.
  const entry = NewEntry.parse(req.body);
  for (const field of ["name", "message"] as const) {
    if (entry[field].trim() === "") {
      throw new HttpError(422, `\`${field}\` can't be empty`);
    }
  }
  const signed = insertEntry.get(entry.name.trim(), entry.message);
  res.status(201).json(signed);
});

app.all("/entries", (_req: Request, res: Response) => {
  res.sendStatus(405);
});

app.use((_req: Request, res: Response) => {
  res.status(404).end();
});

// Client mistakes get their status and message; anything else is a bare
// 500, so no details leak.
app.use((err: unknown, _req: Request, res: Response, _next: NextFunction) => {
  if (err instanceof HttpError) {
    res.status(err.status).type("text/plain").send(err.message);
  } else if (err instanceof SyntaxError && "status" in err && err.status === 400) {
    res.status(400).type("text/plain").send(`invalid JSON: ${err.message}`);
  } else {
    console.error(err);
    res.status(500).end();
  }
});

app.listen(8080, "127.0.0.1");
