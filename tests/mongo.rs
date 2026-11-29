//! Integration tests against a real MongoDB. Set `CARTS_TEST_MONGO=host:port` to run, e.g.
//! `docker run -d -p 27017:27017 mongo:3.4 && CARTS_TEST_MONGO=localhost:27017 cargo test`.

use std::sync::Arc;

use bson::doc;
use carts::model::Item;
use carts::mongo::{Client, ClientOptions};
use carts::service::CartService;
use carts::store::{MongoStore, PageRequest, Store};

fn mongo() -> Option<String> {
    std::env::var("CARTS_TEST_MONGO")
        .ok()
        .filter(|v| !v.is_empty())
}

fn unique_db() -> String {
    format!("carts_test_{}", bson::oid::ObjectId::new().to_hex())
}

#[tokio::test]
async fn store_round_trip_against_real_mongo() {
    let Some(addr) = mongo() else {
        eprintln!("CARTS_TEST_MONGO not set; skipping");
        return;
    };
    let db = unique_db();
    let store = Arc::new(MongoStore::new(Client::new(ClientOptions::new(&addr)), &db));
    store.ping().await.unwrap();
    let svc = CartService::new(store.clone());

    let a = svc
        .add_item("cust", Item::new("a", 1, 17.32))
        .await
        .unwrap();
    svc.add_item("cust", Item::new("a", 1, 17.32))
        .await
        .unwrap();
    svc.add_item("cust", Item::new("b", 2, 3.5)).await.unwrap();
    let items = svc.get_items("cust").await.unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].id, a.id);
    assert_eq!(items[0].quantity, 2);
    assert_eq!(items[0].unit_price, 17.32);

    svc.update_item("cust", Item::new("b", 5, 0.0))
        .await
        .unwrap();
    assert_eq!(svc.get_item("cust", "b").await.unwrap().quantity, 5);
    svc.remove_item("cust", "a").await.unwrap();
    assert_eq!(svc.get_items("cust").await.unwrap().len(), 1);

    svc.add_item("sess", Item::new("c", 1, 1.0)).await.unwrap();
    svc.merge("cust", "sess").await.unwrap();
    assert_eq!(svc.get_items("cust").await.unwrap().len(), 2);
    assert!(
        store
            .find_carts_by_customer_id("sess")
            .await
            .unwrap()
            .is_empty()
    );

    let (page, total) = store
        .find_items(&PageRequest {
            page: 0,
            size: 1,
            sort: vec![],
        })
        .await
        .unwrap();
    assert_eq!((page.len(), total), (1, 2));

    // Documents use the Spring Data layout so the Java service can read them too.
    let client = Client::new(ClientOptions::new(&addr));
    let carts = client
        .find(&db, "cart", doc! { "customerId": "cust" }, None, None, None)
        .await
        .unwrap();
    assert_eq!(carts.len(), 1);
    assert_eq!(
        carts[0].get_str("_class").unwrap(),
        "works.weave.socks.cart.entities.Cart"
    );
    let r = carts[0].get_array("items").unwrap()[0]
        .as_document()
        .unwrap()
        .clone();
    assert_eq!(r.get_str("$ref").unwrap(), "item");

    svc.delete_cart("cust").await.unwrap();
    assert!(
        store
            .find_carts_by_customer_id("cust")
            .await
            .unwrap()
            .is_empty()
    );
    client
        .run_command(&db, doc! { "dropDatabase": 1 })
        .await
        .unwrap();
}

#[tokio::test]
async fn cursor_is_drained_beyond_first_batch() {
    let Some(addr) = mongo() else {
        eprintln!("CARTS_TEST_MONGO not set; skipping");
        return;
    };
    let db = unique_db();
    let client = Client::new(ClientOptions::new(&addr));
    let docs: Vec<_> = (0..250).map(|i| doc! { "n": i }).collect();
    client
        .run_command(&db, doc! { "insert": "many", "documents": docs })
        .await
        .unwrap();
    let all = client
        .find(&db, "many", doc! {}, None, None, None)
        .await
        .unwrap();
    assert_eq!(all.len(), 250);
    assert_eq!(client.count(&db, "many", doc! {}).await.unwrap(), 250);
    client
        .run_command(&db, doc! { "dropDatabase": 1 })
        .await
        .unwrap();
}

#[tokio::test]
async fn ping_fails_fast_when_unreachable() {
    let mut opts = ClientOptions::new("127.0.0.1:1");
    opts.connect_timeout = std::time::Duration::from_millis(500);
    let store = MongoStore::new(Client::new(opts), "data");
    assert!(store.ping().await.is_err());
}
