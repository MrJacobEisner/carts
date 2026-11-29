| # | Request | Status (java-ref / rust) | Body vs java-ref |
|---|---|---|---|
| 1 | `GET /health` | 200 / 200 | identical |
| 2 | `GET /carts/cmp-new-customer` | 200 / 200 | identical |
| 3 | `GET /carts/cmp-new-customer/items` | 200 / 200 | identical |
| 4 | `POST /carts/cmp-new-customer/items` | 201 / 201 | identical |
| 5 | `POST /carts/cmp-new-customer/items` | 201 / 201 | identical |
| 6 | `POST /carts/cmp-new-customer/items` | 201 / 201 | identical |
| 7 | `GET /carts/cmp-new-customer/items` | 200 / 200 | identical |
| 8 | `GET /carts/cmp-new-customer/items/a0a4f044-b040-410d-8ead-4de0446aec7e` | 200 / 200 | identical |
| 9 | `PATCH /carts/cmp-new-customer/items` | 202 / 202 | identical |
| 10 | `GET /carts/cmp-new-customer/items` | 200 / 200 | identical |
| 11 | `DELETE /carts/cmp-new-customer/items/808a2de1-1aaa-4c25-a9b9-6612e8f29a38` | 202 / 202 | identical |
| 12 | `GET /carts/cmp-new-customer/items` | 200 / 200 | identical |
| 13 | `POST /carts/zz-probe/items` | 201 / 201 | identical |
| 14 | `GET /carts/zz-probe/merge?sessionId=orders-rs-decline` | 202 / 202 | identical |
| 15 | `GET /carts/zz-probe/items` | 200 / 200 | identical |
| 16 | `GET /carts/orders-rs-decline/items` | 200 / 200 | identical |
| 17 | `POST /carts/cmp-new-customer/items` | 201 / 201 | identical |
| 18 | `POST /carts/cmp-new-customer/items` | 201 / 201 | identical |
| 19 | `GET /carts/cmp-new-customer/` | 200 / 200 | identical |
| 20 | `GET /carts/cmp-new-customer/items/nope` | 500 / 500 | identical |
| 21 | `PATCH /carts/cmp-new-customer/items` | 500 / 500 | identical |
| 22 | `DELETE /carts/cmp-new-customer/items/nope` | 500 / 500 | identical |
| 23 | `POST /carts/cmp-new-customer/items` | 415 / 415 | identical |
| 24 | `POST /carts/cmp-new-customer/items` | 400 / 400 | identical |
| 25 | `POST /carts/cmp-new-customer/items` | 400 / 400 | identical |
| 26 | `POST /carts/cmp-new-customer/items` | 500 / 500 | identical |
| 27 | `GET /carts/cmp-new-customer/merge` | 400 / 400 | identical |
| 28 | `PUT /carts/cmp-new-customer` | 405 / 405 | identical |
| 29 | `GET /no-such-route` | 404 / 404 | identical |
| 30 | `DELETE /carts/cmp-new-customer` | 202 / 202 | identical |
| 31 | `GET /carts/cmp-new-customer/items` | 200 / 200 | identical |

Requests: 31, differences: 0
