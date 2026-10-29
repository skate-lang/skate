"""The guestbook in Python, as a Flask app would usually be written: Flask
for routing and Jinja2 templates, the standard library's sqlite3 for the
database. For comparison with src/index.sk8; not run or tested.

    pip install flask
    flask --app guestbook run --port 8080
"""

import sqlite3
from pathlib import Path

from flask import Flask, abort, g, jsonify, render_template_string, request
from werkzeug.exceptions import BadRequest, HTTPException

DATABASE = Path(__file__).parent / "guestbook.sqlite"

PAGE = """<!DOCTYPE html>
<html lang="en">
<head><meta charset="utf-8"><title>Guestbook</title></head>
<body>
    <h1>Guestbook</h1>
    {% if entries %}
    <ul>{% for entry in entries %}<li><strong>{{ entry.name }}</strong>: {{ entry.message }}</li>{% endfor %}</ul>
    {% else %}
    <p>Nobody has signed yet.</p>
    {% endif %}
</body>
</html>"""

app = Flask(__name__)


def get_db():
    if "db" not in g:
        g.db = sqlite3.connect(DATABASE)
        g.db.row_factory = sqlite3.Row
        g.db.execute(
            """CREATE TABLE IF NOT EXISTS entries (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                message TEXT NOT NULL
            )"""
        )
    return g.db


@app.teardown_appcontext
def close_db(_exception):
    db = g.pop("db", None)
    if db is not None:
        db.close()


def plain(message, status):
    return message, status, {"Content-Type": "text/plain; charset=utf-8"}


@app.get("/")
def home():
    entries = get_db().execute(
        "SELECT id, name, message FROM entries ORDER BY id DESC"
    ).fetchall()
    return render_template_string(PAGE, entries=entries)


@app.post("/entries")
def sign():
    if not request.is_json:
        found = request.content_type
        if found:
            return plain(
                f"the request's body should be `application/json`, but its content type is `{found}`",
                415,
            )
        return plain(
            "the request's body should be `application/json`, but it has no content type",
            415,
        )
    try:
        body = request.get_json()
    except BadRequest as error:
        return plain(f"invalid JSON: {error.description}", 400)

    # A missing field raises KeyError: a 500, as in the Skate version.
    name, message = body["name"], body["message"]
    if not isinstance(name, str) or not isinstance(message, str):
        abort(500)
    for field, value in (("name", name), ("message", message)):
        if not value.strip():
            return plain(f"`{field}` can't be empty", 422)

    db = get_db()
    signed = db.execute(
        "INSERT INTO entries (name, message) VALUES (?, ?) RETURNING id, name, message",
        (name.strip(), message),
    ).fetchone()
    db.commit()
    return jsonify(dict(signed)), 201


# Flask answers GET /entries with 405 and unknown paths with 404 itself;
# these make their bodies empty, as in the Skate version.
@app.errorhandler(HTTPException)
def http_error(error):
    return "", error.code


@app.errorhandler(Exception)
def server_error(error):
    app.logger.exception(error)
    return "", 500
