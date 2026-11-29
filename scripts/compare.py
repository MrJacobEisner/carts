#!/usr/bin/env python3
"""Side-by-side contract comparison of two carts implementations.

Runs the same request sequence against both base URLs (each backed by its own
empty MongoDB) and prints a Markdown report of status codes, content types and
normalised bodies (ObjectIds, timestamps and dates replaced by placeholders).

    python3 scripts/compare.py http://localhost:18181 http://localhost:18182
"""

import json
import re
import sys
import urllib.error
import urllib.request

OID = re.compile(r"\b[0-9a-f]{24}\b")
DATE = re.compile(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z")
TS = re.compile(r'"timestamp":\d+')
JAVA_STREAM = re.compile(r"java\.io\.PushbackInputStream@[0-9a-f]+")

J = "application/json"
REQUESTS = [
    ("GET", "/health", None, None),
    ("GET", "/carts/c1", None, None),
    ("GET", "/carts/c1/items", None, None),
    ("POST", "/carts/c1/items", J, '{"itemId":"a1","unitPrice":99.99}'),
    ("POST", "/carts/c1/items", J, '{"itemId":"a1","unitPrice":99.99,"quantity":5}'),
    ("POST", "/carts/c1/items", J, '{"itemId":"b2","quantity":"3","unitPrice":"1.5","extra":1}'),
    ("POST", "/carts/c1/items", J, '{"itemId":"b3","quantity":2.7}'),
    ("POST", "/carts/c1/items", "application/json;charset=UTF-8", '{}'),
    ("POST", "/carts/c1/items", J, '{"id":"abc","itemId":"b4"}'),
    ("POST", "/carts/c1/items", J, '{"itemId":5,"quantity":null,"unitPrice":null}'),
    ("GET", "/carts/c1/items", None, None),
    ("GET", "/carts/c1/items/a1", None, None),
    ("GET", "/carts/c1/items/nope", None, None),
    ("PATCH", "/carts/c1/items", J, '{"itemId":"a1","quantity":7,"unitPrice":1}'),
    ("PATCH", "/carts/c1/items", J, '{"itemId":"zz","quantity":7}'),
    ("GET", "/carts/c1/items/a1", None, None),
    ("POST", "/carts/c1/items", "text/plain", '{"itemId":"x"}'),
    ("POST", "/carts/c1/items", None, '{"itemId":"x"}'),
    ("POST", "/carts/c1/items", J, '{bad'),
    ("POST", "/carts/c1/items", J, ''),
    ("POST", "/carts/c1/items", J, '[]'),
    ("POST", "/carts/c1/items", J, '{"quantity":true}'),
    ("POST", "/carts/c1/items", J, '{"itemId":null}'),
    ("PATCH", "/carts/c1/items", "text/plain", '{}'),
    ("DELETE", "/carts/c1/items/b2", None, None),
    ("DELETE", "/carts/c1/items/nope", None, None),
    ("GET", "/carts/c1/items", None, None),
    ("GET", "/carts/c1/merge", None, None),
    ("POST", "/carts/sess1/items", J, '{"itemId":"a1","unitPrice":2}'),
    ("POST", "/carts/sess1/items", J, '{"itemId":"s2","unitPrice":2}'),
    ("GET", "/carts/c1/merge?sessionId=sess1", None, None),
    ("GET", "/carts/c1/items", None, None),
    ("GET", "/carts/sess1/items", None, None),
    ("GET", "/carts/c1/merge?sessionId=never-existed", None, None),
    ("GET", "/carts/fresh-customer/merge?sessionId=empty-session", None, None),
    ("GET", "/carts/c1/", None, None),
    ("GET", "/carts/c1.json", None, None),
    ("GET", "/carts/a.b.c", None, None),
    ("GET", "/carts/a.b/items", None, None),
    ("GET", "/carts/c1/items/", None, None),
    ("GET", "/carts/579f21ae98684924944651bf/items", None, None),
    ("DELETE", "/carts/c1", None, None),
    ("GET", "/carts/c1/items", None, None),
    ("DELETE", "/carts/never", None, None),
    ("GET", "/nothing", None, None),
    ("GET", "/carts", None, None),
    ("PUT", "/carts/c1", None, None),
    ("POST", "/carts/c1", None, None),
    ("PUT", "/carts/c1/items/a1", None, None),
    ("HEAD", "/carts/c1", None, None),
]


def call(base, method, path, ctype, body):
    data = body.encode() if body is not None else None
    req = urllib.request.Request(base + path, data=data, method=method)
    if ctype:
        req.add_header("Content-Type", ctype)
    elif data is not None:
        # urllib would default to x-www-form-urlencoded; send none at all
        req.add_header("Content-Type", "")
    try:
        with urllib.request.urlopen(req) as r:
            return r.status, r.headers.get("Content-Type"), r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.headers.get("Content-Type"), e.read().decode()


class Normaliser:
    def __init__(self):
        self.ids = {}

    def __call__(self, text):
        text = OID.sub(lambda m: self.ids.setdefault(m.group(0), "<oid%d>" % (len(self.ids) + 1)), text)
        text = DATE.sub("<date>", text)
        text = TS.sub('"timestamp":0', text)
        text = JAVA_STREAM.sub("<stream>", text)
        return text


def message_insensitive(body):
    """Body with the error `message` removed (parser messages differ)."""
    try:
        v = json.loads(body)
    except ValueError:
        return body
    if isinstance(v, dict) and "exception" in v:
        v["message"] = "<message>"
    return json.dumps(v, sort_keys=True)


def main():
    java, rust = sys.argv[1], sys.argv[2]
    nj, nr = Normaliser(), Normaliser()
    exact = shape = 0
    rows = []
    for method, path, ctype, body in REQUESTS:
        sj, cj, bj = call(java, method, path, ctype, body)
        sr, cr, br = call(rust, method, path, ctype, body)
        bj, br = nj(bj), nr(br)
        if (sj, cj, bj) == (sr, cr, br):
            verdict = "identical"
            exact += 1
        elif sj == sr and message_insensitive(bj) == message_insensitive(br):
            verdict = "same shape (error message text differs)" if bj != br else "same body, content-type differs"
            if cj != cr:
                verdict += "; content-type differs"
            shape += 1
        else:
            verdict = "DIFFERENT"
        rows.append((method, path, ctype, body, sj, cj, bj, sr, cr, br, verdict))

    print("# Side-by-side: Java `%s` vs Rust `%s`\n" % (java, rust))
    print("%d requests: %d identical, %d same shape, %d different.\n"
          % (len(rows), exact, shape, len(rows) - exact - shape))
    for i, (m, p, ct, b, sj, cj, bj, sr, cr, br, v) in enumerate(rows, 1):
        print("### %d. `%s %s` — %s\n" % (i, m, p, v))
        if b is not None:
            print("Request: Content-Type `%s`, body `%s`\n" % (ct, b))
        print("```")
        print("java: %s %s" % (sj, cj or "-"))
        print("      %s" % (bj or "(empty)"))
        print("rust: %s %s" % (sr, cr or "-"))
        print("      %s" % (br or "(empty)"))
        print("```\n")


if __name__ == "__main__":
    main()
