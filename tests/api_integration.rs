//! Integration tests against a real MongoDB.
//!
//! Set `MONGODB_URI` (default `mongodb://127.0.0.1:27017/data`) and ensure
//! Mongo is reachable. Tests seed several customers/items (non-empty data).

use carts::app;
use carts::db::CartStore;
use carts::handlers::AppState;
use carts::models::Item;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

fn mongo_uri() -> String {
    std::env::var("MONGODB_URI").unwrap_or_else(|_| "mongodb://127.0.0.1:27017/data".into())
}

async fn setup() -> Option<axum::Router> {
    let store = match CartStore::connect(&mongo_uri()).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("skipping integration tests: cannot connect to mongo: {e}");
            return None;
        }
    };
    if !store.ping().await {
        eprintln!("skipping integration tests: mongo ping failed");
        return None;
    }
    Some(app(AppState { store }))
}

async fn body_json(res: axum::response::Response) -> Value {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

#[tokio::test]
async fn health_reports_carts_and_db() {
    let Some(app) = setup().await else { return };
    let res = app
        .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let json = body_json(res).await;
    let health = json["health"].as_array().expect("health array");
    assert_eq!(health.len(), 2);
    assert_eq!(health[0]["service"], "carts");
    assert_eq!(health[0]["status"], "OK");
    assert_eq!(health[1]["service"], "carts-db");
    assert_eq!(health[1]["status"], "OK");
    assert!(health[0]["date"].as_str().unwrap().contains('T'));
}

#[tokio::test]
async fn cart_lifecycle_with_seeded_items() {
    let Some(app) = setup().await else { return };
    let store = CartStore::connect(&mongo_uri()).await.unwrap();

    // Seed several customers with real catalogue-like item IDs.
    let seeds = [
        (
            "cust-alice",
            vec![
                Item::new("03fef6ac-1896-4ce8-bd69-b798f85c6e0b".into(), 2, 99.99),
                Item::new("819e1fbf-8b7e-4f6d-811f-693534916a8b".into(), 1, 17.15),
            ],
        ),
        (
            "cust-bob",
            vec![Item::new("zzz4f044-b040-410d-8ead-4de0446aec7e".into(), 3, 15.0)],
        ),
        (
            "cust-carol",
            vec![
                Item::new("3395a43e-2d88-40d9-b920-9c0b0b0b0b0b".into(), 1, 10.0),
                Item::new("a0a4f044-b040-410d-8ead-4de0446aec7e".into(), 4, 20.5),
            ],
        ),
    ];
    for (cid, items) in &seeds {
        store.delete(cid).await.ok();
        store.seed_cart(cid, items.clone()).await.unwrap();
    }

    // GET seeded cart includes items
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/carts/cust-alice")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let cart = body_json(res).await;
    assert_eq!(cart["customerId"], "cust-alice");
    assert_eq!(cart["items"].as_array().unwrap().len(), 2);

    // List items
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/carts/cust-alice/items")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let items = body_json(res).await;
    assert_eq!(items.as_array().unwrap().len(), 2);

    // GET one item by catalogue itemId
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/carts/cust-alice/items/03fef6ac-1896-4ce8-bd69-b798f85c6e0b")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let item = body_json(res).await;
    assert_eq!(item["quantity"], 2);

    // POST increments existing
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/carts/cust-alice/items")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "itemId": "03fef6ac-1896-4ce8-bd69-b798f85c6e0b",
                        "quantity": 1,
                        "unitPrice": 99.99
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let item = body_json(res).await;
    assert_eq!(item["quantity"], 3);

    // POST new item
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/carts/cust-bob/items")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "itemId": "new-sock-sku",
                        "quantity": 5,
                        "unitPrice": 7.25
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);

    // PATCH quantity + price
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri("/carts/cust-bob/items")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "itemId": "zzz4f044-b040-410d-8ead-4de0446aec7e",
                        "quantity": 9,
                        "unitPrice": 11.0
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::ACCEPTED);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/carts/cust-bob/items/zzz4f044-b040-410d-8ead-4de0446aec7e")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let item = body_json(res).await;
    assert_eq!(item["quantity"], 9);
    assert_eq!(item["unitPrice"], 11.0);

    // Merge session into customer
    store.delete("session-merge").await.ok();
    store
        .seed_cart(
            "session-merge",
            vec![Item::new("merged-item".into(), 1, 3.5)],
        )
        .await
        .unwrap();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/carts/cust-carol/merge?sessionId=session-merge")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::ACCEPTED);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/carts/cust-carol/items")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let items = body_json(res).await;
    assert!(items.as_array().unwrap().len() >= 3);

    // DELETE item
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/carts/cust-carol/items/merged-item")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::ACCEPTED);

    // DELETE cart
    let res = app
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/carts/cust-alice")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::ACCEPTED);
}

#[tokio::test]
async fn metrics_endpoint_exposes_prometheus_text() {
    let Some(app) = setup().await else { return };
    // Generate a request so histogram may appear after middleware
    let _ = app
        .clone()
        .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();

    let res = app
        .oneshot(Request::builder().uri("/metrics").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        text.contains("http_request_duration_seconds") || text.contains("# HELP"),
        "unexpected metrics body: {text}"
    );
}
