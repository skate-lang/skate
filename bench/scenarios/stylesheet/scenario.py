"""The stylesheet scenario: serve a 150 KB CSS file held in memory.

Every app serves the same file, `skate/assets/site.css`, which this file
generated deterministically, with an `ETag` from its contents. It's
committed because `embedFile` (and so `skate check`) needs it in the
Skate project; the runner copies it next to each stack's run. Skate
embeds it in the program (`embedFile` and `routes.addFile`); the other
apps read it once at start. Nothing is read from disk per request.

The `stylesheet-revalidated` scenario sends the same request with the
file's `If-None-Match`, which is answered `304` with no body.

Run it directly to generate the file again: python3 scenario.py
"""

import hashlib
import shutil
import sys
from pathlib import Path

# The request every app answers.
PATH = "/site.css"
CONTENT_TYPE = "text/css"

# Where the apps find the file, from the directory create_files is given.
FILE = "assets/site.css"
# The committed file, in the Skate project that embeds it.
SOURCE = Path(__file__).resolve().parent / "skate" / FILE

# About the size of a full CSS framework, unminified.
SIZE = 150 * 1024

PROPERTIES = [
    ("margin", ["0", "0 auto", ".25rem", "1rem 0"]),
    ("padding", [".375rem .75rem", "0", "1rem", ".5rem 1rem"]),
    ("color", ["#212529", "#0d6efd", "rgba(33, 37, 41, .75)", "inherit"]),
    ("background-color", ["#fff", "#f8f9fa", "transparent", "#e9ecef"]),
    ("border", ["1px solid #dee2e6", "0", "1px solid transparent"]),
    ("border-radius", [".375rem", "0", "50rem", ".25rem"]),
    ("font-size", ["1rem", ".875rem", "1.25rem", "calc(1.3rem + .6vw)"]),
    ("display", ["block", "flex", "inline-block", "none", "grid"]),
    ("line-height", ["1.5", "1.2", "1"]),
    ("transition", ["color .15s ease-in-out, background-color .15s ease-in-out"]),
]
BLOCKS = ["btn", "card", "nav", "form-control", "alert", "badge", "table", "modal", "list-group"]
VARIANTS = ["primary", "secondary", "success", "danger", "warning", "info", "light", "dark"]


def stylesheet():
    """The file's bytes: rules for made-up components until SIZE is
    reached, cut at the end of a rule."""
    out = ["/* A generated stylesheet for the benchmarks. */\n"]
    size = len(out[0])
    i = 0
    while size < SIZE:
        block = BLOCKS[i % len(BLOCKS)]
        variant = VARIANTS[(i // len(BLOCKS)) % len(VARIANTS)]
        selector = f".{block}-{variant}-{i // (len(BLOCKS) * len(VARIANTS))}"
        lines = [f"{selector},\n{selector}:hover {{\n"]
        for k in range(3 + i % 5):
            name, values = PROPERTIES[(i + k * 3) % len(PROPERTIES)]
            lines.append(f"  {name}: {values[(i + k) % len(values)]};\n")
        lines.append("}\n\n")
        rule = "".join(lines)
        out.append(rule)
        size += len(rule)
        i += 1
    return "".join(out).encode("ascii")


def etag(contents):
    """The tag Skate's `addFile` sends: the first 16 bytes of the
    SHA-256, in hex, quoted. The other apps send the same."""
    return f'"{hashlib.sha256(contents).digest()[:16].hex()}"'


def create_files(directory):
    """Copy the file the apps serve under directory."""
    path = Path(directory) / FILE
    path.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(SOURCE, path)


def contents():
    return SOURCE.read_bytes()


def expected_page(_db_path):
    return contents()


if __name__ == "__main__":
    if len(sys.argv) != 1:
        sys.exit("usage: python3 scenario.py")
    SOURCE.parent.mkdir(parents=True, exist_ok=True)
    SOURCE.write_bytes(stylesheet())
