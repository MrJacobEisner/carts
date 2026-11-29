import concurrent.futures
import json
import os
import sys
import time
import urllib.error
import urllib.request


BASE = sys.argv[1]
PRODUCT = json.loads(os.environ["CARTS_TEST_PRODUCT"])


def request(method, path, status=200, body=None, parse=True):
    data = None if body is None else json.dumps(body).encode()
    headers = {} if data is None else {"Content-Type": "application/json"}
    req = urllib.request.Request(BASE + path, data=data, headers=headers, method=method)
    try:
        response = urllib.request.urlopen(req, timeout=10)
    except urllib.error.HTTPError as exc:
        response = exc
    with response:
        result = response.read()
        assert response.status == status, (method, path, response.status, result)
        return json.loads(result) if result and parse else result


item = {"itemId": PRODUCT["id"], "quantity": 2, "unitPrice": PRODUCT["price"]}
legacy = "/carts/legacy/items"
if "--verify-restart" in sys.argv:
    for attempt in range(30):
        try:
            assert request("GET", legacy)[0]["quantity"] == 3
            break
        except urllib.error.URLError:
            if attempt == 29:
                raise
            time.sleep(1)
    print("Legacy DBRef and item persisted across carts container restart")
    sys.exit()

assert request("GET", legacy) == [{"id": "650000000000000000000001", **item, "quantity": 3}]
request("PATCH", legacy, 202, {**item, "quantity": 5, "unitPrice": 0})
assert request("GET", legacy)[0] == {"id": "650000000000000000000001", **item, "quantity": 5}
request("PATCH", legacy, 202, {**item, "quantity": 3})

customer = "/carts/customer.with.dots"
session = "/carts/session"
items = customer + "/items"
assert request("GET", customer) == {"customerId": "customer.with.dots"}
assert request("GET", items) == []

created = request("POST", session + "/items", 201, item)
assert created == {"id": created["id"], **item}
assert request("GET", session + "/items/" + PRODUCT["id"]) == created
request("GET", customer + "/merge?sessionId=session", 202)
request("GET", customer + "/merge?sessionId=session", 202)
assert request("GET", items) == [created]
assert request("GET", session + "/items") == []

request("POST", items, 201, {**item, "quantity": 20, "unitPrice": 0})
assert request("GET", items) == [{**created, "quantity": 3}]
with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
    results = list(pool.map(lambda _: request("POST", items, 201, item), range(32)))
assert sorted(result["quantity"] for result in results) == list(range(4, 36))
assert request("GET", items)[0]["quantity"] == 35

request("DELETE", items + "/" + PRODUCT["id"], 202)
assert request("GET", items) == []
request("DELETE", customer, 202)
assert request("GET", items) == []

assert b"request_duration_seconds_count" in request("GET", "/metrics", parse=False)
print("Cart API, legacy MongoDB records, merge retry and 32 concurrent writes passed")
