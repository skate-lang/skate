"""The stylesheet-revalidated scenario: the stylesheet scenario's request
from a browser that already holds the file.

It sends the file's tag in `If-None-Match`, so every app answers
`304 Not Modified` with no body: what a page's stylesheet costs on
every visit after the first, under `Cache-Control: no-cache`. The apps
are the stylesheet scenario's (`APP`).
"""

import importlib.util
from pathlib import Path

_spec = importlib.util.spec_from_file_location(
    "scenario_stylesheet", Path(__file__).resolve().parent.parent / "stylesheet" / "scenario.py"
)
stylesheet = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(stylesheet)

# Serve with the stylesheet scenario's apps.
APP = "stylesheet"

PATH = stylesheet.PATH
CONTENT_TYPE = None
STATUS = 304
REQUEST_HEADERS = {"If-None-Match": stylesheet.etag(stylesheet.contents())}

create_files = stylesheet.create_files


def expected_page(_db_path):
    return b""
