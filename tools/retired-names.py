#!/usr/bin/env python3
"""Refuses a retired name offered as a live one in the design docs.

The current version's pages, `docs/<minor>/`, have an oracle: the documentation conformance test runs
every block and refuses a type that doesn't exist. The diagnostics
catalogue has one too. `docs/planning/decisions.md` -- the source of
truth -- has none, because it isn't committed, so nothing in the test
suite can read it. That asymmetry is why a 2026-10-30 sweep found twelve
rows describing cut features as live, and why seven more survived it: a
reversal updates the rows it is *about*, while a passing mention
somewhere else keeps the old text. A stale row is a live promise.

So: every mention of a retired name must carry a marker saying it is
retired. Proximity, not line membership, is the test -- a row in
decisions.md is one enormous line, and a `cut` at one end of it must not
excuse a live spelling at the other.

Run it with `make retired`. Files that aren't present are skipped, so it
works in a checkout without the private planning notes.
"""

import re
import sys
from pathlib import Path

# Each entry: the retired spelling, and what replaced it (shown in the
# report, so the fix is in the failure).
RETIRED = [
    (r"@validate\b", "a validated type built by an associated function returning a Result"),
    (r"@encode\b", "explicit conversion, and later the codec protocols"),
    (r"@decode\b", "explicit conversion, and later the codec protocols"),
    (r"\bValidationError\b", "DecodeError"),
    (r"@from\b", "TypeName(value) construction only"),
    (r"\bMap\(pairs\)", "Map() filled with set"),
    (r"\brequest\.json\(", "request.decodeJson("),
    # Renamed 2026-11-05 by *Decoding names one verb: `decode`*.
    (r"\bgetJson\b", "decodeJson"),
    (r"\bgetForm\b", "decodeForm"),
    (r"\bResponse\.(html|json|text|status|redirect|notFound)\(", "response.<name>(…), a self function on the response held"),
    (r"\boutput\.send\(", "returning the response"),
    (r"\bTestContext\b", "a test builds what it needs"),
    # Renamed 2026-11-13: the page template is made by `Page.create` and
    # finished by `finish({ title, body })`, which fills both.
    (r"(?<![\w.])page\((?:\)|language|favicon)", "Page.create(…)"),
    (r"\.finish\(\)", "finish({ title, body })"),
    # Replaced 2026-11-14 by `addMeta(name, content)`, whose `name` is
    # an `AllowedMetaName`.
    (r"\baddDescription\b", "addMeta('description', text)"),
    # Renamed 2026-11-14: making a session store does no I/O, so it is
    # created, not opened; the backend's table is made on first use.
    (r"\bSessionStore\.open\b", "SessionStore.create(…)"),
    (r"\bDatabaseBackend\.open\b", "SessionBackend.fromDatabase(db)"),
    # The `std.` import era, superseded 2026-10-28 by *Package imports
    # and the standard library*. The package list is spelled out rather
    # than `std\.\w+` because other languages' standard libraries are
    # legitimate evidence in these notes -- Zig's `std.process.Child`
    # is cited by the environment-variables row, and `process` is
    # therefore left out on purpose.
    (
        r"\bstd\.(?:sql|http|html|test|string|text|array|map|set|number"
        r"|result|iterator|errors|json|timestamp|typing)\b",
        "the `@skate` packages: `@skate.sql`, `@skate.http`, …",
    ),
    # A bare backticked `std.` is the prose form, and the one that
    # survived to 2026-11-06 in *Import paths* ("Stdlib under `std.`").
    # Spelled with the closing backtick so that another language's
    # `std.process.Child` can't match it.
    (r"`std\.`", "the `@skate` namespace"),
]

# Words that mark a mention as a record rather than an offer. "stale"
# counts: a row flagged for review is not silently promising anything.
MARKER = re.compile(
    r"cut|supersed|retired|delet|renam|replac|remov|drop|reject|never|unused"
    r"|used to name|no longer|went with|instead of|stale|revers|revised"
    r"|there is no|no `|not adopted|not now|future idea|future feature",
    re.IGNORECASE,
)

# How far either side of a mention the marker may sit. A decisions.md row
# is one line of several thousand characters, so this is the whole test.
WINDOW = 240

# The current version's pages (an old version's folder is frozen): the
# minor of the workspace's version, `docs/<minor>`.
VERSION = re.search(r'(?m)^version = "(\d+\.\d+)\.', Path("Cargo.toml").read_text())[1]

FILES = sorted(Path("docs", VERSION).rglob("*.md")) + [
    Path("docs/planning/decisions.md"),
]


def main() -> int:
    problems = []
    for path in FILES:
        if not path.exists():
            continue
        for number, line in enumerate(path.read_text().split("\n"), start=1):
            for pattern, replacement in RETIRED:
                for found in re.finditer(pattern, line):
                    start = max(0, found.start() - WINDOW)
                    end = min(len(line), found.end() + WINDOW)
                    if MARKER.search(line[start:end]):
                        continue
                    problems.append((path, number, found.group(0), replacement, line[start:end]))
    for path, number, name, replacement, context in problems:
        print(f"{path}:{number}: `{name}` is retired; the live form is {replacement}")
        print(f"    …{context.strip()}…\n")
    if problems:
        print(
            f"{len(problems)} retired name(s) offered as live. Either use the live form, or say "
            "in the same sentence that it was cut or superseded."
        )
        return 1
    print(f"no retired names offered as live in {sum(p.exists() for p in FILES)} file(s)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
