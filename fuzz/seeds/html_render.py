"""Writes the `html_render` fuzz target's seeds into fuzz/seeds/html_render:
known XSS payloads and awkward text, each a file of its own. A file holding
U+001F gives the template's `a` and `b` different texts.

    python3 -I fuzz/seeds/html_render.py
"""

import os

PAYLOADS = [
    "<script>alert(1)</script>",
    "\"><script>alert(1)</script>",
    "'><img src=x onerror=alert(1)>",
    "\" onmouseover=\"alert(1)",
    "' autofocus onfocus='alert(1)",
    "x onerror=alert(1)",
    "</textarea><script>alert(1)</script>",
    "</title><script>alert(1)</script>",
    "</script><script>alert(1)</script>",
    "</SCRIPT ><script>alert(1)</script>",
    "<!--<script>",
    "--><script>alert(1)</script><!--",
    "<![CDATA[<script>alert(1)</script>]]>",
    "<svg/onload=alert(1)>",
    "<math><mtext><table><mglyph><style><img src=x onerror=alert(1)>",
    "<noscript><p title=\"</noscript><img src=x onerror=alert(1)>\">",
    "&lt;script&gt;alert(1)&lt;/script&gt;",
    "&#60;script&#62;",
    "&#x3C;script&#x3E;",
    "javascript:alert(1)",
    " JaVaScRiPt:alert(1)",
    "\x01javascript:alert(1)",
    "java\nscript:alert(1)",
    "java\tscript:alert(1)",
    "javascript&colon;alert(1)",
    "vbscript:msgbox(1)",
    "data:text/html,<script>alert(1)</script>",
    "data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==",
    "//evil.example/x",
    "\\\\evil.example\\x",
    "https://ok.example/a b?c=d&e=f#g",
    "mailto:a@b.example?subject=hi",
    "tel:+15555550123",
    "/a/../../admin?x=1#y",
    "?q=<a>&b=\"c\"",
    "\"}]</script><script>alert(1)</script>",
    "  ",
    "line\r\nbreak\rcarriage",
    "\nleading newline",
    "\r\nleading crlf",
    "nul \x00 inside",
    "${alert(1)}`backtick`",
    "{{constructor.constructor('alert(1)')()}}",
    "');alert(1);//",
    "\\u003cscript\\u003e",
    "%3Cscript%3Ealert(1)%3C%2Fscript%3E",
    "café ☕ \U0001d11e ﻿​",
    "",
    # Out of an animation's timing, into what it sets: an interpolation in
    # `to` itself is refused, so the page never has one.
    "click\" to=\"javascript:alert(1)",
    "1s' attributeName='href' values='javascript:alert(1)",
]

PAIRS = [
    ("javascript:alert(1)", "<script>alert(1)</script>"),
    ("</textarea>", "\n</pre>"),
    ("\"", "'"),
]

out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "html_render")
os.makedirs(out, exist_ok=True)
for i, payload in enumerate(PAYLOADS):
    with open(os.path.join(out, f"{i:02}"), "wb") as f:
        f.write(payload.encode("utf-8"))
for i, (a, b) in enumerate(PAIRS):
    with open(os.path.join(out, f"pair{i}"), "wb") as f:
        f.write((a + "\x1f" + b).encode("utf-8"))
