# Verification: Rust carts vs Java carts

Evidence that `sockshop/carts:rust` (this repository) is a drop-in replacement
for `weaveworksdemos/carts:0.4.8`, gathered on 2026-11-29.

Setup (all containers on a private network `carts-test-net`):

| Container | Image | Backing database |
|-----------|-------|------------------|
| `carts-test-java` (host port 18181) | `weaveworksdemos/carts:0.4.8` | `carts-test-mongo` (`mongo:3.4`) |
| `carts-test-rust` (host port 18182) | `sockshop/carts:rust` | `carts-test-mongo-r` (`mongo:3.4`) |
| `carts-test-rust-shared` (host port 18183) | `sockshop/carts:rust` | `carts-test-mongo` (shared with Java) |
| `carts-test-rust-m7` (host port 18184) | `sockshop/carts:rust` | `carts-test-mongo7` (`mongo:7.0`) |

The Rust container ran with the production hardening from the Sock Shop
manifests: `--read-only --tmpfs /tmp --cap-drop all --cap-add NET_BIND_SERVICE`,
as uid 10001, and additionally with
`--sysctl net.ipv4.ip_unprivileged_port_start=1024` (Docker's default is 0) to
prove port 80 is bound through the file capability, as it would be on
Kubernetes.

## Summary

* **HTTP contract:** 50 requests: 47 identical, 3 same shape, 0 different. The three non-identical
  responses are 400s for malformed JSON bodies: same status, content type,
  `exception` and fields; only the parser's free-text `message` differs
  (Jackson vs serde_json).
* **MongoDB documents:** after the same request sequence, the `cart` and `item`
  collections written by both services are identical (modulo generated
  ObjectIds), including `_class`, field order, DBRefs and numeric types.
* **Shared database:** Java and Rust instances working on one database read
  and modify each other's carts and items correctly (merge included).
* **MongoDB versions:** the Rust service works against `mongo:3.4` (legacy
  `OP_QUERY`) and `mongo:7.0` (`OP_MSG`).
* **Tests:** unit + HTTP contract tests, and MongoDB integration tests against
  both 3.4 and 7.0, all pass; `cargo fmt --check` and `cargo clippy -D warnings`
  are clean.

## Why a built-in MongoDB client

The official `mongodb` crate (3.10.2 tried, and 2.x is the same) only speaks
`OP_MSG`; against `mongo:3.4` server selection times out and the server logs:

```
I -        [conn11] Assertion: 34348:cannot translate opcode 2013 src/mongo/util/net/message.h 99
I -        [conn11] AssertionException handling request, closing client connection: 34348 cannot translate opcode 2013
```

`src/mongo` negotiates the protocol from `isMaster.maxWireVersion` instead
(`OP_QUERY` below wire version 6, `OP_MSG` from 6 = MongoDB 3.6 upwards).

## Lint and tests

```
$ cargo fmt --all -- --check && echo fmt-ok
fmt-ok
$ cargo clippy --all-targets --locked -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.14s
```

`MONGO_TEST_URI=mongodb://127.0.0.1:18117 cargo test --locked` (MongoDB 3.4.24):

```
running 29 tests
test config::tests::env_overrides ... ok
test config::tests::flags_override_env ... ok
test config::tests::spring_properties_are_ignored ... ok
test config::tests::errors ... ok
test config::tests::defaults ... ok
test model::tests::ids_follow_spring_conversion ... ok
test model::tests::input_defaults_and_coercion ... ok
test model::tests::item_document_round_trip ... ok
test model::tests::item_json_matches_java ... ok
test model::tests::input_errors ... ok
test model::tests::reads_java_written_documents ... ok
test model::tests::suffix_extension ... ok
test mongo::tests::parses_hosts ... ok
test mongo::tests::parses_uris ... ok
test mongo::tests::write_errors_are_reported ... ok
test mongo::wire::tests::op_query_layout ... ok
test mongo::wire::tests::op_msg_with_checksum_and_sequence ... ok
test mongo::wire::tests::op_msg_round_trip_adds_db ... ok
test mongo::wire::tests::rejects_garbage ... ok
test mongo::wire::tests::op_reply_success_and_failure ... ok
test service::tests::database_errors_propagate ... ok
test service::tests::dangling_references_are_none ... ok
test service::tests::add_new_then_increment ... ok
test service::tests::add_with_explicit_id_and_null_item_id ... ok
test service::tests::delete_cart_keeps_items_and_tolerates_missing ... ok
test service::tests::get_creates_cart_once ... ok
test service::tests::get_update_remove ... ok
test service::tests::merging_an_empty_session_cart_creates_nothing ... ok
test service::tests::merge_appends_and_deletes_session_cart ... ok
test result: ok. 29 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
running 10 tests
test get_cart_creates_and_returns_customer_id ... ok
test delete_cart_is_202_even_when_missing ... ok
test health_reports_database_state ... ok
test merge_carts ... ok
test metrics_histogram ... ok
test missing_items_are_500_like_java ... ok
test item_lifecycle ... ok
test suffix_and_trailing_slash_like_spring ... ok
test unknown_routes_and_methods ... ok
test request_body_validation ... ok
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
running 6 tests
test health_against_real_and_unreachable_database ... ok
test merge_moves_session_items ... ok
test full_flow_and_document_schema ... ok
test reads_documents_written_by_java ... ok
test concurrent_requests_share_the_pool ... ok
test large_carts_use_get_more ... ok
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.10s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

`MONGO_TEST_URI=mongodb://127.0.0.1:18127 cargo test --locked --test mongo_integration` (MongoDB 7.0.48):

```
test health_against_real_and_unreachable_database ... ok
test merge_moves_session_items ... ok
test full_flow_and_document_schema ... ok
test concurrent_requests_share_the_pool ... ok
test reads_documents_written_by_java ... ok
test large_carts_use_get_more ... ok
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.27s
```

## Side-by-side HTTP comparison

Generated with `python3 scripts/compare.py http://localhost:18181 http://localhost:18182`
(each service starting from an empty database). ObjectIds are replaced by
`<oidN>` in order of appearance, `timestamp` by 0 and dates by `<date>`.

50 requests: 47 identical, 3 same shape, 0 different.

### 1. `GET /health` — identical

```
java: 200 application/json;charset=UTF-8
      {"health":[{"service":"carts","status":"OK","date":"<date>"},{"service":"carts-db","status":"OK","date":"<date>"}]}
rust: 200 application/json;charset=UTF-8
      {"health":[{"service":"carts","status":"OK","date":"<date>"},{"service":"carts-db","status":"OK","date":"<date>"}]}
```

### 2. `GET /carts/c1` — identical

```
java: 200 application/json;charset=UTF-8
      {"customerId":"c1"}
rust: 200 application/json;charset=UTF-8
      {"customerId":"c1"}
```

### 3. `GET /carts/c1/items` — identical

```
java: 200 application/json;charset=UTF-8
      []
rust: 200 application/json;charset=UTF-8
      []
```

### 4. `POST /carts/c1/items` — identical

Request: Content-Type `application/json`, body `{"itemId":"a1","unitPrice":99.99}`

```
java: 201 application/json;charset=UTF-8
      {"id":"<oid1>","itemId":"a1","quantity":1,"unitPrice":99.99}
rust: 201 application/json;charset=UTF-8
      {"id":"<oid1>","itemId":"a1","quantity":1,"unitPrice":99.99}
```

### 5. `POST /carts/c1/items` — identical

Request: Content-Type `application/json`, body `{"itemId":"a1","unitPrice":99.99,"quantity":5}`

```
java: 201 application/json;charset=UTF-8
      {"id":"<oid1>","itemId":"a1","quantity":2,"unitPrice":99.99}
rust: 201 application/json;charset=UTF-8
      {"id":"<oid1>","itemId":"a1","quantity":2,"unitPrice":99.99}
```

### 6. `POST /carts/c1/items` — identical

Request: Content-Type `application/json`, body `{"itemId":"b2","quantity":"3","unitPrice":"1.5","extra":1}`

```
java: 201 application/json;charset=UTF-8
      {"id":"<oid2>","itemId":"b2","quantity":3,"unitPrice":1.5}
rust: 201 application/json;charset=UTF-8
      {"id":"<oid2>","itemId":"b2","quantity":3,"unitPrice":1.5}
```

### 7. `POST /carts/c1/items` — identical

Request: Content-Type `application/json`, body `{"itemId":"b3","quantity":2.7}`

```
java: 201 application/json;charset=UTF-8
      {"id":"<oid3>","itemId":"b3","quantity":2,"unitPrice":0.0}
rust: 201 application/json;charset=UTF-8
      {"id":"<oid3>","itemId":"b3","quantity":2,"unitPrice":0.0}
```

### 8. `POST /carts/c1/items` — identical

Request: Content-Type `application/json;charset=UTF-8`, body `{}`

```
java: 201 application/json;charset=UTF-8
      {"id":"<oid4>","itemId":"","quantity":1,"unitPrice":0.0}
rust: 201 application/json;charset=UTF-8
      {"id":"<oid4>","itemId":"","quantity":1,"unitPrice":0.0}
```

### 9. `POST /carts/c1/items` — identical

Request: Content-Type `application/json`, body `{"id":"abc","itemId":"b4"}`

```
java: 201 application/json;charset=UTF-8
      {"id":"abc","itemId":"b4","quantity":1,"unitPrice":0.0}
rust: 201 application/json;charset=UTF-8
      {"id":"abc","itemId":"b4","quantity":1,"unitPrice":0.0}
```

### 10. `POST /carts/c1/items` — identical

Request: Content-Type `application/json`, body `{"itemId":5,"quantity":null,"unitPrice":null}`

```
java: 201 application/json;charset=UTF-8
      {"id":"<oid5>","itemId":"5","quantity":0,"unitPrice":0.0}
rust: 201 application/json;charset=UTF-8
      {"id":"<oid5>","itemId":"5","quantity":0,"unitPrice":0.0}
```

### 11. `GET /carts/c1/items` — identical

```
java: 200 application/json;charset=UTF-8
      [{"id":"<oid1>","itemId":"a1","quantity":2,"unitPrice":99.99},{"id":"<oid2>","itemId":"b2","quantity":3,"unitPrice":1.5},{"id":"<oid3>","itemId":"b3","quantity":2,"unitPrice":0.0},{"id":"<oid4>","itemId":"","quantity":1,"unitPrice":0.0},{"id":"abc","itemId":"b4","quantity":1,"unitPrice":0.0},{"id":"<oid5>","itemId":"5","quantity":0,"unitPrice":0.0}]
rust: 200 application/json;charset=UTF-8
      [{"id":"<oid1>","itemId":"a1","quantity":2,"unitPrice":99.99},{"id":"<oid2>","itemId":"b2","quantity":3,"unitPrice":1.5},{"id":"<oid3>","itemId":"b3","quantity":2,"unitPrice":0.0},{"id":"<oid4>","itemId":"","quantity":1,"unitPrice":0.0},{"id":"abc","itemId":"b4","quantity":1,"unitPrice":0.0},{"id":"<oid5>","itemId":"5","quantity":0,"unitPrice":0.0}]
```

### 12. `GET /carts/c1/items/a1` — identical

```
java: 200 application/json;charset=UTF-8
      {"id":"<oid1>","itemId":"a1","quantity":2,"unitPrice":99.99}
rust: 200 application/json;charset=UTF-8
      {"id":"<oid1>","itemId":"a1","quantity":2,"unitPrice":99.99}
```

### 13. `GET /carts/c1/items/nope` — identical

```
java: 500 application/json;charset=UTF-8
      {"timestamp":0,"status":500,"error":"Internal Server Error","exception":"java.lang.IllegalArgumentException","message":"Cannot find item in cart","path":"/carts/c1/items/nope"}
rust: 500 application/json;charset=UTF-8
      {"timestamp":0,"status":500,"error":"Internal Server Error","exception":"java.lang.IllegalArgumentException","message":"Cannot find item in cart","path":"/carts/c1/items/nope"}
```

### 14. `PATCH /carts/c1/items` — identical

Request: Content-Type `application/json`, body `{"itemId":"a1","quantity":7,"unitPrice":1}`

```
java: 202 -
      (empty)
rust: 202 -
      (empty)
```

### 15. `PATCH /carts/c1/items` — identical

Request: Content-Type `application/json`, body `{"itemId":"zz","quantity":7}`

```
java: 500 application/json;charset=UTF-8
      {"timestamp":0,"status":500,"error":"Internal Server Error","exception":"java.lang.IllegalArgumentException","message":"Cannot find item in cart","path":"/carts/c1/items"}
rust: 500 application/json;charset=UTF-8
      {"timestamp":0,"status":500,"error":"Internal Server Error","exception":"java.lang.IllegalArgumentException","message":"Cannot find item in cart","path":"/carts/c1/items"}
```

### 16. `GET /carts/c1/items/a1` — identical

```
java: 200 application/json;charset=UTF-8
      {"id":"<oid1>","itemId":"a1","quantity":7,"unitPrice":99.99}
rust: 200 application/json;charset=UTF-8
      {"id":"<oid1>","itemId":"a1","quantity":7,"unitPrice":99.99}
```

### 17. `POST /carts/c1/items` — identical

Request: Content-Type `text/plain`, body `{"itemId":"x"}`

```
java: 415 application/json;charset=UTF-8
      {"timestamp":0,"status":415,"error":"Unsupported Media Type","exception":"org.springframework.web.HttpMediaTypeNotSupportedException","message":"Content type 'text/plain' not supported","path":"/carts/c1/items"}
rust: 415 application/json;charset=UTF-8
      {"timestamp":0,"status":415,"error":"Unsupported Media Type","exception":"org.springframework.web.HttpMediaTypeNotSupportedException","message":"Content type 'text/plain' not supported","path":"/carts/c1/items"}
```

### 18. `POST /carts/c1/items` — identical

Request: Content-Type `None`, body `{"itemId":"x"}`

```
java: 415 application/json;charset=UTF-8
      {"timestamp":0,"status":415,"error":"Unsupported Media Type","exception":"org.springframework.web.HttpMediaTypeNotSupportedException","message":"Content type 'null' not supported","path":"/carts/c1/items"}
rust: 415 application/json;charset=UTF-8
      {"timestamp":0,"status":415,"error":"Unsupported Media Type","exception":"org.springframework.web.HttpMediaTypeNotSupportedException","message":"Content type 'null' not supported","path":"/carts/c1/items"}
```

### 19. `POST /carts/c1/items` — same shape (error message text differs)

Request: Content-Type `application/json`, body `{bad`

```
java: 400 application/json;charset=UTF-8
      {"timestamp":0,"status":400,"error":"Bad Request","exception":"org.springframework.http.converter.HttpMessageNotReadableException","message":"Could not read document: Unexpected character ('b' (code 98)): was expecting double-quote to start field name\n at [Source: <stream>; line: 1, column: 3]; nested exception is com.fasterxml.jackson.core.JsonParseException: Unexpected character ('b' (code 98)): was expecting double-quote to start field name\n at [Source: <stream>; line: 1, column: 3]","path":"/carts/c1/items"}
rust: 400 application/json;charset=UTF-8
      {"timestamp":0,"status":400,"error":"Bad Request","exception":"org.springframework.http.converter.HttpMessageNotReadableException","message":"Could not read document: key must be a string at line 1 column 2","path":"/carts/c1/items"}
```

### 20. `POST /carts/c1/items` — identical

Request: Content-Type `application/json`, body ``

```
java: 400 application/json;charset=UTF-8
      {"timestamp":0,"status":400,"error":"Bad Request","exception":"org.springframework.http.converter.HttpMessageNotReadableException","message":"Required request body is missing: public works.weave.socks.cart.entities.Item works.weave.socks.cart.controllers.ItemsController.addToCart(java.lang.String,works.weave.socks.cart.entities.Item)","path":"/carts/c1/items"}
rust: 400 application/json;charset=UTF-8
      {"timestamp":0,"status":400,"error":"Bad Request","exception":"org.springframework.http.converter.HttpMessageNotReadableException","message":"Required request body is missing: public works.weave.socks.cart.entities.Item works.weave.socks.cart.controllers.ItemsController.addToCart(java.lang.String,works.weave.socks.cart.entities.Item)","path":"/carts/c1/items"}
```

### 21. `POST /carts/c1/items` — same shape (error message text differs)

Request: Content-Type `application/json`, body `[]`

```
java: 400 application/json;charset=UTF-8
      {"timestamp":0,"status":400,"error":"Bad Request","exception":"org.springframework.http.converter.HttpMessageNotReadableException","message":"Could not read document: Can not deserialize instance of works.weave.socks.cart.entities.Item out of START_ARRAY token\n at [Source: <stream>; line: 1, column: 1]; nested exception is com.fasterxml.jackson.databind.JsonMappingException: Can not deserialize instance of works.weave.socks.cart.entities.Item out of START_ARRAY token\n at [Source: <stream>; line: 1, column: 1]","path":"/carts/c1/items"}
rust: 400 application/json;charset=UTF-8
      {"timestamp":0,"status":400,"error":"Bad Request","exception":"org.springframework.http.converter.HttpMessageNotReadableException","message":"Could not read document: Can not deserialize instance of works.weave.socks.cart.entities.Item out of START_ARRAY token","path":"/carts/c1/items"}
```

### 22. `POST /carts/c1/items` — same shape (error message text differs)

Request: Content-Type `application/json`, body `{"quantity":true}`

```
java: 400 application/json;charset=UTF-8
      {"timestamp":0,"status":400,"error":"Bad Request","exception":"org.springframework.http.converter.HttpMessageNotReadableException","message":"Could not read document: Can not deserialize instance of int out of VALUE_TRUE token\n at [Source: <stream>; line: 1, column: 13] (through reference chain: works.weave.socks.cart.entities.Item[\"quantity\"]); nested exception is com.fasterxml.jackson.databind.JsonMappingException: Can not deserialize instance of int out of VALUE_TRUE token\n at [Source: <stream>; line: 1, column: 13] (through reference chain: works.weave.socks.cart.entities.Item[\"quantity\"])","path":"/carts/c1/items"}
rust: 400 application/json;charset=UTF-8
      {"timestamp":0,"status":400,"error":"Bad Request","exception":"org.springframework.http.converter.HttpMessageNotReadableException","message":"Could not read document: Can not deserialize instance of int out of VALUE_TRUE token (through reference chain: works.weave.socks.cart.entities.Item[\"quantity\"])","path":"/carts/c1/items"}
```

### 23. `POST /carts/c1/items` — identical

Request: Content-Type `application/json`, body `{"itemId":null}`

```
java: 500 application/json;charset=UTF-8
      {"timestamp":0,"status":500,"error":"Internal Server Error","exception":"javax.validation.ConstraintViolationException","message":"No message available","path":"/carts/c1/items"}
rust: 500 application/json;charset=UTF-8
      {"timestamp":0,"status":500,"error":"Internal Server Error","exception":"javax.validation.ConstraintViolationException","message":"No message available","path":"/carts/c1/items"}
```

### 24. `PATCH /carts/c1/items` — identical

Request: Content-Type `text/plain`, body `{}`

```
java: 415 application/json;charset=UTF-8
      {"timestamp":0,"status":415,"error":"Unsupported Media Type","exception":"org.springframework.web.HttpMediaTypeNotSupportedException","message":"Content type 'text/plain' not supported","path":"/carts/c1/items"}
rust: 415 application/json;charset=UTF-8
      {"timestamp":0,"status":415,"error":"Unsupported Media Type","exception":"org.springframework.web.HttpMediaTypeNotSupportedException","message":"Content type 'text/plain' not supported","path":"/carts/c1/items"}
```

### 25. `DELETE /carts/c1/items/b2` — identical

```
java: 202 -
      (empty)
rust: 202 -
      (empty)
```

### 26. `DELETE /carts/c1/items/nope` — identical

```
java: 500 application/json;charset=UTF-8
      {"timestamp":0,"status":500,"error":"Internal Server Error","exception":"java.lang.IllegalArgumentException","message":"Cannot find item in cart","path":"/carts/c1/items/nope"}
rust: 500 application/json;charset=UTF-8
      {"timestamp":0,"status":500,"error":"Internal Server Error","exception":"java.lang.IllegalArgumentException","message":"Cannot find item in cart","path":"/carts/c1/items/nope"}
```

### 27. `GET /carts/c1/items` — identical

```
java: 200 application/json;charset=UTF-8
      [{"id":"<oid1>","itemId":"a1","quantity":7,"unitPrice":99.99},{"id":"<oid3>","itemId":"b3","quantity":2,"unitPrice":0.0},{"id":"<oid4>","itemId":"","quantity":1,"unitPrice":0.0},{"id":"abc","itemId":"b4","quantity":1,"unitPrice":0.0},{"id":"<oid5>","itemId":"5","quantity":0,"unitPrice":0.0}]
rust: 200 application/json;charset=UTF-8
      [{"id":"<oid1>","itemId":"a1","quantity":7,"unitPrice":99.99},{"id":"<oid3>","itemId":"b3","quantity":2,"unitPrice":0.0},{"id":"<oid4>","itemId":"","quantity":1,"unitPrice":0.0},{"id":"abc","itemId":"b4","quantity":1,"unitPrice":0.0},{"id":"<oid5>","itemId":"5","quantity":0,"unitPrice":0.0}]
```

### 28. `GET /carts/c1/merge` — identical

```
java: 400 application/json;charset=UTF-8
      {"timestamp":0,"status":400,"error":"Bad Request","exception":"org.springframework.web.bind.MissingServletRequestParameterException","message":"Required String parameter 'sessionId' is not present","path":"/carts/c1/merge"}
rust: 400 application/json;charset=UTF-8
      {"timestamp":0,"status":400,"error":"Bad Request","exception":"org.springframework.web.bind.MissingServletRequestParameterException","message":"Required String parameter 'sessionId' is not present","path":"/carts/c1/merge"}
```

### 29. `POST /carts/sess1/items` — identical

Request: Content-Type `application/json`, body `{"itemId":"a1","unitPrice":2}`

```
java: 201 application/json;charset=UTF-8
      {"id":"<oid6>","itemId":"a1","quantity":1,"unitPrice":2.0}
rust: 201 application/json;charset=UTF-8
      {"id":"<oid6>","itemId":"a1","quantity":1,"unitPrice":2.0}
```

### 30. `POST /carts/sess1/items` — identical

Request: Content-Type `application/json`, body `{"itemId":"s2","unitPrice":2}`

```
java: 201 application/json;charset=UTF-8
      {"id":"<oid7>","itemId":"s2","quantity":1,"unitPrice":2.0}
rust: 201 application/json;charset=UTF-8
      {"id":"<oid7>","itemId":"s2","quantity":1,"unitPrice":2.0}
```

### 31. `GET /carts/c1/merge?sessionId=sess1` — identical

```
java: 202 -
      (empty)
rust: 202 -
      (empty)
```

### 32. `GET /carts/c1/items` — identical

```
java: 200 application/json;charset=UTF-8
      [{"id":"<oid1>","itemId":"a1","quantity":7,"unitPrice":99.99},{"id":"<oid3>","itemId":"b3","quantity":2,"unitPrice":0.0},{"id":"<oid4>","itemId":"","quantity":1,"unitPrice":0.0},{"id":"abc","itemId":"b4","quantity":1,"unitPrice":0.0},{"id":"<oid5>","itemId":"5","quantity":0,"unitPrice":0.0},{"id":"<oid6>","itemId":"a1","quantity":1,"unitPrice":2.0},{"id":"<oid7>","itemId":"s2","quantity":1,"unitPrice":2.0}]
rust: 200 application/json;charset=UTF-8
      [{"id":"<oid1>","itemId":"a1","quantity":7,"unitPrice":99.99},{"id":"<oid3>","itemId":"b3","quantity":2,"unitPrice":0.0},{"id":"<oid4>","itemId":"","quantity":1,"unitPrice":0.0},{"id":"abc","itemId":"b4","quantity":1,"unitPrice":0.0},{"id":"<oid5>","itemId":"5","quantity":0,"unitPrice":0.0},{"id":"<oid6>","itemId":"a1","quantity":1,"unitPrice":2.0},{"id":"<oid7>","itemId":"s2","quantity":1,"unitPrice":2.0}]
```

### 33. `GET /carts/sess1/items` — identical

```
java: 200 application/json;charset=UTF-8
      []
rust: 200 application/json;charset=UTF-8
      []
```

### 34. `GET /carts/c1/merge?sessionId=never-existed` — identical

```
java: 202 -
      (empty)
rust: 202 -
      (empty)
```

### 35. `GET /carts/fresh-customer/merge?sessionId=empty-session` — identical

```
java: 202 -
      (empty)
rust: 202 -
      (empty)
```

### 36. `GET /carts/c1/` — identical

```
java: 200 application/json;charset=UTF-8
      {"customerId":"c1"}
rust: 200 application/json;charset=UTF-8
      {"customerId":"c1"}
```

### 37. `GET /carts/c1.json` — identical

```
java: 200 application/json;charset=UTF-8
      {"customerId":"c1"}
rust: 200 application/json;charset=UTF-8
      {"customerId":"c1"}
```

### 38. `GET /carts/a.b.c` — identical

```
java: 200 application/json;charset=UTF-8
      {"customerId":"a.b"}
rust: 200 application/json;charset=UTF-8
      {"customerId":"a.b"}
```

### 39. `GET /carts/a.b/items` — identical

```
java: 200 application/json;charset=UTF-8
      []
rust: 200 application/json;charset=UTF-8
      []
```

### 40. `GET /carts/c1/items/` — identical

```
java: 200 application/json;charset=UTF-8
      [{"id":"<oid1>","itemId":"a1","quantity":7,"unitPrice":99.99},{"id":"<oid3>","itemId":"b3","quantity":2,"unitPrice":0.0},{"id":"<oid4>","itemId":"","quantity":1,"unitPrice":0.0},{"id":"abc","itemId":"b4","quantity":1,"unitPrice":0.0},{"id":"<oid5>","itemId":"5","quantity":0,"unitPrice":0.0},{"id":"<oid6>","itemId":"a1","quantity":1,"unitPrice":2.0},{"id":"<oid7>","itemId":"s2","quantity":1,"unitPrice":2.0}]
rust: 200 application/json;charset=UTF-8
      [{"id":"<oid1>","itemId":"a1","quantity":7,"unitPrice":99.99},{"id":"<oid3>","itemId":"b3","quantity":2,"unitPrice":0.0},{"id":"<oid4>","itemId":"","quantity":1,"unitPrice":0.0},{"id":"abc","itemId":"b4","quantity":1,"unitPrice":0.0},{"id":"<oid5>","itemId":"5","quantity":0,"unitPrice":0.0},{"id":"<oid6>","itemId":"a1","quantity":1,"unitPrice":2.0},{"id":"<oid7>","itemId":"s2","quantity":1,"unitPrice":2.0}]
```

### 41. `GET /carts/579f21ae98684924944651bf/items` — identical

```
java: 200 application/json;charset=UTF-8
      []
rust: 200 application/json;charset=UTF-8
      []
```

### 42. `DELETE /carts/c1` — identical

```
java: 202 -
      (empty)
rust: 202 -
      (empty)
```

### 43. `GET /carts/c1/items` — identical

```
java: 200 application/json;charset=UTF-8
      []
rust: 200 application/json;charset=UTF-8
      []
```

### 44. `DELETE /carts/never` — identical

```
java: 202 -
      (empty)
rust: 202 -
      (empty)
```

### 45. `GET /nothing` — identical

```
java: 404 application/hal+json;charset=UTF-8
      {"timestamp":0,"status":404,"error":"Not Found","message":"No message available","path":"/nothing"}
rust: 404 application/hal+json;charset=UTF-8
      {"timestamp":0,"status":404,"error":"Not Found","message":"No message available","path":"/nothing"}
```

### 46. `GET /carts` — identical

```
java: 404 application/hal+json;charset=UTF-8
      {"timestamp":0,"status":404,"error":"Not Found","message":"No message available","path":"/carts"}
rust: 404 application/hal+json;charset=UTF-8
      {"timestamp":0,"status":404,"error":"Not Found","message":"No message available","path":"/carts"}
```

### 47. `PUT /carts/c1` — identical

```
java: 405 application/json;charset=UTF-8
      {"timestamp":0,"status":405,"error":"Method Not Allowed","exception":"org.springframework.web.HttpRequestMethodNotSupportedException","message":"Request method 'PUT' not supported","path":"/carts/c1"}
rust: 405 application/json;charset=UTF-8
      {"timestamp":0,"status":405,"error":"Method Not Allowed","exception":"org.springframework.web.HttpRequestMethodNotSupportedException","message":"Request method 'PUT' not supported","path":"/carts/c1"}
```

### 48. `POST /carts/c1` — identical

```
java: 405 application/json;charset=UTF-8
      {"timestamp":0,"status":405,"error":"Method Not Allowed","exception":"org.springframework.web.HttpRequestMethodNotSupportedException","message":"Request method 'POST' not supported","path":"/carts/c1"}
rust: 405 application/json;charset=UTF-8
      {"timestamp":0,"status":405,"error":"Method Not Allowed","exception":"org.springframework.web.HttpRequestMethodNotSupportedException","message":"Request method 'POST' not supported","path":"/carts/c1"}
```

### 49. `PUT /carts/c1/items/a1` — identical

```
java: 405 application/json;charset=UTF-8
      {"timestamp":0,"status":405,"error":"Method Not Allowed","exception":"org.springframework.web.HttpRequestMethodNotSupportedException","message":"Request method 'PUT' not supported","path":"/carts/c1/items/a1"}
rust: 405 application/json;charset=UTF-8
      {"timestamp":0,"status":405,"error":"Method Not Allowed","exception":"org.springframework.web.HttpRequestMethodNotSupportedException","message":"Request method 'PUT' not supported","path":"/carts/c1/items/a1"}
```

### 50. `HEAD /carts/c1` — identical

```
java: 200 application/json;charset=UTF-8
      (empty)
rust: 200 application/json;charset=UTF-8
      (empty)
```

## Database contents after the comparison run

`db.<collection>.find()` on each service's database, ObjectIds normalised, then diffed:

```
RESULT: identical after ObjectId normalisation
```

Rust-written documents:

```
== cart
{ "_id" : ObjectId(<oid1>), "_class" : "works.weave.socks.cart.entities.Cart", "customerId" : "sess1", "items" : [ ] }
{ "_id" : ObjectId(<oid2>), "_class" : "works.weave.socks.cart.entities.Cart", "customerId" : "a.b", "items" : [ ] }
{ "_id" : ObjectId(<oid3>), "_class" : "works.weave.socks.cart.entities.Cart", "customerId" : "579f21ae98684924944651bf", "items" : [ ] }
{ "_id" : ObjectId(<oid4>), "_class" : "works.weave.socks.cart.entities.Cart", "customerId" : "c1", "items" : [ ] }
== item
{ "_id" : ObjectId(<oid5>), "_class" : "works.weave.socks.cart.entities.Item", "itemId" : "a1", "quantity" : 7, "unitPrice" : 99.98999786376953 }
{ "_id" : ObjectId(<oid6>), "_class" : "works.weave.socks.cart.entities.Item", "itemId" : "b3", "quantity" : 2, "unitPrice" : 0 }
{ "_id" : ObjectId(<oid7>), "_class" : "works.weave.socks.cart.entities.Item", "itemId" : "", "quantity" : 1, "unitPrice" : 0 }
{ "_id" : "abc", "_class" : "works.weave.socks.cart.entities.Item", "itemId" : "b4", "quantity" : 1, "unitPrice" : 0 }
{ "_id" : ObjectId(<oid8>), "_class" : "works.weave.socks.cart.entities.Item", "itemId" : "5", "quantity" : 0, "unitPrice" : 0 }
{ "_id" : ObjectId(<oid9>), "_class" : "works.weave.socks.cart.entities.Item", "itemId" : "a1", "quantity" : 1, "unitPrice" : 2 }
{ "_id" : ObjectId(<oid10>), "_class" : "works.weave.socks.cart.entities.Item", "itemId" : "s2", "quantity" : 1, "unitPrice" : 2 }
```

## Java and Rust sharing one database

Java on port 18181, Rust on port 18183, both on `carts-test-mongo`:

```
## Java writes, Rust reads
$ [java] curl -XPOST -H Content-Type: application/json -d {"itemId":"sock-1","unitPrice":12.5} http://localhost:18181/carts/x1/items
{"id":"6b0b79380698c40007e19fa3","itemId":"sock-1","quantity":1,"unitPrice":12.5}  -> 201

$ [java] curl -XPOST -H Content-Type: application/json -d {"itemId":"sock-2","unitPrice":7.99,"quantity":3} http://localhost:18181/carts/x1/items
{"id":"6b0b79380698c40007e19fa4","itemId":"sock-2","quantity":3,"unitPrice":7.99}  -> 201

$ [java] curl http://localhost:18181/carts/x1/items
[{"id":"6b0b79380698c40007e19fa3","itemId":"sock-1","quantity":1,"unitPrice":12.5},{"id":"6b0b79380698c40007e19fa4","itemId":"sock-2","quantity":3,"unitPrice":7.99}]  -> 200

$ [rust] curl http://localhost:18183/carts/x1/items
[{"id":"6b0b79380698c40007e19fa3","itemId":"sock-1","quantity":1,"unitPrice":12.5},{"id":"6b0b79380698c40007e19fa4","itemId":"sock-2","quantity":3,"unitPrice":7.99}]  -> 200

$ [rust] curl http://localhost:18183/carts/x1/items/sock-2
{"id":"6b0b79380698c40007e19fa4","itemId":"sock-2","quantity":3,"unitPrice":7.99}  -> 200

## Rust writes, Java reads
$ [rust] curl -XPOST -H Content-Type: application/json -d {"itemId":"sock-1","unitPrice":12.5} http://localhost:18183/carts/x1/items
{"id":"6b0b79380698c40007e19fa3","itemId":"sock-1","quantity":2,"unitPrice":12.5}  -> 201

$ [rust] curl -XPATCH -H Content-Type: application/json -d {"itemId":"sock-2","quantity":9} http://localhost:18183/carts/x1/items
  -> 202

$ [rust] curl -XPOST -H Content-Type: application/json -d {"itemId":"sock-3","unitPrice":99.99} http://localhost:18183/carts/x1/items
{"id":"6b0b7938f04facfce42392d7","itemId":"sock-3","quantity":1,"unitPrice":99.99}  -> 201

$ [java] curl http://localhost:18181/carts/x1/items
[{"id":"6b0b79380698c40007e19fa3","itemId":"sock-1","quantity":2,"unitPrice":12.5},{"id":"6b0b79380698c40007e19fa4","itemId":"sock-2","quantity":9,"unitPrice":7.99},{"id":"6b0b7938f04facfce42392d7","itemId":"sock-3","quantity":1,"unitPrice":99.99}]  -> 200

$ [rust] curl -XDELETE http://localhost:18183/carts/x1/items/sock-1
  -> 202

$ [java] curl http://localhost:18181/carts/x1/items
[{"id":"6b0b79380698c40007e19fa4","itemId":"sock-2","quantity":9,"unitPrice":7.99},{"id":"6b0b7938f04facfce42392d7","itemId":"sock-3","quantity":1,"unitPrice":99.99}]  -> 200

## Merge across implementations (session cart by Java, merged by Rust)
$ [java] curl -XPOST -H Content-Type: application/json -d {"itemId":"sock-4","unitPrice":1} http://localhost:18181/carts/anon-session/items
{"id":"6b0b79380698c40007e19fa6","itemId":"sock-4","quantity":1,"unitPrice":1.0}  -> 201

$ [rust] curl http://localhost:18183/carts/x1/merge?sessionId=anon-session
  -> 202

$ [java] curl http://localhost:18181/carts/x1/items
[{"id":"6b0b79380698c40007e19fa4","itemId":"sock-2","quantity":9,"unitPrice":7.99},{"id":"6b0b7938f04facfce42392d7","itemId":"sock-3","quantity":1,"unitPrice":99.99},{"id":"6b0b79380698c40007e19fa6","itemId":"sock-4","quantity":1,"unitPrice":1.0}]  -> 200

$ [java] curl http://localhost:18181/carts/anon-session/items
[]  -> 200

## Java deletes an item Rust added, Rust deletes the cart Java created
$ [java] curl -XDELETE http://localhost:18181/carts/x1/items/sock-3
  -> 202

$ [rust] curl http://localhost:18183/carts/x1/items
[{"id":"6b0b79380698c40007e19fa4","itemId":"sock-2","quantity":9,"unitPrice":7.99},{"id":"6b0b79380698c40007e19fa6","itemId":"sock-4","quantity":1,"unitPrice":1.0}]  -> 200

$ [rust] curl -XDELETE http://localhost:18183/carts/x1
  -> 202

$ [java] curl http://localhost:18181/carts/x1/items
[]  -> 200
```

## Rust image against MongoDB 7.0

```
$ (sockshop/carts:rust with MONGO_URI=mongodb://carts-test-mongo7:27017/data, mongo:7.0)
$ curl -s localhost:18184/health
{"health":[{"service":"carts","status":"OK","date":"2026-11-29T01:01:08.633Z"},{"service":"carts-db","status":"OK","date":"2026-11-29T01:01:08.633Z"}]}
$ curl -s -XPOST -H Content-Type:application/json -d {"itemId":"m7","unitPrice":3.5} localhost:18184/carts/u7/items
{"id":"6b0b7954203facdd6320470a","itemId":"m7","quantity":1,"unitPrice":3.5}
$ curl -s localhost:18184/carts/u7/items
[{"id":"6b0b7954203facdd6320470a","itemId":"m7","quantity":1,"unitPrice":3.5}]
```

## Metrics

```
### Java (weaveworksdemos/carts:0.4.8)
# HELP request_duration_seconds Request duration in seconds.
# TYPE request_duration_seconds histogram
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="0.005",} 0.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="0.01",} 1.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="0.025",} 1.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="0.05",} 1.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="0.075",} 1.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="0.1",} 1.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="0.25",} 2.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="0.5",} 2.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="0.75",} 2.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="1.0",} 2.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="2.5",} 2.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="5.0",} 2.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="7.5",} 2.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="10.0",} 2.0
request_duration_seconds_bucket{service="carts",method="GET",route="/health",status_code="200",le="+Inf",} 2.0
request_duration_seconds_count{service="carts",method="GET",route="/health",status_code="200",} 2.0
request_duration_seconds_count{service="carts",method="GET",route="/{repository}/{id}/",status_code="200",} 1.0
request_duration_seconds_count{service="carts",method="GET",route="/{repository}",status_code="404",} 2.0
request_duration_seconds_count{service="carts",method="GET",route="/{repository}/{id}/{property}",status_code="202",} 3.0
request_duration_seconds_count{service="carts",method="GET",route="/{repository}/{id}/{property}",status_code="200",} 8.0
request_duration_seconds_count{service="carts",method="DELETE",route="/{repository}/{id}/{property}/{propertyId}",status_code="202",} 1.0
request_duration_seconds_count{service="carts",method="GET",route="/{repository}/{id}.*",status_code="200",} 2.0

### Rust (sockshop/carts:rust)
# HELP request_duration_seconds Request duration in seconds.
# TYPE request_duration_seconds histogram
request_duration_seconds_count{method="DELETE",path="/carts/{customerId}",route="/carts/{customerId}",service="carts",status_code="202"} 2
request_duration_seconds_count{method="DELETE",path="/carts/{customerId}/items/{itemId}",route="/carts/{customerId}/items/{itemId}",service="carts",status_code="202"} 1
request_duration_seconds_count{method="DELETE",path="/carts/{customerId}/items/{itemId}",route="/carts/{customerId}/items/{itemId}",service="carts",status_code="500"} 1
request_duration_seconds_count{method="GET",path="/carts/{customerId}",route="/carts/{customerId}",service="carts",status_code="200"} 4
request_duration_seconds_count{method="GET",path="/carts/{customerId}/items",route="/carts/{customerId}/items",service="carts",status_code="200"} 9
request_duration_seconds_count{method="GET",path="/carts/{customerId}/items/{itemId}",route="/carts/{customerId}/items/{itemId}",service="carts",status_code="200"} 2
request_duration_seconds_count{method="GET",path="/carts/{customerId}/items/{itemId}",route="/carts/{customerId}/items/{itemId}",service="carts",status_code="500"} 1
request_duration_seconds_count{method="GET",path="/carts/{customerId}/merge",route="/carts/{customerId}/merge",service="carts",status_code="202"} 3
request_duration_seconds_count{method="GET",path="/carts/{customerId}/merge",route="/carts/{customerId}/merge",service="carts",status_code="400"} 1
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="0.005"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="0.01"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="0.025"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="0.05"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="0.075"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="0.1"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="0.25"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="0.5"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="0.75"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="1"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="2.5"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="5"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="7.5"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="10"} 2
request_duration_seconds_bucket{method="GET",path="/health",route="/health",service="carts",status_code="200",le="+Inf"} 2
request_duration_seconds_count{method="GET",path="/health",route="/health",service="carts",status_code="200"} 2
request_duration_seconds_count{method="HEAD",path="/carts/{customerId}",route="/carts/{customerId}",service="carts",status_code="200"} 1
request_duration_seconds_count{method="PATCH",path="/carts/{customerId}/items",route="/carts/{customerId}/items",service="carts",status_code="202"} 1
request_duration_seconds_count{method="PATCH",path="/carts/{customerId}/items",route="/carts/{customerId}/items",service="carts",status_code="415"} 1
request_duration_seconds_count{method="PATCH",path="/carts/{customerId}/items",route="/carts/{customerId}/items",service="carts",status_code="500"} 1
request_duration_seconds_count{method="POST",path="/carts/{customerId}/items",route="/carts/{customerId}/items",service="carts",status_code="201"} 9
request_duration_seconds_count{method="POST",path="/carts/{customerId}/items",route="/carts/{customerId}/items",service="carts",status_code="400"} 4
request_duration_seconds_count{method="POST",path="/carts/{customerId}/items",route="/carts/{customerId}/items",service="carts",status_code="415"} 2
request_duration_seconds_count{method="POST",path="/carts/{customerId}/items",route="/carts/{customerId}/items",service="carts",status_code="500"} 1

### Rust: all metric families
# TYPE process_cpu_seconds_total counter
# TYPE process_max_fds gauge
# TYPE process_open_fds gauge
# TYPE process_resident_memory_bytes gauge
# TYPE process_start_time_seconds gauge
# TYPE process_threads gauge
# TYPE process_virtual_memory_bytes gauge
# TYPE request_duration_seconds histogram
```

The Rust service records the same histogram name, `service`/`method`/`route`/
`status_code` labels and buckets as the Java image. It adds a `path` label (same
value as `route`), uses the real route templates instead of the Java image's
Spring Data REST patterns (`/{repository}/{id}/{property}`), and also
records 4xx/5xx responses of matched routes (the Java interceptor skipped
requests that threw).

## Container

```
$ docker images sockshop/carts:rust
IMAGE                 ID             DISK USAGE   CONTENT SIZE   EXTRA
sockshop/carts:rust   5ad719d3ed0d        128MB         32.3MB   U    
$ docker exec carts-test-rust id
uid=10001(myuser) gid=10001(mygroup) groups=10001(mygroup)
$ docker inspect (user / exposed ports / entrypoint)
User=10001:10001 ExposedPorts={"80/tcp":{}} Entrypoint=["/usr/local/bin/carts"] Env=["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin","SERVICE_USER=myuser","SERVICE_UID=10001","SERVICE_GROUP=mygroup","SERVICE_GID=10001","PORT=80","MONGO_HOST=carts-db","MONGO_DB=data","RUST_LOG=info"]
$ docker logs carts-test-rust (started with --read-only --cap-drop all --cap-add NET_BIND_SERVICE --sysctl net.ipv4.ip_unprivileged_port_start=1024)
2026-11-29T01:00:27.516097Z  INFO carts: carts listening addr=0.0.0.0:80 mongo=carts-test-mongo-r:27017 database=data
$ docker stats (memory)
carts-test-java 1.005GiB / 15.71GiB
carts-test-rust 1.969MiB / 15.71GiB
$ docker history sockshop/carts:rust | grep -c "proxy|secrets"
0
```

The proxy settings and CA bundle used for this build were passed as build
args / a build secret and do not appear in the image history (count 0 above).

Concurrency smoke test against `carts-test-rust`:

```
concurrency smoke: 20 threads x 100 x (POST+GET) = 4000 requests in 2.08s (1923 req/s), failures=0
```
