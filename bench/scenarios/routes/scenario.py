"""The routes scenario: a request for one route of a table of 20.

Most of the table's handlers hold data built when the program loads:
seven sections of 100 items each (a listing and a detail route per
section) and five pages of text. The request, `GET /status`, is for
the one handler that holds nothing, and is answered `ok`, so it
measures what a request pays for the routes it doesn't take. Only
Skate has an app: the cost it looks for is how Skate's top-level
constants reach a request.
"""

PATH = "/status"
CONTENT_TYPE = "text/plain"


def expected_page(_db_path):
    return "ok"
