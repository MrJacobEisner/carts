# Sock Shop carts

The Rust service keeps shopper carts in MongoDB and serves the Sock Shop frontend and orders service. The shopping API includes cart creation and deletion, item creation and quantity updates, and guest cart merging.

## Build and run

```sh
docker build -t sock-shop-carts:test .
docker network create sock-shop
docker run -d --network sock-shop --name carts-db mongo:7.0
docker run --rm --network sock-shop -p 8081:80 sock-shop-carts:test
```

`PORT` (or `--port=...`) controls the listener. The container defaults to port 80 and `cargo run` defaults to 8081. `MONGODB_URI` defaults to `mongodb://carts-db:27017/data`; `DB` or `db` can override the default host.

For an existing deployment, restore a logical backup of the legacy `data` database onto the supported MongoDB version before switching the carts image. The service still uses the `cart` and `item` collections with their original ObjectIds and DBRefs. The integration test runs on MongoDB 7.0. Run a single carts replica with standalone MongoDB so each cart's multi-document mutations serialize within the service.

## Verify

```sh
./test/test.sh sock-shop-carts:test
curl http://localhost:8081/health
curl http://localhost:8081/metrics
```

The test uses the Sock Shop catalogue's Holy product and Java-compatible MongoDB records. It checks the shopping API, replays a merge, exercises concurrent requests to the same cart, and verifies that data survives a service restart. Set `CARTS_TEST_PRODUCT` to a catalogue JSON object with `id` and `price` to use a different product.

The [shopping API specification](api-spec/carts.json) lists the core cart mutations. The service reports its own status and MongoDB connectivity at `/health`. The Prometheus scrape endpoint is `/metrics`.
