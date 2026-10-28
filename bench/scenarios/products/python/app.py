"""The products page: query every row, map each to a Product and render
them as an HTML table. Nothing is cached between requests."""

import os
import sqlite3
from dataclasses import dataclass

from flask import Flask, render_template

app = Flask(__name__)
DB_PATH = os.environ["BENCH_DB"]


@dataclass(frozen=True, slots=True)
class Product:
    id: int
    name: str
    category: str
    description: str
    price: float
    added_on: str


def load_products():
    conn = sqlite3.connect(f"file:{DB_PATH}?mode=ro", uri=True)
    try:
        rows = conn.execute(
            "SELECT id, name, category, description, price, added_on"
            " FROM products ORDER BY id"
        ).fetchall()
    finally:
        conn.close()
    return [Product(*row) for row in rows]


@app.get("/")
def products():
    return render_template("products.html", products=load_products())
