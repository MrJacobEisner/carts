//! Integration tests against a real MongoDB (>= 3.6). Skipped unless
//! `CARTS_TEST_MONGO_HOST` is set, e.g.
//!
//! ```sh
//! docker run -d --name carts-test-db -p 27017:27017 mongo:4.4
//! CARTS_TEST_MONGO_HOST=localhost cargo test --test mongo
//! ```

mod common;

use std::sync::Arc;

use bson::{doc, Bson, Document};
use carts::config::Config;
use carts::mongo::MongoStore;
use common::{call, cart_flow};

fn store() -> Option<MongoStore> {
    let host = std::env::var("CARTS_TEST_MONGO_HOST").ok()?;
    let port = std::env::var("CARTS_TEST_MONGO_PORT").ok();
    let mut args = vec![format!("--db={host}"), "--db-name=carts_test".to_string()];
    if let Some(p) = port {
        args.push(format!("--db-port={p}"));
    }
    let cfg = Config::from_args_env(args, |_| None).unwrap();
    Some(MongoStore::new(&cfg).unwrap())
}

macro_rules! require_mongo {
    () => {
        match store() {
            Some(s) => s,
            None => {
                eprintln!("CARTS_TEST_MONGO_HOST not set; skipping");
                return;
            }
        }
    };
}

#[tokio::test]
async fn flow_and_document_layout() {
    let store = require_mongo!();
    let db = store.database().clone();
    let cust = format!("it-{}", bson::oid::ObjectId::new().to_hex());
    let app = carts::app(Arc::new(MongoStore::from_db(db.clone())));
    cart_flow(&app, &cust).await;

    // Re-populate and inspect the raw documents.
    call(
        &app,
        "POST",
        &format!("/carts/{cust}/items"),
        Some(r#"{"itemId":"abc","unitPrice":9.99}"#),
    )
    .await;
    let cart: Document = db
        .collection::<Document>("cart")
        .find_one(doc! { "customerId": &cust }, None)
        .await
        .unwrap()
        .unwrap();
    let keys: Vec<&str> = cart.keys().map(|k| k.as_str()).collect();
    assert_eq!(keys, ["_id", "_class", "customerId", "items"]);
    assert!(matches!(cart.get("_id"), Some(Bson::ObjectId(_))));
    assert_eq!(
        cart.get_str("_class").unwrap(),
        "works.weave.socks.cart.entities.Cart"
    );
    let refs = cart.get_array("items").unwrap();
    assert_eq!(refs.len(), 1);
    let r = refs[0].as_document().unwrap();
    assert_eq!(r.get_str("$ref").unwrap(), "item");
    let item: Document = db
        .collection::<Document>("item")
        .find_one(doc! { "_id": r.get("$id").unwrap().clone() }, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        item.get_str("_class").unwrap(),
        "works.weave.socks.cart.entities.Item"
    );
    assert!(matches!(item.get("quantity"), Some(Bson::Int32(1))));
    assert_eq!(item.get_f64("unitPrice").unwrap(), 9.989999771118164);
}

#[tokio::test]
async fn reads_java_written_documents() {
    let store = require_mongo!();
    let db = store.database().clone();
    let cust = format!("java-{}", bson::oid::ObjectId::new().to_hex());
    let item_id = bson::oid::ObjectId::new();
    db.collection::<Document>("item")
        .insert_one(
            doc! { "_id": item_id, "_class": "works.weave.socks.cart.entities.Item", "itemId": "03fef6ac-1896-4ce8-bd69-b798f85c6e0b", "quantity": 2, "unitPrice": 99.98999786376953 },
            None,
        )
        .await
        .unwrap();
    db.collection::<Document>("cart")
        .insert_one(
            doc! { "_id": bson::oid::ObjectId::new(), "_class": "works.weave.socks.cart.entities.Cart", "customerId": &cust,
                   "items": [ { "$ref": "item", "$id": item_id } ] },
            None,
        )
        .await
        .unwrap();
    let app = carts::app(Arc::new(store));
    let r = call(&app, "GET", &format!("/carts/{cust}/items"), None).await;
    assert_eq!(
        r.body,
        format!(
            r#"[{{"id":"{}","itemId":"03fef6ac-1896-4ce8-bd69-b798f85c6e0b","quantity":2,"unitPrice":99.99}}]"#,
            item_id.to_hex()
        )
    );
    let r = call(&app, "GET", "/health", None).await;
    assert_eq!(r.json()["health"][1]["status"], "OK");
}
