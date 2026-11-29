//! HTTP contract tests against an in-memory store. Expected bodies, status codes and headers were
//! captured from the Java `weaveworksdemos/carts:0.4.8` image.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use carts::http::{AppState, app};
use carts::metrics::Metrics;
use carts::service::CartService;
use carts::store::MemoryStore;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

struct Resp {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: String,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.body))
    }
    fn content_type(&self) -> &str {
        self.headers
            .get(header::CONTENT_TYPE)
            .map(|v| v.to_str().unwrap())
            .unwrap_or("")
    }
}

struct TestApp {
    state: AppState,
    store: Arc<MemoryStore>,
}

impl TestApp {
    fn new() -> Self {
        let store = Arc::new(MemoryStore::new());
        let state = AppState {
            service: Arc::new(CartService::new(store.clone())),
            metrics: Arc::new(Metrics::new()),
        };
        Self { state, store }
    }

    async fn send(&self, req: Request<Body>) -> Resp {
        let res = app(self.state.clone()).oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        Resp {
            status,
            headers,
            body: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }

    async fn get(&self, uri: &str) -> Resp {
        self.send(
            Request::get(uri)
                .header(header::HOST, "carts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
    }

    async fn with_json(&self, method: &str, uri: &str, body: Value) -> Resp {
        self.send(
            Request::builder()
                .method(method)
                .uri(uri)
                .header(header::HOST, "carts")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
    }

    async fn delete(&self, uri: &str) -> Resp {
        self.send(Request::delete(uri).body(Body::empty()).unwrap())
            .await
    }
}

fn strip_ids(v: &Value) -> Value {
    let mut v = v.clone();
    if let Value::Array(items) = &mut v {
        for i in items {
            i.as_object_mut().unwrap().remove("id");
        }
    } else if let Value::Object(o) = &mut v {
        o.remove("id");
    }
    v
}

#[tokio::test]
async fn health_reports_service_and_db() {
    let t = TestApp::new();
    let r = t.get("/health").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.content_type(), "application/json;charset=UTF-8");
    let health = r.json()["health"].clone();
    assert_eq!(health[0]["service"], "carts");
    assert_eq!(health[0]["status"], "OK");
    assert_eq!(health[1]["service"], "carts-db");
    assert_eq!(health[1]["status"], "OK");
    let date = health[0]["date"].as_str().unwrap();
    assert_eq!(date.len(), "2026-11-29T00:34:33.219Z".len(), "{date}");
    assert!(date.ends_with('Z'));

    t.store
        .fail
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let r = t.get("/health").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["health"][1]["status"], "err");
}

#[tokio::test]
async fn full_cart_flow_matches_java() {
    let t = TestApp::new();
    let r = t.get("/carts/probe1").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body, r#"{"customerId":"probe1"}"#);

    let r = t
        .with_json(
            "POST",
            "/carts/probe1/items",
            json!({"itemId": "a1", "unitPrice": 9.5}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(r.content_type(), "application/json;charset=UTF-8");
    let first = r.json();
    assert_eq!(
        strip_ids(&first),
        json!({"itemId": "a1", "quantity": 1, "unitPrice": 9.5})
    );
    assert_eq!(first["id"].as_str().unwrap().len(), 24);

    let r = t
        .with_json(
            "POST",
            "/carts/probe1/items",
            json!({"itemId": "a1", "unitPrice": 9.5}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(r.json()["quantity"], 2);
    assert_eq!(r.json()["id"], first["id"]);

    let r = t
        .with_json(
            "POST",
            "/carts/probe1/items",
            json!({"itemId": "b2", "quantity": 3, "unitPrice": 1.25}),
        )
        .await;
    assert_eq!(
        strip_ids(&r.json()),
        json!({"itemId": "b2", "quantity": 3, "unitPrice": 1.25})
    );

    let r = t.get("/carts/probe1/items").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        strip_ids(&r.json()),
        json!([
            {"itemId": "a1", "quantity": 2, "unitPrice": 9.5},
            {"itemId": "b2", "quantity": 3, "unitPrice": 1.25},
        ])
    );

    let r = t.get("/carts/probe1/items/a1").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["quantity"], 2);

    let r = t
        .with_json(
            "PATCH",
            "/carts/probe1/items",
            json!({"itemId": "a1", "quantity": 7, "unitPrice": 9.5}),
        )
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.body, "");
    assert_eq!(t.get("/carts/probe1/items/a1").await.json()["quantity"], 7);

    let r = t.delete("/carts/probe1/items/b2").await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.body, "");
    let r = t.delete("/carts/probe1/items/b2").await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);

    let r = t.delete("/carts/probe1").await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(t.get("/carts/probe1/items").await.body, "[]");
    assert_eq!(
        t.delete("/carts/neverexisted").await.status,
        StatusCode::ACCEPTED
    );
}

#[tokio::test]
async fn missing_item_is_spring_500() {
    let t = TestApp::new();
    let r = t.get("/carts/probe1/items/zzz").await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);
    let body = r.json();
    assert_eq!(body["status"], 500);
    assert_eq!(body["error"], "Internal Server Error");
    assert_eq!(body["exception"], "java.lang.IllegalArgumentException");
    assert_eq!(body["message"], "Cannot find item in cart");
    assert_eq!(body["path"], "/carts/probe1/items/zzz");
    assert!(body["timestamp"].is_i64());

    let r = t
        .with_json(
            "PATCH",
            "/carts/probe1/items",
            json!({"itemId": "nope", "quantity": 7}),
        )
        .await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(r.json()["path"], "/carts/probe1/items");
}

#[tokio::test]
async fn merge_moves_session_items() {
    let t = TestApp::new();
    t.with_json(
        "POST",
        "/carts/cust/items",
        json!({"itemId": "a1", "unitPrice": 9.5}),
    )
    .await;
    t.with_json(
        "POST",
        "/carts/sess1/items",
        json!({"itemId": "c3", "unitPrice": 2}),
    )
    .await;
    let r = t.get("/carts/cust/merge?sessionId=sess1").await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.body, "");
    let items = t.get("/carts/cust/items").await.json();
    assert_eq!(
        strip_ids(&items),
        json!([
            {"itemId": "a1", "quantity": 1, "unitPrice": 9.5},
            {"itemId": "c3", "quantity": 1, "unitPrice": 2.0},
        ])
    );
    assert_eq!(t.get("/carts/sess1/items").await.body, "[]");

    let r = t.get("/carts/cust/merge").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        r.json()["message"],
        "Required String parameter 'sessionId' is not present"
    );
}

#[tokio::test]
async fn request_body_errors() {
    let t = TestApp::new();
    let r = t
        .send(
            Request::post("/carts/x/items")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("notjson"))
                .unwrap(),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        r.json()["exception"],
        "org.springframework.http.converter.HttpMessageNotReadableException"
    );

    let r = t
        .send(
            Request::post("/carts/x/items")
                .header(header::CONTENT_TYPE, "text/plain")
                .body(Body::from(r#"{"itemId":"q"}"#))
                .unwrap(),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(
        r.json()["message"],
        "Content type 'text/plain' not supported"
    );

    let r = t
        .send(
            Request::post("/carts/x/items")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let r = t
        .with_json("POST", "/carts/x/items", json!({"itemId": null}))
        .await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        r.json()["exception"],
        "javax.validation.ConstraintViolationException"
    );

    let r = t
        .with_json("POST", "/carts/x/items", json!({"quantity": 1}))
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(
        strip_ids(&r.json()),
        json!({"itemId": "", "quantity": 1, "unitPrice": 0.0})
    );

    let r = t
        .with_json(
            "POST",
            "/carts/x/items",
            json!({"id": "6b0b731e237dfa0006a4ffff", "itemId": "q3"}),
        )
        .await;
    assert_eq!(r.json()["id"], "6b0b731e237dfa0006a4ffff");
}

#[tokio::test]
async fn content_negotiation_and_routing_errors() {
    let t = TestApp::new();
    let r = t
        .send(
            Request::get("/carts/x/items")
                .header(header::ACCEPT, "application/hal+json")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_ACCEPTABLE);
    assert_eq!(r.content_type(), "application/hal+json;charset=UTF-8");

    let r = t
        .send(Request::put("/carts/x").body(Body::empty()).unwrap())
        .await;
    assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(r.json()["message"], "Request method 'PUT' not supported");
    let allow = r.headers.get(header::ALLOW).unwrap().to_str().unwrap();
    assert!(allow.contains("GET") && allow.contains("DELETE"), "{allow}");

    let r = t.delete("/carts/x/items").await;
    assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED);

    let r = t.get("/nonexistent").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.content_type(), "application/hal+json;charset=UTF-8");
    assert_eq!(r.json()["message"], "No message available");
    assert!(r.json().get("exception").is_none());
    assert_eq!(t.get("/carts").await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn trailing_slash_and_suffix_matching() {
    let t = TestApp::new();
    assert_eq!(t.get("/carts/abc/").await.body, r#"{"customerId":"abc"}"#);
    assert_eq!(t.get("/carts/a.b").await.body, r#"{"customerId":"a"}"#);
    assert_eq!(t.get("/carts/a.b/items").await.body, "[]");
}

#[tokio::test]
async fn front_end_and_orders_contract() {
    // front-end posts {itemId, unitPrice}; orders GETs the list with Accept: application/json.
    let t = TestApp::new();
    let cust = "57a98d98e4b00679b4a830b2";
    let r = t
        .with_json(
            "POST",
            &format!("/carts/{cust}/items"),
            json!({"itemId": "3395a43e-2d88-40de-b95f-e00e1502085b", "unitPrice": 18}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    let r = t
        .send(
            Request::get(format!("/carts/{cust}/items"))
                .header(header::ACCEPT, "application/json")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let items = r.json();
    assert_eq!(items[0]["itemId"], "3395a43e-2d88-40de-b95f-e00e1502085b");
    assert_eq!(items[0]["quantity"], 1);
    assert_eq!(items[0]["unitPrice"], 18.0);
    let r = t
        .with_json(
            "PATCH",
            &format!("/carts/{cust}/items"),
            json!({"itemId": "3395a43e-2d88-40de-b95f-e00e1502085b", "quantity": 4, "unitPrice": 18}),
        )
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn spring_data_rest_items_resource() {
    let t = TestApp::new();
    let r = t.get("/").await;
    assert_eq!(r.content_type(), "application/hal+json;charset=UTF-8");
    assert_eq!(
        r.json(),
        json!({"_links": {
            "items": {"href": "http://carts/items{?page,size,sort}", "templated": true},
            "profile": {"href": "http://carts/profile"},
        }})
    );

    let r = t.get("/items").await;
    assert_eq!(
        r.json(),
        json!({
            "_embedded": {"items": []},
            "_links": {
                "self": {"href": "http://carts/items"},
                "profile": {"href": "http://carts/profile/items"},
            },
            "page": {"size": 20, "totalElements": 0, "totalPages": 0, "number": 0},
        })
    );

    let r = t
        .send(
            Request::post("/items")
                .header(header::HOST, "carts")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"itemId":"zz","quantity":2,"unitPrice":3}"#))
                .unwrap(),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    let location = r
        .headers
        .get(header::LOCATION)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let body = r.json();
    assert_eq!(body["itemId"], "zz");
    assert_eq!(body["unitPrice"], 3.0);
    assert_eq!(body["_links"]["self"]["href"], location.as_str());
    assert!(body.get("id").is_none());

    for i in 0..4 {
        t.with_json(
            "POST",
            "/carts/c/items",
            json!({"itemId": format!("i{i}"), "unitPrice": i}),
        )
        .await;
    }
    let r = t.get("/items?page=1&size=2&sort=unitPrice,desc").await;
    let body = r.json();
    assert_eq!(
        body["page"],
        json!({"size": 2, "totalElements": 5, "totalPages": 3, "number": 1})
    );
    assert_eq!(body["_embedded"]["items"][0]["itemId"], "i2");
    assert_eq!(body["_embedded"]["items"][1]["itemId"], "i1");
    let links = body["_links"].as_object().unwrap();
    assert_eq!(
        links.keys().collect::<Vec<_>>(),
        ["first", "prev", "self", "next", "last", "profile"]
    );
    assert_eq!(
        links["last"]["href"],
        "http://carts/items?page=2&size=2&sort=unitPrice,desc"
    );

    let path = location.trim_start_matches("http://carts");
    let r = t
        .with_json(
            "PUT",
            "/items/6b0b731e237dfa0006a4aaaa",
            json!({"itemId": "put", "quantity": 1}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(
        r.headers.get(header::LOCATION).unwrap(),
        "http://carts/items/6b0b731e237dfa0006a4aaaa"
    );
    assert_eq!(t.get(path).await.json()["quantity"], 2);
    let r = t.with_json("PATCH", path, json!({"quantity": 9})).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(t.get(path).await.json()["quantity"], 9);
    assert_eq!(t.get(path).await.json()["itemId"], "zz");
    assert_eq!(t.delete(path).await.status, StatusCode::NO_CONTENT);
    assert_eq!(t.get(path).await.status, StatusCode::NOT_FOUND);
    assert_eq!(t.delete(path).await.status, StatusCode::NOT_FOUND);

    let r = t.get("/profile/items").await;
    assert_eq!(r.content_type(), "application/alps+json;charset=UTF-8");
    assert_eq!(r.json()["alps"]["descriptors"].as_array().unwrap().len(), 7);
}

#[tokio::test]
async fn metrics_record_route_templates() {
    let t = TestApp::new();
    t.get("/carts/c1/items").await;
    t.with_json("POST", "/carts/c1/items", json!({"itemId": "a"}))
        .await;
    t.get("/nonexistent").await;
    let r = t.get("/metrics").await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.content_type().starts_with("text/plain; version=0.0.4"));
    assert!(r.body.contains(
        r#"request_duration_seconds_count{method="GET",route="/carts/{customerId}/items",service="carts",status_code="200"} 1"#
    ), "{}", r.body);
    assert!(
        r.body
            .contains(r#"route="/carts/{customerId}/items",service="carts",status_code="201""#)
    );
    assert!(!r.body.contains(r#"route="/metrics""#));
}
