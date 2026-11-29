//! Route tests against the in-memory store (no external services needed).

mod common;

use std::sync::Arc;

use axum::http::StatusCode;
use bson::Bson;
use carts::model::Item;
use carts::store::{MemStore, Store};
use common::{call, call_ct, cart_flow};

fn setup() -> (Arc<MemStore>, axum::Router) {
    let store = Arc::new(MemStore::new());
    let app = carts::app(store.clone());
    (store, app)
}

#[tokio::test]
async fn full_cart_flow() {
    let (store, app) = setup();
    cart_flow(&app, "57a98d98e4b00679b4a830b2").await;
    assert_eq!(store.cart_count("57a98d98e4b00679b4a830b2"), 1);
}

#[tokio::test]
async fn get_creates_single_cart() {
    let (store, app) = setup();
    call(&app, "GET", "/carts/c1", None).await;
    call(&app, "GET", "/carts/c1/items", None).await;
    assert_eq!(store.cart_count("c1"), 1);
    // DELETE of a non existent cart is 202 and leaves nothing behind.
    let r = call(&app, "DELETE", "/carts/c2", None).await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(store.cart_count("c2"), 0);
}

#[tokio::test]
async fn post_with_explicit_non_objectid_id() {
    let (_, app) = setup();
    let r = call(
        &app,
        "POST",
        "/carts/c1/items",
        Some(r#"{"itemId":"def","unitPrice":1.5,"quantity":3,"id":"zzz"}"#),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(
        r.body,
        r#"{"id":"zzz","itemId":"def","quantity":3,"unitPrice":1.5}"#
    );
}

#[tokio::test]
async fn post_defaults_and_java_float_format() {
    let (_, app) = setup();
    let r = call(&app, "POST", "/carts/c9/items", Some(r#"{"unitPrice":1}"#)).await;
    assert!(
        r.body
            .ends_with(r#""itemId":"","quantity":1,"unitPrice":1.0}"#),
        "{}",
        r.body
    );
    let r = call(
        &app,
        "POST",
        "/carts/c9/items",
        Some(r#"{"itemId":"r","unitPrice":12345678.9}"#),
    )
    .await;
    assert!(
        r.body.ends_with(r#""unitPrice":1.2345679E7}"#),
        "{}",
        r.body
    );
}

#[tokio::test]
async fn post_errors() {
    let (_, app) = setup();
    let r = call_ct(
        &app,
        "POST",
        "/carts/c1/items",
        Some("x"),
        "application/x-www-form-urlencoded",
    )
    .await;
    assert_eq!(r.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(
        r.json()["message"],
        "Content type 'application/x-www-form-urlencoded' not supported"
    );

    let r = call(&app, "POST", "/carts/c1/items", Some("garbage")).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        r.json()["exception"],
        "org.springframework.http.converter.HttpMessageNotReadableException"
    );

    let r = call(
        &app,
        "POST",
        "/carts/c1/items",
        Some(r#"{"itemId":"q","quantity":"x"}"#),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    let r = call(&app, "POST", "/carts/c1/items", Some(r#"{"itemId":null}"#)).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        r.json()["exception"],
        "javax.validation.ConstraintViolationException"
    );

    let r = call_ct(
        &app,
        "POST",
        "/carts/c1/items",
        Some(r#"{"itemId":"a"}"#),
        "application/json; charset=utf-8",
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED);
}

#[tokio::test]
async fn merge_requires_session_id() {
    let (_, app) = setup();
    let r = call(&app, "GET", "/carts/c1/merge", None).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let j = r.json();
    assert_eq!(
        j["message"],
        "Required String parameter 'sessionId' is not present"
    );
    assert_eq!(j["status"], 400);
    assert_eq!(j["error"], "Bad Request");
    assert_eq!(j["path"], "/carts/c1/merge");
}

#[tokio::test]
async fn dangling_dbref_is_null() {
    let (store, app) = setup();
    let r = call(&app, "POST", "/carts/c4/items", Some(r#"{"itemId":"m1"}"#)).await;
    let id = r.json()["id"].as_str().unwrap().to_string();
    call(&app, "POST", "/carts/c4/items", Some(r#"{"itemId":"m2"}"#)).await;
    store.remove_item_doc(&carts::model::id_from_string(&id));
    let r = call(&app, "GET", "/carts/c4/items", None).await;
    let arr = r.json();
    assert!(arr[0].is_null());
    assert_eq!(arr[1]["itemId"], "m2");
}

#[tokio::test]
async fn method_not_allowed_and_not_found() {
    let (_, app) = setup();
    let r = call(&app, "PUT", "/carts/c1", Some("{}")).await;
    assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(r.allow.as_deref(), Some("GET, DELETE"));
    assert_eq!(r.json()["message"], "Request method 'PUT' not supported");

    let r = call(&app, "GET", "/nothing", None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.content_type, "application/hal+json;charset=UTF-8");
    assert_eq!(r.json()["message"], "No message available");
}

#[tokio::test]
async fn health_ok_and_db_down() {
    let (store, app) = setup();
    let r = call(&app, "GET", "/health", None).await;
    assert_eq!(r.status, StatusCode::OK);
    let j = r.json();
    assert_eq!(j["health"][0]["service"], "carts");
    assert_eq!(j["health"][0]["status"], "OK");
    assert_eq!(j["health"][1]["service"], "carts-db");
    assert_eq!(j["health"][1]["status"], "OK");
    let date = j["health"][0]["date"].as_str().unwrap();
    assert_eq!(date.len(), 24, "{date}");
    assert!(date.ends_with('Z'));

    store.set_down(true);
    let r = call(&app, "GET", "/health", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["health"][1]["status"], "err");

    let r = call(&app, "GET", "/carts/c1/items", None).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn metrics_exposed() {
    let (_, app) = setup();
    call(&app, "GET", "/carts/m1", None).await;
    let r = call(&app, "GET", "/metrics", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.content_type.starts_with("text/plain; version=0.0.4"));
    assert!(r.body.contains("# TYPE request_duration_seconds histogram"));
    assert!(
        r.body.contains(r#"route="/carts/{customerId}""#),
        "{}",
        r.body
    );
}

#[tokio::test]
async fn hal_endpoints() {
    let (store, app) = setup();
    let r = call(&app, "GET", "/", None).await;
    assert_eq!(r.content_type, "application/hal+json;charset=UTF-8");
    assert_eq!(
        r.body,
        "{\n  \"_links\" : {\n    \"items\" : {\n      \"href\" : \"http://carts/items{?page,size,sort}\",\n      \"templated\" : true\n    },\n    \"profile\" : {\n      \"href\" : \"http://carts/profile\"\n    }\n  }\n}"
    );
    let saved = store
        .save_item(&Item {
            id: None,
            item_id: Some("abc".into()),
            quantity: 7,
            unit_price: 9.99,
        })
        .await
        .unwrap();
    let id = match saved.id.unwrap() {
        Bson::ObjectId(o) => o.to_hex(),
        _ => unreachable!(),
    };
    let r = call(&app, "GET", "/items", None).await;
    let j = r.json();
    assert_eq!(j["_embedded"]["items"][0]["itemId"], "abc");
    assert_eq!(
        j["_embedded"]["items"][0]["_links"]["self"]["href"],
        format!("http://carts/items/{id}")
    );
    assert_eq!(j["page"]["totalElements"], 1);
    let r = call(&app, "GET", &format!("/items/{id}"), None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.contains("\"unitPrice\" : 9.99"));
    let r = call(&app, "GET", "/items/bad", None).await;
    assert_eq!((r.status, r.body.as_str()), (StatusCode::NOT_FOUND, ""));
}
