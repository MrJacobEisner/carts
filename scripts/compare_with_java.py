#!/usr/bin/env python3
"""Side-by-side comparison of two carts implementations (e.g. Java reference vs Rust).

Usage (inside a container on the compose network, or anywhere both URLs resolve):
  compare_with_java.py read  FIXTURE.json NAME=URL NAME=URL [NAME=URL...]
  compare_with_java.py write FIXTURE.json NAME=URL NAME=URL

FIXTURE.json: {"carts": [{"customerId": ..., "itemIds": [...]}], "itemIds": [<existing document ids>]}
`read` issues only GETs for carts that already exist (safe against a live service).
`write` replays an identical mutating scenario against both targets, which must use separate
databases seeded with the same data. Prints a Markdown report; exits 1 on any difference.
"""
import json
import re
import sys
import urllib.error
import urllib.request

OID = re.compile(r"\b[0-9a-f]{24}\b")


def call(base, method, path, body=None, content_type=None):
    data = body.encode() if isinstance(body, str) else body
    req = urllib.request.Request(base + path, data=data, method=method)
    if content_type:
        req.add_header("Content-Type", content_type)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            return resp.status, resp.headers.get("Content-Type"), resp.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.headers.get("Content-Type"), e.read().decode()


class Normalizer:
    """Replaces values that legitimately differ between runs: timestamps, dates and newly generated ObjectIds."""

    def __init__(self, known_ids):
        self.known = set(known_ids)
        self.mapping = {}

    def oid(self, m):
        value = m.group(0)
        if value in self.known:
            return value
        return self.mapping.setdefault(value, "<new-oid-%d>" % (len(self.mapping) + 1))

    def __call__(self, text):
        text = re.sub(r'"timestamp":\d+', '"timestamp":"<ts>"', text)
        text = re.sub(r'"date":"[^"]+"', '"date":"<date>"', text)
        text = re.sub(r'"message":"Could not read document:[^"]*(?:\\"[^"]*)*"', '"message":"Could not read document: <parser detail>"', text)
        text = re.sub(r'"message":"Required request body is missing[^"]*"', '"message":"Required request body is missing"', text)
        return OID.sub(self.oid, text)


def read_requests(fixture):
    reqs = []
    for cart in fixture["carts"]:
        cid = cart["customerId"]
        reqs.append(("GET", "/carts/%s" % cid, None, None))
        reqs.append(("GET", "/carts/%s/items" % cid, None, None))
        for item_id in dict.fromkeys(cart["itemIds"]):
            reqs.append(("GET", "/carts/%s/items/%s" % (cid, item_id), None, None))
    reqs.append(("GET", "/health", None, None))
    return reqs


def write_requests(fixture):
    with_items = [c for c in fixture["carts"] if c["itemIds"]]
    cust, sess = with_items[0], with_items[-1]
    new = "cmp-new-customer"
    j = "application/json"
    a, b = "a0a4f044-b040-410d-8ead-4de0446aec7e", "808a2de1-1aaa-4c25-a9b9-6612e8f29a38"
    return [
        ("GET", "/health", None, None),
        ("GET", "/carts/%s" % new, None, None),
        ("GET", "/carts/%s/items" % new, None, None),
        ("POST", "/carts/%s/items" % new, '{"itemId":"%s","unitPrice":7.99}' % a, j),
        ("POST", "/carts/%s/items" % new, '{"itemId":"%s","unitPrice":7.99}' % a, j),
        ("POST", "/carts/%s/items" % new, '{"itemId":"%s","quantity":3,"unitPrice":17.32}' % b, j),
        ("GET", "/carts/%s/items" % new, None, None),
        ("GET", "/carts/%s/items/%s" % (new, a), None, None),
        ("PATCH", "/carts/%s/items" % new, '{"itemId":"%s","quantity":5,"unitPrice":1}' % a, j),
        ("GET", "/carts/%s/items" % new, None, None),
        ("DELETE", "/carts/%s/items/%s" % (new, b), None, None),
        ("GET", "/carts/%s/items" % new, None, None),
        ("POST", "/carts/%s/items" % cust["customerId"], '{"itemId":"%s","unitPrice":1}' % cust["itemIds"][0], j),
        ("GET", "/carts/%s/merge?sessionId=%s" % (cust["customerId"], sess["customerId"]), None, None),
        ("GET", "/carts/%s/items" % cust["customerId"], None, None),
        ("GET", "/carts/%s/items" % sess["customerId"], None, None),
        ("POST", "/carts/%s/items" % new, '{"itemId":"coerce","quantity":"4","unitPrice":"2.5","extra":true}', j),
        ("POST", "/carts/%s/items" % new, '{"itemId":"trunc","quantity":2.7,"unitPrice":null}', j),
        ("GET", "/carts/%s/" % new, None, None),
        ("GET", "/carts/%s/items/nope" % new, None, None),
        ("PATCH", "/carts/%s/items" % new, '{"itemId":"nope","quantity":1}', j),
        ("DELETE", "/carts/%s/items/nope" % new, None, None),
        ("POST", "/carts/%s/items" % new, "x", "text/plain"),
        ("POST", "/carts/%s/items" % new, "", j),
        ("POST", "/carts/%s/items" % new, "notjson", j),
        ("POST", "/carts/%s/items" % new, '{"itemId":null}', j),
        ("GET", "/carts/%s/merge" % new, None, None),
        ("PUT", "/carts/%s" % new, None, None),
        ("GET", "/no-such-route", None, None),
        ("DELETE", "/carts/%s" % new, None, None),
        ("GET", "/carts/%s/items" % new, None, None),
    ]


def main():
    mode, fixture_path, *targets = sys.argv[1:]
    fixture = json.load(open(fixture_path))
    targets = [t.split("=", 1) for t in targets]
    reqs = read_requests(fixture) if mode == "read" else write_requests(fixture)
    norms = {name: Normalizer(fixture["itemIds"]) for name, _ in targets}
    ref_name = targets[0][0]
    rows, diffs = [], []
    for i, (method, path, body, ctype) in enumerate(reqs, 1):
        results = {}
        for name, base in targets:
            status, rtype, text = call(base, method, path, body, ctype)
            results[name] = (status, rtype, norms[name](text))
        ref = results[ref_name]
        cells = []
        for name, _ in targets[1:]:
            other = results[name]
            same = ref[0] == other[0] and ref[2] == other[2]
            cells.append("identical" if same else "**DIFF**")
            if not same:
                diffs.append((i, method, path, ref_name, ref, name, other))
        status_cell = " / ".join(str(results[n][0]) for n, _ in targets)
        rows.append("| %d | `%s %s` | %s | %s |" % (i, method, path, status_cell, " / ".join(cells)))
    names = " / ".join(n for n, _ in targets)
    print("| # | Request | Status (%s) | Body vs %s |" % (names, ref_name))
    print("|---|---|---|---|")
    print("\n".join(rows))
    print()
    print("Requests: %d, differences: %d" % (len(reqs), len(diffs)))
    for i, method, path, rn, ref, on, other in diffs:
        print("\n#%d `%s %s`\n- %s: %s %s\n- %s: %s %s" % (i, method, path, rn, ref[0], ref[2][:400], on, other[0], other[2][:400]))
    sys.exit(1 if diffs else 0)


if __name__ == "__main__":
    main()
