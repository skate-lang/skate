// The products page: query every row, map each to a Product and render
// them as an HTML table. Nothing is cached between requests; each worker
// keeps its database connection open, as a long-running server would.
//
// Node runs this file directly (type stripping), so it only uses
// erasable TypeScript syntax.

import cluster from "node:cluster";
import http from "node:http";
import { DatabaseSync } from "node:sqlite";

interface Product {
  id: number;
  name: string;
  category: string;
  description: string;
  price: number;
  addedOn: string;
}

const port = Number(process.env.PORT ?? 8080);
const workers = Number(process.env.WORKERS ?? 4);
const dbPath = process.env.BENCH_DB;
if (!dbPath) {
  throw new Error("BENCH_DB must name the database file");
}

const ESCAPES: Record<string, string> = {
  "&": "&amp;",
  "<": "&lt;",
  ">": "&gt;",
  '"': "&quot;",
  "'": "&#39;",
};

function e(value: string | number): string {
  return String(value).replace(/[&<>"']/g, (c) => ESCAPES[c]);
}

function loadProducts(db: DatabaseSync): Product[] {
  const rows = db
    .prepare(
      "SELECT id, name, category, description, price, added_on FROM products ORDER BY id",
    )
    .all();
  return rows.map((row) => ({
    id: Number(row.id),
    name: String(row.name),
    category: String(row.category),
    description: String(row.description),
    price: Number(row.price),
    addedOn: String(row.added_on),
  }));
}

function renderPage(products: Product[]): string {
  const rows = products
    .map(
      (p) =>
        `<tr><td>${e(p.id)}</td><td>${e(p.name)}</td><td>${e(p.category)}</td>` +
        `<td>${e(p.description)}</td><td>${e(p.price.toFixed(2))}</td><td>${e(p.addedOn)}</td></tr>`,
    )
    .join("\n");
  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Products</title>
</head>
<body>
<h1>Products</h1>
<table>
<thead>
<tr><th>ID</th><th>Name</th><th>Category</th><th>Description</th><th>Price</th><th>Added</th></tr>
</thead>
<tbody>
${rows}
</tbody>
</table>
<p>${products.length} products</p>
</body>
</html>
`;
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
  const db = new DatabaseSync(dbPath, { readOnly: true });
  http
    .createServer((_req, res) => {
      const body = renderPage(loadProducts(db));
      res.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
      res.end(body);
    })
    .listen(port, "127.0.0.1");
}
