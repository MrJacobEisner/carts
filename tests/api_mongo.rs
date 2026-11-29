//! API behaviour and Spring Data document compatibility against a real MongoDB.
//!
//! Set `CARTS_TEST_MONGO=host:port` (e.g. a `mongo:3.4` container) to run; otherwise the tests are skipped.
//! Every test uses its own throw-away database.

mod common;

use bson::{doc, oid::ObjectId, Bson, Document};
use carts::store::{MongoStore, CART_CLASS, ITEM_CLASS};
use carts::wire::Client;
use common::TestApp;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

async fn store() -> Option<Arc<MongoStore>> {
    let Ok(addr) = std::env::var("CARTS_TEST_MONGO") else {
        eprintln!("CARTS_TEST_MONGO not set; skipping MongoDB test");
        return None;
    };
    let db = format!(
        "carts_it_{}_{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    Some(Arc::new(MongoStore::new(Client::new(
        addr,
        db,
        8,
        Duration::from_secs(10),
    ))))
}

async fn cleanup(store: Arc<MongoStore>) {
    store
        .client()
        .command(doc! { "dropDatabase": 1 })
        .await
        .unwrap();
}

scenarios!(store(), cleanup);

fn oid(hex: &str) -> ObjectId {
    ObjectId::parse_str(hex).unwrap()
}

async fn insert(client: &Client, collection: &str, docs: Vec<Document>) {
    client
        .command(doc! { "insert": collection, "documents": docs })
        .await
        .unwrap();
}

/// Documents exactly as Spring Data wrote them (fixtures from api-spec/hooks.js), plus string ids and
/// non-canonical numeric types.
#[tokio::test]
async fn reads_documents_written_by_java() {
    let Some(store) = store().await else { return };
    let client = store.client();
    insert(client, "cart", vec![
        doc! { "_id": oid("579f21de98689ebf2bf1cd2f"), "_class": CART_CLASS, "customerId": "579f21ae98684924944651bf",
               "items": [ { "$ref": "item", "$id": oid("579f227698689ebf2bf1cd31") },
                          { "$ref": "item", "$id": oid("579f22ac98689ebf2bf1cd32") } ] },
        doc! { "_id": oid("579f21e298689ebf2bf1cd30"), "_class": CART_CLASS, "customerId": "579f21ae98684924944651bfaa", "items": [] },
        doc! { "customerId": "strcart", "items": [ { "$ref": "item", "$id": "strid" } ] },
    ]).await;
    insert(client, "item", vec![
        doc! { "_id": oid("579f227698689ebf2bf1cd31"), "_class": ITEM_CLASS, "itemId": "819e1fbf-8b7e-4f6d-811f-693534916a8b",
               "quantity": 20, "unitPrice": 99.0 },
        doc! { "_id": "strid", "itemId": "s1", "quantity": 3_i64, "unitPrice": 4 },
    ]).await;

    let app = TestApp::new(store.clone());
    let items = app.get("/carts/579f21ae98684924944651bf/items").await;
    assert_eq!(
        items.body,
        r#"[{"id":"579f227698689ebf2bf1cd31","itemId":"819e1fbf-8b7e-4f6d-811f-693534916a8b","quantity":20,"unitPrice":99.0}]"#
    );
    assert_eq!(
        app.get("/carts/579f21ae98684924944651bfaa/items")
            .await
            .body,
        "[]"
    );
    assert_eq!(
        app.get("/carts/strcart/items").await.body,
        r#"[{"id":"strid","itemId":"s1","quantity":3,"unitPrice":4.0}]"#
    );

    let bumped = app
        .post_json(
            "/carts/579f21ae98684924944651bf/items",
            json!({"itemId": "819e1fbf-8b7e-4f6d-811f-693534916a8b"}),
        )
        .await;
    assert_eq!(bumped.json()["quantity"], 21);
    let carts = client
        .find(
            "cart",
            doc! { "customerId": "579f21ae98684924944651bf" },
            None,
        )
        .await
        .unwrap();
    assert_eq!(carts.len(), 1, "no duplicate cart created");
    cleanup(store).await;
}

#[tokio::test]
async fn writes_spring_data_layout() {
    let Some(store) = store().await else { return };
    let app = TestApp::new(store.clone());
    let created = app
        .post_json(
            "/carts/cust/items",
            json!({"itemId": "sock", "unitPrice": 9.99}),
        )
        .await
        .json();
    let item_oid = oid(created["id"].as_str().unwrap());

    let client = store.client();
    let carts = client.find("cart", doc! {}, None).await.unwrap();
    assert_eq!(carts.len(), 1);
    let cart = &carts[0];
    assert!(matches!(cart.get("_id"), Some(Bson::ObjectId(_))));
    assert_eq!(cart.get_str("_class").unwrap(), CART_CLASS);
    assert_eq!(cart.get_str("customerId").unwrap(), "cust");
    let refs = cart.get_array("items").unwrap();
    assert_eq!(
        refs,
        &vec![Bson::Document(doc! { "$ref": "item", "$id": item_oid })]
    );

    let items = client.find("item", doc! {}, None).await.unwrap();
    assert_eq!(
        items,
        vec![doc! {
            "_id": item_oid, "_class": ITEM_CLASS, "itemId": "sock", "quantity": 1_i32, "unitPrice": 9.989999771118164_f64,
        }]
    );

    app.post_json("/carts/cust/items", json!({"itemId": "sock"}))
        .await;
    app.patch_json(
        "/carts/cust/items",
        json!({"itemId": "sock", "quantity": 5}),
    )
    .await;
    let item = &client.find("item", doc! {}, None).await.unwrap()[0];
    assert_eq!(item.get("quantity"), Some(&Bson::Int32(5)));
    cleanup(store).await;
}

#[tokio::test]
async fn find_drains_cursor_batches() {
    let Some(store) = store().await else { return };
    let client = store.client();
    let docs: Vec<Document> = (0..250)
        .map(|i| doc! { "itemId": format!("i{i}"), "quantity": 1 })
        .collect();
    insert(client, "item", docs).await;
    assert_eq!(client.find("item", doc! {}, None).await.unwrap().len(), 250);
    assert_eq!(
        client.find("item", doc! {}, Some(1)).await.unwrap().len(),
        1
    );
    cleanup(store).await;
}

#[tokio::test]
async fn health_reports_unreachable_database() {
    if std::env::var("CARTS_TEST_MONGO").is_err() {
        return;
    }
    let store = Arc::new(MongoStore::new(Client::new(
        "127.0.0.1:1",
        "data",
        2,
        Duration::from_secs(2),
    )));
    let app = TestApp::new(store);
    let body = app.get("/health").await.json();
    assert_eq!(body["health"][1]["status"], "err");
    let reply = app.get("/carts/x/items").await;
    assert_eq!(reply.status.as_u16(), 500);
    assert_eq!(
        reply.json()["exception"],
        "org.springframework.dao.DataAccessResourceFailureException"
    );
}
