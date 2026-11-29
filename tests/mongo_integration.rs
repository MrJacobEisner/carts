//! Integration tests against a real MongoDB.
//!
//! Skipped unless `MONGO_TEST_URI` is set, e.g.
//!
//! ```sh
//! docker run -d --name carts-test-mongo -p 18117:27017 mongo:3.4
//! MONGO_TEST_URI=mongodb://127.0.0.1:18117 cargo test --test mongo_integration
//! ```
//!
//! Every test uses its own throwaway database, dropped afterwards.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use bson::oid::ObjectId;
use bson::{Bson, Document, doc};
use carts::http::{AppState, app};
use carts::metrics::Metrics;
use carts::model::{CART_CLASS, ITEM_CLASS};
use carts::mongo::{Client, MongoConfig};
use carts::repo::{MongoRepository, Repository};
use carts::service::CartService;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn test_uri() -> Option<String> {
    match std::env::var("MONGO_TEST_URI") {
        Ok(u) if !u.is_empty() => Some(u),
        _ => {
            eprintln!("MONGO_TEST_URI not set; skipping MongoDB integration test");
            None
        }
    }
}

struct Ctx {
    state: AppState,
    raw: Client,
}

impl Ctx {
    fn new(uri: &str) -> Ctx {
        let db = format!(
            "carts_it_{}_{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let mut config = MongoConfig::from_uri(uri, &db).unwrap();
        config.database = db;
        let repo = MongoRepository::new(Client::new(config.clone()));
        Ctx {
            state: AppState {
                service: CartService::new(Arc::new(repo)),
                metrics: Metrics::new(),
            },
            raw: Client::new(config),
        }
    }

    async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, String) {
        let mut b = Request::builder().method(method).uri(uri);
        let body = match body {
            Some(v) => {
                b = b.header(header::CONTENT_TYPE, "application/json");
                Body::from(v.to_string())
            }
            None => Body::empty(),
        };
        let resp = app(self.state.clone())
            .oneshot(b.body(body).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    async fn json(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (s, b) = self.call(method, uri, body).await;
        (s, serde_json::from_str(&b).unwrap_or(Value::Null))
    }

    async fn docs(&self, coll: &str, filter: Document) -> Vec<Document> {
        self.raw.find(coll, filter, None).await.unwrap()
    }

    async fn drop(self) {
        let _ = self.raw.run_command(doc! {"dropDatabase": 1}).await;
    }
}

#[tokio::test]
async fn full_flow_and_document_schema() {
    let Some(uri) = test_uri() else { return };
    let c = Ctx::new(&uri);

    let (s, v) = c.json("GET", "/carts/c1", None).await;
    assert_eq!((s, v), (StatusCode::OK, json!({"customerId": "c1"})));

    let carts = c.docs("cart", doc! {}).await;
    assert_eq!(carts.len(), 1);
    let cart = &carts[0];
    assert!(matches!(cart.get("_id"), Some(Bson::ObjectId(_))));
    assert_eq!(cart.get_str("_class").unwrap(), CART_CLASS);
    assert_eq!(cart.get_str("customerId").unwrap(), "c1");
    assert_eq!(cart.get_array("items").unwrap().len(), 0);
    let keys: Vec<_> = cart.keys().cloned().collect();
    assert_eq!(keys, ["_id", "_class", "customerId", "items"]);

    let (s, item) = c
        .json(
            "POST",
            "/carts/c1/items",
            Some(json!({"itemId": "a1", "unitPrice": 99.99})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    let id = item["id"].as_str().unwrap().to_string();
    assert_eq!(
        item,
        json!({"id": id, "itemId": "a1", "quantity": 1, "unitPrice": 99.99})
    );

    // stored like Spring Data did
    let items = c.docs("item", doc! {}).await;
    assert_eq!(items.len(), 1);
    let it = &items[0];
    assert_eq!(it.get_object_id("_id").unwrap().to_hex(), id);
    assert_eq!(it.get_str("_class").unwrap(), ITEM_CLASS);
    assert_eq!(it.get_str("itemId").unwrap(), "a1");
    assert_eq!(it.get_i32("quantity").unwrap(), 1);
    assert_eq!(it.get_f64("unitPrice").unwrap(), 99.98999786376953);
    let cart = &c.docs("cart", doc! {"customerId": "c1"}).await[0];
    let refs = cart.get_array("items").unwrap();
    assert_eq!(refs.len(), 1);
    let r = refs[0].as_document().unwrap();
    assert_eq!(r.get_str("$ref").unwrap(), "item");
    assert_eq!(r.get_object_id("$id").unwrap().to_hex(), id);

    // increment, patch, get
    let (_, v) = c
        .json("POST", "/carts/c1/items", Some(json!({"itemId": "a1"})))
        .await;
    assert_eq!(v["quantity"], 2);
    let (s, _) = c
        .call(
            "PATCH",
            "/carts/c1/items",
            Some(json!({"itemId": "a1", "quantity": 9})),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let (s, v) = c.json("GET", "/carts/c1/items/a1", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v,
        json!({"id": id, "itemId": "a1", "quantity": 9, "unitPrice": 99.99})
    );

    // explicit string id
    let (_, v) = c
        .json(
            "POST",
            "/carts/c1/items",
            Some(json!({"id": "abc", "itemId": "b"})),
        )
        .await;
    assert_eq!(v["id"], "abc");
    assert_eq!(c.docs("item", doc! {"_id": "abc"}).await.len(), 1);

    let (_, v) = c.json("GET", "/carts/c1/items", None).await;
    let ids: Vec<_> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["itemId"].clone())
        .collect();
    assert_eq!(ids, [json!("a1"), json!("b")]);

    // remove: reference and item document both go
    let (s, _) = c.call("DELETE", "/carts/c1/items/a1", None).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    assert_eq!(c.docs("item", doc! {"itemId": "a1"}).await.len(), 0);
    let cart = &c.docs("cart", doc! {"customerId": "c1"}).await[0];
    assert_eq!(cart.get_array("items").unwrap().len(), 1);
    let (s, _) = c.call("GET", "/carts/c1/items/a1", None).await;
    assert_eq!(s, StatusCode::INTERNAL_SERVER_ERROR);

    // delete cart leaves item documents
    let (s, _) = c.call("DELETE", "/carts/c1", None).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    assert_eq!(c.docs("cart", doc! {}).await.len(), 0);
    assert_eq!(c.docs("item", doc! {}).await.len(), 1);

    c.drop().await;
}

#[tokio::test]
async fn reads_documents_written_by_java() {
    let Some(uri) = test_uri() else { return };
    let c = Ctx::new(&uri);
    let oid = |s: &str| ObjectId::parse_str(s).unwrap();
    // Fixtures from api-spec/hooks.js: one live and one dangling reference.
    c.raw
        .insert_one(
            "cart",
            doc! {
                "_id": oid("579f21de98689ebf2bf1cd2f"),
                "_class": "works.weave.socks.cart.entities.Cart",
                "customerId": "579f21ae98684924944651bf",
                "items": [
                    {"$ref": "item", "$id": oid("579f227698689ebf2bf1cd31")},
                    {"$ref": "item", "$id": oid("579f22ac98689ebf2bf1cd32")},
                ],
            },
        )
        .await
        .unwrap();
    c.raw
        .insert_one(
            "item",
            doc! {
                "_id": oid("579f227698689ebf2bf1cd31"),
                "_class": "works.weave.socks.cart.entities.Item",
                "itemId": "819e1fbf-8b7e-4f6d-811f-693534916a8b",
                "quantity": 20,
                "unitPrice": 99.0,
            },
        )
        .await
        .unwrap();

    let (s, body) = c
        .call("GET", "/carts/579f21ae98684924944651bf/items", None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        body,
        r#"[{"id":"579f227698689ebf2bf1cd31","itemId":"819e1fbf-8b7e-4f6d-811f-693534916a8b","quantity":20,"unitPrice":99.0},null]"#
    );

    // posting the existing item increments it in place
    let (s, v) = c
        .json(
            "POST",
            "/carts/579f21ae98684924944651bf/items",
            Some(json!({"itemId": "819e1fbf-8b7e-4f6d-811f-693534916a8b", "quantity": 20, "unitPrice": 99.0})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(v["quantity"], 21);
    let it = &c
        .docs("item", doc! {"_id": oid("579f227698689ebf2bf1cd31")})
        .await[0];
    assert_eq!(it.get_i32("quantity").unwrap(), 21);
    assert_eq!(it.get_str("_class").unwrap(), ITEM_CLASS);
    c.drop().await;
}

#[tokio::test]
async fn merge_moves_session_items() {
    let Some(uri) = test_uri() else { return };
    let c = Ctx::new(&uri);
    c.call(
        "POST",
        "/carts/cust/items",
        Some(json!({"itemId": "a", "quantity": 3})),
    )
    .await;
    c.call("POST", "/carts/sess/items", Some(json!({"itemId": "a"})))
        .await;
    c.call(
        "POST",
        "/carts/sess/items",
        Some(json!({"itemId": "s", "unitPrice": 2.5})),
    )
    .await;
    let (s, _) = c
        .call("GET", "/carts/cust/merge?sessionId=sess", None)
        .await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let (_, v) = c.json("GET", "/carts/cust/items", None).await;
    let got: Vec<_> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            (
                i["itemId"].as_str().unwrap().to_string(),
                i["quantity"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(got, [("a".into(), 3), ("a".into(), 1), ("s".into(), 1)]);
    assert_eq!(c.docs("cart", doc! {"customerId": "sess"}).await.len(), 0);
    assert_eq!(c.docs("item", doc! {}).await.len(), 3);
    c.drop().await;
}

#[tokio::test]
async fn large_carts_use_get_more() {
    let Some(uri) = test_uri() else { return };
    let c = Ctx::new(&uri);
    for i in 0..150 {
        c.call(
            "POST",
            "/carts/big/items",
            Some(json!({"itemId": format!("i{i}")})),
        )
        .await;
    }
    let (s, v) = c.json("GET", "/carts/big/items", None).await;
    assert_eq!(s, StatusCode::OK);
    let arr = v.as_array().unwrap();
    assert_eq!(arr.len(), 150);
    assert_eq!(arr[149]["itemId"], "i149");
    // direct cursor iteration as well
    assert_eq!(c.docs("item", doc! {}).await.len(), 150);
    c.drop().await;
}

#[tokio::test]
async fn concurrent_requests_share_the_pool() {
    let Some(uri) = test_uri() else { return };
    let c = Arc::new(Ctx::new(&uri));
    let mut tasks = Vec::new();
    for i in 0..40 {
        let c = c.clone();
        tasks.push(tokio::spawn(async move {
            let (s, _) = c
                .call(
                    "POST",
                    &format!("/carts/p{}/items", i % 4),
                    Some(json!({"itemId": format!("x{i}")})),
                )
                .await;
            s
        }));
    }
    for t in tasks {
        assert_eq!(t.await.unwrap(), StatusCode::CREATED);
    }
    for p in 0..4 {
        let (_, v) = c.json("GET", &format!("/carts/p{p}/items"), None).await;
        assert_eq!(v.as_array().unwrap().len(), 10);
    }
    Arc::try_unwrap(c).ok().unwrap().drop().await;
}

#[tokio::test]
async fn health_against_real_and_unreachable_database() {
    let Some(uri) = test_uri() else { return };
    let c = Ctx::new(&uri);
    let (_, v) = c.json("GET", "/health", None).await;
    assert_eq!(
        v["health"][1],
        json!({"service": "carts-db", "status": "OK", "date": v["health"][1]["date"]})
    );
    c.drop().await;

    let mut config = MongoConfig::from_host("127.0.0.1:1", "data").unwrap();
    config.timeout = Duration::from_millis(500);
    let repo = MongoRepository::new(Client::new(config));
    assert!(repo.ping().await.is_err());
    let state = AppState {
        service: CartService::new(Arc::new(repo)),
        metrics: Metrics::new(),
    };
    let resp = app(state)
        .oneshot(Request::get("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["health"][0]["status"], "OK");
    assert_eq!(v["health"][1]["status"], "err");
}
