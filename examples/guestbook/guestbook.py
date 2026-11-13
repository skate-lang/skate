"""The guestbook in Python, as a Flask app would usually be written: Flask
for routing and Jinja2 templates, the standard library's sqlite3 for the
database. For comparison with src/index.sk8.

A signer's name is kept in Flask's own `session`, as a Flask app usually
keeps one: unlike Skate's, it lives in the cookie itself, signed with
`SECRET_KEY` but readable by the visitor, and it can't be ended from the
server.

    pip install flask
    SECRET_KEY=... flask --app guestbook run --port 8080
"""

import os
import sqlite3
from pathlib import Path

from flask import Flask, abort, g, jsonify, redirect, render_template_string, request, send_from_directory, session, url_for
from werkzeug.exceptions import HTTPException, MethodNotAllowed
from werkzeug.http import HTTP_STATUS_CODES

DATABASE = Path(__file__).parent / "guestbook.sqlite"

LAYOUT = """<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{{ title }}</title>
<link rel="icon" href="/favicon.svg">
<link rel="stylesheet" href="/bootstrap.min.css">
</head>
<body>
<main class="container py-4">
    <h1 class="mb-4">{{ title }}</h1>
    {{ content | safe }}
</main>
</body>
</html>"""

HOME = """{% if visitor %}<p class="lead">Welcome back, {{ visitor }}!</p>{% endif %}
    <form method="post" action="/entries" class="vstack gap-3 mb-4">
        <label class="form-label">Your name <input class="form-control" name="name" value="{{ visitor or '' }}"></label>
        <label class="form-label">Title <input class="form-control" name="title" required></label>
        <label class="form-label">Message <textarea class="form-control" name="body" required></textarea></label>
        <button class="btn btn-primary align-self-start" type="submit">Sign</button>
    </form>
    {% if entries %}
    <ul class="list-group">{% for entry in entries %}<li class="list-group-item"><a href="{{ url_for('entry', entry_id=entry.id) }}">{{ entry.title }}</a></li>{% endfor %}</ul>
    {% else %}
    <p>Nobody has signed yet.</p>
    {% endif %}"""

ENTRY = """<p>{{ entry.body }}</p>
    <a class="btn btn-outline-secondary" href="/">Back to the guestbook</a>"""

app = Flask(__name__)
# Signs the session cookie. Flask's cookie is sent over plain HTTP too
# unless SESSION_COOKIE_SECURE is set, as it should be behind HTTPS.
app.secret_key = os.environ["SECRET_KEY"]


def get_db():
    if "db" not in g:
        g.db = sqlite3.connect(DATABASE)
        g.db.row_factory = sqlite3.Row
        g.db.execute(
            """CREATE TABLE IF NOT EXISTS entries (
                id INTEGER PRIMARY KEY,
                title TEXT NOT NULL,
                body TEXT NOT NULL
            )"""
        )
    return g.db


@app.teardown_appcontext
def close_db(_exception):
    db = g.pop("db", None)
    if db is not None:
        db.close()


def render(title, content, **values):
    return render_template_string(LAYOUT, title=title, content=render_template_string(content, **values))


class Refused(Exception):
    """A client's mistake: a status, and the issues as (pointer, detail)."""

    def __init__(self, status, detail, issues=()):
        super().__init__(detail)
        self.status, self.detail, self.issues = status, detail, list(issues)


def read_entry():
    """The body, read as a form or as JSON, with every issue at once."""
    if request.mimetype == "application/x-www-form-urlencoded":
        data = request.form
    elif request.is_json:
        data = request.get_json(silent=True)
        if not isinstance(data, dict):
            raise Refused(400, "invalid JSON: the body should be an object")
    else:
        raise Refused(415, f"the request's body should be a form or JSON, but its content type is `{request.mimetype}`")
    issues = [(f"/{field}", "should be `string`, but it's missing")
              for field in ("title", "body") if not isinstance(data.get(field), str)]
    if not issues:
        issues = [(f"/{field}", "can't be empty") for field in ("title", "body") if not data[field].strip()]
    if issues:
        raise Refused(422, "; ".join(f"`{pointer}` {detail}" for pointer, detail in issues), issues)
    name = data.get("name")
    return data["title"], data["body"], name if isinstance(name, str) else None


@app.get("/")
def home():
    entries = get_db().execute("SELECT id, title, body FROM entries ORDER BY id DESC").fetchall()
    app.logger.debug("entries read: %d", len(entries))
    return render("Guestbook", HOME, entries=entries, visitor=session.get("name"))


# Bootstrap's stylesheet and the icon. Flask sends each with an ETag and
# answers 304 to a browser that already has it.
ASSETS = Path(__file__).parent / "assets"


@app.get("/bootstrap.min.css")
def stylesheet():
    return send_from_directory(ASSETS / "bootstrap", "bootstrap.min.css", mimetype="text/css")


@app.get("/favicon.svg")
def icon():
    response = send_from_directory(ASSETS, "favicon.svg")
    # Werkzeug would add a charset; an SVG declares its own.
    response.headers["Content-Type"] = "image/svg+xml"
    return response


# Every response says not to guess its type from its contents.
@app.after_request
def no_sniffing(response):
    response.headers["X-Content-Type-Options"] = "nosniff"
    return response


@app.get("/entries/<int:entry_id>")
def entry(entry_id):
    found = get_db().execute("SELECT id, title, body FROM entries WHERE id = ?", (entry_id,)).fetchone()
    if found is None:
        abort(404, f"no entry {entry_id}")
    return render(found["title"], ENTRY, entry=found)


@app.post("/entries")
def sign():
    title, body, name = read_entry()
    db = get_db()
    signed = db.execute(
        "INSERT INTO entries (title, body) VALUES (?, ?) RETURNING id, title, body",
        (title.strip(), body),
    ).fetchone()
    db.commit()
    if name and name.strip():
        session["name"] = name.strip()
    if request.mimetype == "application/x-www-form-urlencoded":
        return redirect(url_for("home"), 303)
    return jsonify(dict(signed)), 201


# Answers a refusal: a JSON client gets RFC 9457 problem details with
# every issue, anyone else plain text. Flask answers unknown paths (404)
# and wrong methods (405, with `Allow`) itself, through the same handler.
@app.errorhandler(Refused)
@app.errorhandler(HTTPException)
def refused(error):
    status = getattr(error, "status", None) or error.code
    detail = getattr(error, "detail", None) or error.description
    if request.is_json:
        problem = {"title": HTTP_STATUS_CODES[status], "status": status, "detail": detail}
        if getattr(error, "issues", None):
            problem["errors"] = [{"pointer": pointer, "detail": d} for pointer, d in error.issues]
        response = jsonify(problem)
        response.status_code, response.content_type = status, "application/problem+json"
    else:
        response = app.response_class(detail, status, content_type="text/plain; charset=utf-8")
    if isinstance(error, MethodNotAllowed):
        response.headers["Allow"] = ", ".join(error.valid_methods)
    return response


@app.errorhandler(Exception)
def server_error(error):
    app.logger.exception(error)
    return "", 500
