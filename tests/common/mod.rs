//! HTTP-level scenarios shared by the in-memory and MongoDB test suites.
#![allow(dead_code)]

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use carts::api;
use carts::metrics::Metrics;
use carts::store::Store;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

pub struct TestApp<S> {
    pub store: Arc<S>,
    metrics: Arc<Metrics>,
}

pub struct Reply {
    pub status: StatusCode,
    pub content_type: Option<String>,
    pub body: String,
}

impl Reply {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|e| panic!("invalid JSON {:?}: {e}", self.body))
    }
}

impl<S: Store> TestApp<S> {
    pub fn new(store: Arc<S>) -> Self {
        TestApp {
            store,
            metrics: Arc::new(Metrics::new("carts")),
        }
    }

    pub async fn send(
        &self,
        method: Method,
        uri: &str,
        content_type: Option<&str>,
        body: &str,
    ) -> Reply {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(ct) = content_type {
            builder = builder.header("content-type", ct);
        }
        let request = builder.body(Body::from(body.to_owned())).unwrap();
        let response = api::app(self.store.clone(), self.metrics.clone())
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let content_type = response
            .headers()
            .get("content-type")
            .map(|v| v.to_str().unwrap().to_owned());
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            content_type,
            body: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }

    pub async fn get(&self, uri: &str) -> Reply {
        self.send(Method::GET, uri, None, "").await
    }

    pub async fn delete(&self, uri: &str) -> Reply {
        self.send(Method::DELETE, uri, None, "").await
    }

    pub async fn post_json(&self, uri: &str, body: Value) -> Reply {
        self.send(
            Method::POST,
            uri,
            Some("application/json"),
            &body.to_string(),
        )
        .await
    }

    pub async fn patch_json(&self, uri: &str, body: Value) -> Reply {
        self.send(
            Method::PATCH,
            uri,
            Some("application/json"),
            &body.to_string(),
        )
        .await
    }

    pub async fn items(&self, customer: &str) -> Value {
        let reply = self.get(&format!("/carts/{customer}/items")).await;
        assert_eq!(reply.status, StatusCode::OK);
        reply.json()
    }
}

fn assert_spring_error(
    reply: &Reply,
    status: u16,
    exception: Option<&str>,
    message: &str,
    path: &str,
) {
    assert_eq!(reply.status.as_u16(), status, "body: {}", reply.body);
    let body = reply.json();
    assert_eq!(body["status"], status);
    assert_eq!(body["error"], reply.status.canonical_reason().unwrap());
    assert_eq!(body["exception"].as_str(), exception);
    assert!(
        body["message"].as_str().unwrap().starts_with(message),
        "message: {}",
        body["message"]
    );
    assert_eq!(body["path"], path);
    assert!(body["timestamp"].as_u64().unwrap() > 1_500_000_000_000);
}

pub async fn get_cart_creates_empty_cart<S: Store>(store: Arc<S>) {
    let app = TestApp::new(store);
    let reply = app.get("/carts/c1").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.content_type.as_deref(),
        Some("application/json;charset=UTF-8")
    );
    assert_eq!(reply.body, r#"{"customerId":"c1"}"#);
    assert!(app.store.find_cart("c1").await.unwrap().is_some());
    assert_eq!(app.items("c1").await, json!([]));
    assert_eq!(app.get("/carts/c1/").await.body, r#"{"customerId":"c1"}"#);
}

pub async fn add_new_item_then_increment<S: Store>(store: Arc<S>) {
    let app = TestApp::new(store);
    let first = app
        .post_json(
            "/carts/c/items",
            json!({"itemId": "sock", "unitPrice": 9.99}),
        )
        .await;
    assert_eq!(first.status, StatusCode::CREATED);
    let first = first.json();
    let id = first["id"].as_str().unwrap().to_owned();
    assert_eq!(id.len(), 24);
    assert_eq!(
        first,
        json!({"id": id, "itemId": "sock", "quantity": 1, "unitPrice": 9.99})
    );
    assert!(app
        .get("/carts/c/items")
        .await
        .body
        .contains(r#""unitPrice":9.99}"#));

    let second = app
        .post_json(
            "/carts/c/items",
            json!({"itemId": "sock", "quantity": 50, "unitPrice": 1.0}),
        )
        .await;
    assert_eq!(second.status, StatusCode::CREATED);
    assert_eq!(
        second.json(),
        json!({"id": id, "itemId": "sock", "quantity": 2, "unitPrice": 9.99})
    );
    assert_eq!(
        app.items("c").await,
        json!([{"id": id, "itemId": "sock", "quantity": 2, "unitPrice": 9.99}])
    );
}

pub async fn add_item_binding_matches_jackson<S: Store>(store: Arc<S>) {
    let app = TestApp::new(store);
    let reply = app
        .post_json(
            "/carts/c/items",
            json!({"itemId": "a", "quantity": 20, "unitPrice": 99.0}),
        )
        .await;
    assert!(
        reply
            .body
            .ends_with(r#""itemId":"a","quantity":20,"unitPrice":99.0}"#),
        "{}",
        reply.body
    );
    let reply = app
        .post_json(
            "/carts/c/items",
            json!({"itemId": "q", "quantity": "5", "unitPrice": "2.5", "bogus": 1}),
        )
        .await;
    assert_eq!(
        (
            reply.json()["quantity"].clone(),
            reply.json()["unitPrice"].clone()
        ),
        (json!(5), json!(2.5))
    );
    let reply = app
        .post_json(
            "/carts/c/items",
            json!({"itemId": "r", "quantity": 2.7, "unitPrice": null}),
        )
        .await;
    assert!(
        reply.body.ends_with(r#""quantity":2,"unitPrice":0.0}"#),
        "{}",
        reply.body
    );
    let reply = app
        .post_json("/carts/c/items", json!({"id": "client-id", "itemId": "s"}))
        .await;
    assert_eq!(reply.json()["id"], "client-id");
    assert_eq!(app.items("c").await.as_array().unwrap().len(), 4);
}

pub async fn get_single_item<S: Store>(store: Arc<S>) {
    let app = TestApp::new(store);
    let created = app
        .post_json(
            "/carts/c/items",
            json!({"itemId": "sock", "unitPrice": 3.5}),
        )
        .await
        .json();
    let reply = app.get("/carts/c/items/sock").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json(), created);
    let missing = app.get("/carts/c/items/nope").await;
    assert_spring_error(
        &missing,
        500,
        Some("java.lang.IllegalArgumentException"),
        "Cannot find item in cart",
        "/carts/c/items/nope",
    );
}

pub async fn patch_sets_quantity_only<S: Store>(store: Arc<S>) {
    let app = TestApp::new(store);
    app.post_json(
        "/carts/c/items",
        json!({"itemId": "sock", "unitPrice": 3.5}),
    )
    .await;
    let reply = app
        .patch_json(
            "/carts/c/items",
            json!({"itemId": "sock", "quantity": 7, "unitPrice": 1.5}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED);
    assert_eq!(reply.body, "");
    let items = app.items("c").await;
    assert_eq!(
        (items[0]["quantity"].clone(), items[0]["unitPrice"].clone()),
        (json!(7), json!(3.5))
    );
    let missing = app
        .patch_json("/carts/c/items", json!({"itemId": "nope", "quantity": 1}))
        .await;
    assert_spring_error(
        &missing,
        500,
        Some("java.lang.IllegalArgumentException"),
        "Cannot find item in cart",
        "/carts/c/items",
    );
}

pub async fn delete_item_removes_reference_and_document<S: Store>(store: Arc<S>) {
    let app = TestApp::new(store);
    let a = app
        .post_json("/carts/c/items", json!({"itemId": "a"}))
        .await
        .json();
    let b = app
        .post_json("/carts/c/items", json!({"itemId": "b"}))
        .await
        .json();
    let reply = app.delete("/carts/c/items/a").await;
    assert_eq!(
        (reply.status, reply.body.as_str()),
        (StatusCode::ACCEPTED, "")
    );
    assert_eq!(app.items("c").await, json!([b]));
    let a_id = carts::model::Id::parse(a["id"].as_str().unwrap());
    assert!(app.store.find_items(&[a_id]).await.unwrap().is_empty());
    let missing = app.delete("/carts/c/items/a").await;
    assert_spring_error(
        &missing,
        500,
        Some("java.lang.IllegalArgumentException"),
        "Cannot find item in cart",
        "/carts/c/items/a",
    );
}

pub async fn delete_cart_is_idempotent<S: Store>(store: Arc<S>) {
    let app = TestApp::new(store);
    app.post_json("/carts/c/items", json!({"itemId": "a"}))
        .await;
    let reply = app.delete("/carts/c").await;
    assert_eq!(
        (reply.status, reply.body.as_str()),
        (StatusCode::ACCEPTED, "")
    );
    assert!(app.store.find_cart("c").await.unwrap().is_none());
    assert_eq!(
        app.delete("/carts/never-existed").await.status,
        StatusCode::ACCEPTED
    );
    assert_eq!(app.items("c").await, json!([]));
}

pub async fn merge_moves_session_items<S: Store>(store: Arc<S>) {
    let app = TestApp::new(store);
    let c = app
        .post_json("/carts/cust/items", json!({"itemId": "c"}))
        .await
        .json();
    let a = app
        .post_json("/carts/sess/items", json!({"itemId": "a"}))
        .await
        .json();
    let b = app
        .post_json("/carts/sess/items", json!({"itemId": "b"}))
        .await
        .json();
    let reply = app.get("/carts/cust/merge?sessionId=sess").await;
    assert_eq!(
        (reply.status, reply.body.as_str()),
        (StatusCode::ACCEPTED, "")
    );
    assert_eq!(app.items("cust").await, json!([c, a, b]));
    assert!(app.store.find_cart("sess").await.unwrap().is_none());

    let missing = app.get("/carts/cust/merge").await;
    assert_spring_error(
        &missing,
        400,
        Some("org.springframework.web.bind.MissingServletRequestParameterException"),
        "Required String parameter 'sessionId' is not present",
        "/carts/cust/merge",
    );
}

pub async fn merge_does_not_deduplicate<S: Store>(store: Arc<S>) {
    let app = TestApp::new(store);
    app.post_json("/carts/cust/items", json!({"itemId": "a"}))
        .await;
    app.post_json("/carts/sess/items", json!({"itemId": "a"}))
        .await;
    app.get("/carts/cust/merge?sessionId=sess").await;
    let items = app.items("cust").await;
    assert_eq!(items.as_array().unwrap().len(), 2);
    let bumped = app
        .post_json("/carts/cust/items", json!({"itemId": "a"}))
        .await
        .json();
    assert_eq!(bumped["id"], items[0]["id"]);
    assert_eq!(bumped["quantity"], 2);
}

pub async fn request_body_errors<S: Store>(store: Arc<S>) {
    let app = TestApp::new(store);
    let path = "/carts/c/items";
    let unreadable = Some("org.springframework.http.converter.HttpMessageNotReadableException");
    let reply = app.send(Method::POST, path, Some("text/plain"), "x").await;
    assert_spring_error(
        &reply,
        415,
        Some("org.springframework.web.HttpMediaTypeNotSupportedException"),
        "Content type 'text/plain' not supported",
        path,
    );
    let reply = app.send(Method::PATCH, path, None, "{}").await;
    assert_eq!(reply.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let reply = app
        .send(Method::POST, path, Some("application/json"), "")
        .await;
    assert_spring_error(
        &reply,
        400,
        unreadable,
        "Required request body is missing",
        path,
    );
    let reply = app
        .send(
            Method::POST,
            path,
            Some("application/json;charset=UTF-8"),
            "notjson",
        )
        .await;
    assert_spring_error(&reply, 400, unreadable, "Could not read document", path);
    let reply = app
        .send(Method::POST, path, Some("application/json"), "[1]")
        .await;
    assert_spring_error(&reply, 400, unreadable, "Could not read document", path);
    let reply = app.post_json(path, json!({"itemId": null})).await;
    assert_spring_error(
        &reply,
        500,
        Some("javax.validation.ConstraintViolationException"),
        "No message available",
        path,
    );
    assert_eq!(app.items("c").await, json!([]));
}

pub async fn unknown_routes_and_methods<S: Store>(store: Arc<S>) {
    let app = TestApp::new(store);
    let reply = app.get("/nope").await;
    assert_spring_error(&reply, 404, None, "No message available", "/nope");
    let reply = app.send(Method::PUT, "/carts/a", None, "").await;
    assert_spring_error(
        &reply,
        405,
        Some("org.springframework.web.HttpRequestMethodNotSupportedException"),
        "Request method 'PUT' not supported",
        "/carts/a",
    );
}

pub async fn health_reports_both_components<S: Store>(store: Arc<S>) {
    let app = TestApp::new(store);
    let reply = app.get("/health").await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    let checks = body["health"].as_array().unwrap();
    assert_eq!(checks.len(), 2);
    assert_eq!(
        (checks[0]["service"].clone(), checks[0]["status"].clone()),
        (json!("carts"), json!("OK"))
    );
    assert_eq!(
        (checks[1]["service"].clone(), checks[1]["status"].clone()),
        (json!("carts-db"), json!("OK"))
    );
    let date = checks[0]["date"].as_str().unwrap();
    assert_eq!(date.len(), "2016-08-01T12:00:00.000Z".len(), "{date}");
    assert!(date.ends_with('Z') && date.as_bytes()[10] == b'T' && date.as_bytes()[19] == b'.');
    assert!(reply
        .body
        .starts_with(r#"{"health":[{"service":"carts","status":"OK","date":""#));
}

pub async fn metrics_histogram_uses_route_templates<S: Store>(store: Arc<S>) {
    let app = TestApp::new(store);
    app.get("/carts/abc/items").await;
    app.post_json("/carts/abc/items", json!({"itemId": "x"}))
        .await;
    app.get("/carts/abc/items/missing").await;
    app.get("/not-a-route").await;
    let reply = app.get("/metrics").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.content_type.as_deref(),
        Some("text/plain; version=0.0.4;charset=utf-8")
    );
    let text = reply.body;
    assert!(text.contains("# TYPE request_duration_seconds histogram"));
    let series = |method: &str, route: &str, status: &str| {
        format!(
            r#"request_duration_seconds_count{{method="{method}",route="{route}",service="carts",status_code="{status}"}} 1"#
        )
    };
    assert!(
        text.contains(&series("GET", "/carts/{customerId}/items", "200")),
        "{text}"
    );
    assert!(
        text.contains(&series("POST", "/carts/{customerId}/items", "201")),
        "{text}"
    );
    assert!(
        text.contains(&series("GET", "/carts/{customerId}/items/{itemId}", "500")),
        "{text}"
    );
    assert!(text.contains(r#"le="0.075""#) && text.contains(r#"le="7.5""#));
    assert!(!text.contains("not-a-route") && !text.contains(r#"route="/metrics""#));
}

/// Expands to one `#[tokio::test]` per scenario. `$make` yields `Option<Arc<S>>` (None skips),
/// `$cleanup` is awaited with the store afterwards.
#[macro_export]
macro_rules! scenarios {
    ($make:expr, $cleanup:expr) => {
        $crate::scenarios!(@each $make, $cleanup;
            get_cart_creates_empty_cart,
            add_new_item_then_increment,
            add_item_binding_matches_jackson,
            get_single_item,
            patch_sets_quantity_only,
            delete_item_removes_reference_and_document,
            delete_cart_is_idempotent,
            merge_moves_session_items,
            merge_does_not_deduplicate,
            request_body_errors,
            unknown_routes_and_methods,
            health_reports_both_components,
            metrics_histogram_uses_route_templates,
        );
    };
    (@each $make:expr, $cleanup:expr; $($name:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $name() {
                if let Some(store) = $make.await {
                    common::$name(store.clone()).await;
                    $cleanup(store).await;
                }
            }
        )*
    };
}
