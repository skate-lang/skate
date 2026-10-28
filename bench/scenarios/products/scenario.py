"""The products scenario: render a 100-row SQLite table as an HTML page.

Every app reads the same database, which this file creates
deterministically (no randomness, so every run and every machine gets
the same rows). It also renders the page the apps must produce, which
the runner compares their responses against.

Run it directly to create a database: python3 scenario.py out.sqlite
"""

import datetime
import html
import os
import sqlite3
import sys

# The request every app answers.
PATH = "/"

ROW_COUNT = 100

ADJECTIVES = [
    "Classic", "Compact", "Deluxe", "Folding", "Heavy-duty", "Insulated",
    "Organic", "Portable", "Rustic", "Smart", "Vintage", "Waterproof",
]
NOUNS = [
    "kettle", "lamp", "backpack", "notebook", "chair", "teapot", "blanket",
    "speaker", "bicycle bell", "cutting board", "plant pot",
]
CATEGORIES = [
    "Kitchen", "Home & Garden", "Books", "Kids' toys", "Outdoor",
    "Café & bar", "Electronics", "Office",
]
SENTENCES = [
    "Built to last and easy to clean.",
    "Ships in recycled packaging.",
    "Our customers' favourite for three years running.",
    "Works with most standard fittings.",
    "Available while stocks last.",
    "Rated 4.5/5 by more than 1,200 reviewers.",
    "Hand-finished by a small workshop in Lyon.",
    "Not suitable for children under 3.",
    "Fits in a carry-on bag.",
]
# Values that must be escaped, used in some rows.
AWKWARD_NAMES = [
    "Fish & chips fryer",
    '"Barista" milk jug',
    "O'Reilly's tea towel",
    "<b>Bold</b> coffee mug",
    "<script>alert('boo')</script> poster",
    "Café crème cup & saucer",
    "Size < 10 & > 5 shoe rack",
]
AWKWARD_NOTES = [
    'Use "gentle" cycle only; <30°C.',
    "Tom & Jerry edition — limited <i>run</i>.",
    "Don't microwave. 5 > 4 & 3 < 4.",
]


def rows():
    """Yield the table's rows as (id, name, category, description, price,
    added_on) tuples."""
    start = datetime.date(2024, 1, 1)
    for i in range(1, ROW_COUNT + 1):
        if i % 7 == 0:
            name = AWKWARD_NAMES[(i // 7) % len(AWKWARD_NAMES)]
        else:
            name = f"{ADJECTIVES[i % len(ADJECTIVES)]} {NOUNS[(i * 5) % len(NOUNS)]}"
        category = CATEGORIES[(i * 3) % len(CATEGORIES)]
        # Between one and nine sentences, so cell lengths vary.
        count = 1 + (i * 37) % 9
        parts = [SENTENCES[(i + k) % len(SENTENCES)] for k in range(count)]
        if i % 11 == 0:
            parts.insert(0, AWKWARD_NOTES[(i // 11) % len(AWKWARD_NOTES)])
        description = " ".join(parts)
        # Whole cents, so every language formats them the same way.
        price = ((i * 7919) % 50000 + 99) / 100
        added_on = (start + datetime.timedelta(days=(i * 53) % 700)).isoformat()
        yield (i, name, category, description, price, added_on)


def create_database(path):
    """Create the database at path, replacing any existing file."""
    tmp = f"{path}.tmp"
    conn = sqlite3.connect(tmp)
    try:
        conn.execute("DROP TABLE IF EXISTS products")
        conn.execute(
            """
            CREATE TABLE products (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                category TEXT NOT NULL,
                description TEXT NOT NULL,
                price REAL NOT NULL,
                added_on TEXT NOT NULL
            )
            """
        )
        conn.executemany("INSERT INTO products VALUES (?, ?, ?, ?, ?, ?)", rows())
        conn.commit()
    finally:
        conn.close()
    # Replace atomically, so a reader never sees a half-written file.
    os.replace(tmp, path)


def expected_page(path):
    """Return the page every app must serve, built from the database."""
    conn = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    try:
        db_rows = conn.execute(
            "SELECT id, name, category, description, price, added_on"
            " FROM products ORDER BY id"
        ).fetchall()
    finally:
        conn.close()
    e = html.escape
    body = "".join(
        f"<tr><td>{id_}</td><td>{e(name)}</td><td>{e(category)}</td>"
        f"<td>{e(description)}</td><td>{price:.2f}</td><td>{e(added_on)}</td></tr>"
        for id_, name, category, description, price, added_on in db_rows
    )
    return (
        '<!DOCTYPE html><html lang="en"><head><meta charset="utf-8">'
        "<title>Products</title></head><body><h1>Products</h1>"
        "<table><thead><tr><th>ID</th><th>Name</th><th>Category</th>"
        "<th>Description</th><th>Price</th><th>Added</th></tr></thead>"
        f"<tbody>{body}</tbody></table><p>{len(db_rows)} products</p>"
        "</body></html>"
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: python3 scenario.py <database file>")
    create_database(sys.argv[1])
