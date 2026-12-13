"""Writes the `xml_render` fuzz target's seeds into fuzz/seeds/xml_render:
injection attempts, every character XML escapes, and characters XML can't
hold, each a file of its own. A file holding U+001F gives the template's
`a` and `b` different texts.

    python3 -I fuzz/seeds/xml_render.py
"""

import os

PAYLOADS = [
    "<b>x</b>",
    "</title><title>",
    "</feed><feed>",
    "\"/><b x=\"",
    "' onmouseover='alert(1)",
    "\" xmlns:m=\"urn:evil",
    "\" xmlns=\"urn:evil",
    "x\" m:caption=\"again",
    "<m:b/>",
    "<evil:b xmlns:evil=\"urn:evil\"/>",
    "]]><b/>",
    "<![CDATA[x]]>",
    "--><b/><!--",
    "<!-- c -->",
    "<?pi x?>",
    "?><b/><?pi",
    "<!DOCTYPE x [<!ENTITY e \"boom\">]>&e;",
    "<?xml version=\"1.0\"?>",
    "&amp; &lt; &#60; &#x3C; &unknown;",
    "& < > \" '",
    "{$title}",
    "tab\there, line\nfeed, carriage\rreturn, both\r\n",
    "café ☕ \U0001d11e ﻿​",
    "\x00\x01\x0b\x1e\x7f￾￿�",
    "퟿",
    "  ",
    "",
]

PAIRS = [
    ("</item>", "<item>"),
    ("\"", "'"),
    ("<a>", "</a>"),
    ("\r", "\n"),
]

out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "xml_render")
os.makedirs(out, exist_ok=True)
for i, payload in enumerate(PAYLOADS):
    with open(os.path.join(out, f"{i:02}"), "wb") as f:
        f.write(payload.encode("utf-8"))
for i, (a, b) in enumerate(PAIRS):
    with open(os.path.join(out, f"pair{i}"), "wb") as f:
        f.write((a + "\x1f" + b).encode("utf-8"))
