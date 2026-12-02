"""Writes the seeds of the fuzz targets that read what a client sends, each
into fuzz/seeds/<target>, a file per seed: JSON, multipart and urlencoded
bodies, TOML, absolute URLs, `Host` values and WebSocket handshakes, both
well formed and at the edges each reader refuses.

    python3 -I fuzz/seeds/readers.py
"""

import os

DEEP = 128

SEEDS = {
    "json_parse": [
        b'{"name": "Ada", "tags": ["a", "b"], "age": 36, "ok": true, "x": null}',
        b"[1, -0, 0.5, 1e10, 1E-7, -12.5e+3, 123456789012345678901234567890]",
        b'"\\u00e9\\ud83d\\ude00\\n\\t\\"\\\\\\/"',
        b'{"a": 1, "a": 2}',
        b'"\\ud800"',
        b"\xef\xbb\xbf{}",
        b"[1,]",
        b"01",
        b"1e400",
        b"[" * DEEP + b"]" * DEEP,
        b"[" * (DEEP + 1) + b"]" * (DEEP + 1),
        b'{"a":' * DEEP + b"1" + b"}" * DEEP,
        b"  \r\n\t[\"\\u0000\"]  ",
    ],
    "multipart": [
        b'--b\r\ncontent-disposition: form-data; name="caption"\r\n\r\nA cat\r\n'
        b'--b\r\ncontent-disposition: form-data; name="picture"; filename="cat.png"\r\n'
        b"content-type: image/png\r\n\r\n\x89PNG\r\n--b--\r\n",
        b'preamble\r\n--b\r\nContent-Disposition: form-data; name="a%22b"\r\n\r\n\r\n--b--',
        b'--b\r\ncontent-disposition: form-data; name="a"\r\n\r\nhalf',
        b'--b\r\ncontent-disposition: attachment; name="a"\r\n\r\nx\r\n--b--',
        b'--b\r\ncontent-disposition: form-data\r\n\r\nx\r\n--b--',
        b'--b\r\ncontent-disposition: form-data; name="a"\r\n\r\n\xff\r\n--b--',
    ],
    "form": [
        b"name=Ada&message=Hello+there&votes=3&tags[]=a&tags[]=b",
        b"message=caf%C3%A9&empty=&=nameless&&flag",
        b"a=%zz",
        b"a=%",
        b"a=%FF",
        b"a=%00",
        b"+%2B%2b",
        b"&".join([b"a=1"] * 1000),
        b"&".join([b"a=1"] * 1001),
    ],
    "toml_build": [
        b'title = "x"\n[owner]\nname = "Ada"\ndob = 1979-05-27T07:32:00-08:00\n',
        b"ints = [0xff, 0o755, 0b11, 1_000, -9223372036854775808]\n",
        b"floats = [1.50, +1_000.25, -inf, nan, 6.02e23]\n",
        b'a.b.c = 1\n[x.y]\nz = { p = [1, { q = "r" }] }\n',
        b"[[items]]\nn = 1\n[[items]]\nn = 2\n",
        b"when = 07:32:00\nday = 1979-05-27\nlocal = 1979-05-27T07:32:00\n",
        b"leap = 1990-12-31T23:59:60Z\n",
        b"a = 1\na = 2\n",
        b"name = '\xc3\xa9'\nport = \n",
        b"x = " + b"{a = " * 20 + b"1" + b"}" * 20 + b"\n",
    ],
    "url_parse": [
        b"https://example.com",
        b"http://EXAMPLE.com:8080/a/b?c=d&e",
        b"https://[::1]:443/x",
        b"https://[::1]x",
        b"https://user:pass@example.com/",
        b"https://example.com/#top",
        b"https://example.com:0/",
        b"https://example.com:065535/",
        b"https://example.com:65536/",
        b"ftp://example.com/",
        b"https://ex ample.com/",
        b"https://:80/",
        b"https://a_b.example/",
    ],
    "host": [
        b"example.com",
        b"example.com:8080",
        b"[::1]",
        b"[::1]:8080",
        b"[::1]8080",
        b"[nope]",
        b"127.0.0.1:0",
        b"example.com:08080",
        b"example.com:65536",
        b":80",
        b"a b",
        b"under_score.example",
        b"",
    ],
    "websocket_handshake": [
        b"GET\r\nhost: example.com\r\nupgrade: websocket\r\nconnection: Upgrade\r\n"
        b"sec-websocket-version: 13\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==",
        b"GET\r\nupgrade: WebSocket\r\nconnection: keep-alive, Upgrade\r\n"
        b"sec-websocket-version: 13\r\nsec-websocket-key:  dGhlIHNhbXBsZSBub25jZQ== ",
        b"POST\r\nupgrade: websocket\r\nconnection: upgrade\r\n"
        b"sec-websocket-version: 13\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==",
        b"GET\r\nupgrade: websocket\r\nconnection: upgrade\r\n"
        b"sec-websocket-version: 8\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==",
        b"GET\r\nupgrade: websocket\r\nconnection: upgrade\r\n"
        b"sec-websocket-version: 13\r\nsec-websocket-key: not base64 at all!!!!!!!",
        b"GET\r\nupgrade: websocket\r\nconnection: upgrade\r\n"
        b"sec-websocket-version: 13\r\nsec-websocket-key: c2hvcnQ=",
    ],
}

here = os.path.dirname(os.path.abspath(__file__))
for target, seeds in SEEDS.items():
    folder = os.path.join(here, target)
    os.makedirs(folder, exist_ok=True)
    for name in os.listdir(folder):
        os.remove(os.path.join(folder, name))
    for i, seed in enumerate(seeds):
        with open(os.path.join(folder, f"{i:02}"), "wb") as out:
            out.write(seed)
