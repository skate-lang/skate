// The stylesheet: one file read once at start and served from memory
// with an ETag of its contents, or 304 to a request that already holds
// it. The tag is the one Skate's `addFile` sends: the first 16 bytes of
// the SHA-256, in hex, quoted.
//
// Node runs this file directly (type stripping), so it only uses
// erasable TypeScript syntax.

import cluster from "node:cluster";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import http from "node:http";
import { join } from "node:path";

const port = Number(process.env.PORT ?? 8080);
const workers = Number(process.env.WORKERS ?? 4);
const filesDir = process.env.BENCH_FILES;
if (!filesDir) {
  throw new Error("BENCH_FILES must name the directory holding assets/site.css");
}

// Whether an If-None-Match list names `tag` (weakly, or `*`).
function namesTag(header: string | undefined, tag: string): boolean {
  if (header === undefined) {
    return false;
  }
  return header
    .split(",")
    .map((part) => part.trim())
    .some((named) => named === "*" || named === tag || named === `W/${tag}`);
}

if (cluster.isPrimary) {
  for (let i = 0; i < workers; i++) {
    cluster.fork();
  }
  cluster.on("exit", (worker, code, signal) => {
    console.error(`worker ${worker.process.pid} exited (${signal ?? code})`);
  });
  // Stop the workers with the primary.
  for (const signal of ["SIGTERM", "SIGINT"] as const) {
    process.on(signal, () => {
      for (const worker of Object.values(cluster.workers ?? {})) {
        worker?.kill();
      }
      process.exit(0);
    });
  }
} else {
  const contents = readFileSync(join(filesDir, "assets", "site.css"));
  const tag = `"${createHash("sha256").update(contents).digest().subarray(0, 16).toString("hex")}"`;
  http
    .createServer((req, res) => {
      if (req.url !== "/site.css" || (req.method !== "GET" && req.method !== "HEAD")) {
        res.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
        res.end("Not Found\n");
        return;
      }
      const headers = {
        ETag: tag,
        "Cache-Control": "no-cache",
        "X-Content-Type-Options": "nosniff",
      };
      if (namesTag(req.headers["if-none-match"], tag)) {
        res.writeHead(304, headers);
        res.end();
        return;
      }
      res.writeHead(200, { ...headers, "Content-Type": "text/css; charset=utf-8" });
      res.end(req.method === "HEAD" ? undefined : contents);
    })
    .listen(port, "127.0.0.1");
}
