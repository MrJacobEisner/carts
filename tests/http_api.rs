//! HTTP contract tests against the in-memory repository.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use carts::http::{AppState, JSON_CONTENT_TYPE, app};
use carts::metrics::Metrics;
use carts::repo::{MemoryRepository, Repository};
use carts::service::CartService;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

struct TestApp {
    state: AppState,
    repo: Arc<MemoryRepository>,
}

struct Reply {
    status: StatusCode,
    content_type: Option<String>,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.body))
    }
}

impl TestApp {
    fn new() -> TestApp {
        let repo = Arc::new(MemoryRepository::new());
        TestApp {
            state: AppState {
                service: CartService::new(repo.clone()),
                metrics: Metrics::new(),
            },
            repo,
        }
    }

    async fn send(&self, req: Request<Body>) -> Reply {
        let resp = app(self.state.clone()).oneshot(req).await.unwrap();
        let status = resp.status();
        let content_type = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .map(|v| v.to_str().unwrap().to_string());
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            content_type,
            body: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }

    async fn call(&self, method: &str, uri: &str) -> Reply {
        self.send(
            Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
    }

    async fn call_json(&self, method: &str, uri: &str, body: Value) -> Reply {
        self.call_raw(method, uri, Some("application/json"), &body.to_string())
            .await
    }

    async fn call_raw(&self, method: &str, uri: &str, ct: Option<&str>, body: &str) -> Reply {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some(ct) = ct {
            b = b.header(header::CONTENT_TYPE, ct);
        }
        self.send(b.body(Body::from(body.to_string())).unwrap())
            .await
    }
}

fn assert_spring_error(r: &Reply, status: u16, exception: Option<&str>, message: &str, path: &str) {
    assert_eq!(r.status.as_u16(), status, "{}", r.body);
    let expected_ct = if status == 404 {
        "application/hal+json;charset=UTF-8"
    } else {
        JSON_CONTENT_TYPE
    };
    assert_eq!(r.content_type.as_deref(), Some(expected_ct));
    let v = r.json();
    assert!(v["timestamp"].is_i64());
    assert_eq!(v["status"], status);
    assert_eq!(
        v["error"],
        StatusCode::from_u16(status)
            .unwrap()
            .canonical_reason()
            .unwrap()
    );
    assert_eq!(v.get("exception").and_then(Value::as_str), exception);
    assert!(
        v["message"].as_str().unwrap().contains(message),
        "{}",
        r.body
    );
    assert_eq!(v["path"], path);
}

#[tokio::test]
async fn get_cart_creates_and_returns_customer_id() {
    let t = TestApp::new();
    let r = t.call("GET", "/carts/c1").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.content_type.as_deref(), Some(JSON_CONTENT_TYPE));
    assert_eq!(r.body, r#"{"customerId":"c1"}"#);
    assert_eq!(t.repo.cart_count(), 1);
}

#[tokio::test]
async fn suffix_and_trailing_slash_like_spring() {
    let t = TestApp::new();
    assert_eq!(
        t.call("GET", "/carts/c1.json").await.body,
        r#"{"customerId":"c1"}"#
    );
    assert_eq!(
        t.call("GET", "/carts/a.b.c").await.body,
        r#"{"customerId":"a.b"}"#
    );
    assert_eq!(
        t.call("GET", "/carts/c1/").await.body,
        r#"{"customerId":"c1"}"#
    );
    assert_eq!(t.call("GET", "/carts/c1/items/").await.body, "[]");
    // the items routes keep dots
    assert_eq!(t.call("GET", "/carts/a.b/items").await.body, "[]");
    assert!(t.repo.find_cart("a.b").await.unwrap().is_some());
}

#[tokio::test]
async fn item_lifecycle() {
    let t = TestApp::new();
    let r = t
        .call_json(
            "POST",
            "/carts/c1/items",
            json!({"itemId": "a1", "unitPrice": 99.99}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(r.content_type.as_deref(), Some(JSON_CONTENT_TYPE));
    let created = r.json();
    let id = created["id"].as_str().unwrap().to_string();
    assert_eq!(id.len(), 24);
    assert_eq!(
        r.body,
        format!(r#"{{"id":"{id}","itemId":"a1","quantity":1,"unitPrice":99.99}}"#)
    );

    // posting the same itemId increments the quantity, ignoring the body's
    let r = t
        .call_json(
            "POST",
            "/carts/c1/items",
            json!({"itemId": "a1", "quantity": 5, "unitPrice": 1}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(
        r.json(),
        json!({"id": id, "itemId": "a1", "quantity": 2, "unitPrice": 99.99})
    );

    let r = t.call("GET", "/carts/c1/items/a1").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["quantity"], 2);

    let r = t
        .call_json(
            "PATCH",
            "/carts/c1/items",
            json!({"itemId": "a1", "quantity": 7, "unitPrice": 3}),
        )
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.body, "");
    assert_eq!(r.content_type, None);

    let r = t.call("GET", "/carts/c1/items").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        r.json(),
        json!([{"id": id, "itemId": "a1", "quantity": 7, "unitPrice": 99.99}])
    );

    let r = t.call("DELETE", "/carts/c1/items/a1").await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.body, "");
    assert_eq!(t.call("GET", "/carts/c1/items").await.body, "[]");
    assert_eq!(t.repo.item_count(), 0);
}

#[tokio::test]
async fn missing_items_are_500_like_java() {
    let t = TestApp::new();
    let r = t.call("GET", "/carts/c1/items/nope").await;
    assert_spring_error(
        &r,
        500,
        Some("java.lang.IllegalArgumentException"),
        "Cannot find item in cart",
        "/carts/c1/items/nope",
    );
    let r = t.call("DELETE", "/carts/c1/items/nope").await;
    assert_spring_error(
        &r,
        500,
        Some("java.lang.IllegalArgumentException"),
        "Cannot find item in cart",
        "/carts/c1/items/nope",
    );
    let r = t
        .call_json("PATCH", "/carts/c1/items", json!({"itemId": "zz"}))
        .await;
    assert_spring_error(
        &r,
        500,
        Some("java.lang.IllegalArgumentException"),
        "Cannot find item in cart",
        "/carts/c1/items",
    );
}

#[tokio::test]
async fn request_body_validation() {
    let t = TestApp::new();
    let p = "/carts/c1/items";
    let r = t
        .call_raw("POST", p, Some("text/plain"), r#"{"itemId":"a"}"#)
        .await;
    assert_spring_error(
        &r,
        415,
        Some("org.springframework.web.HttpMediaTypeNotSupportedException"),
        "Content type 'text/plain' not supported",
        p,
    );
    let r = t.call_raw("POST", p, None, r#"{"itemId":"a"}"#).await;
    assert_spring_error(
        &r,
        415,
        Some("org.springframework.web.HttpMediaTypeNotSupportedException"),
        "Content type 'null' not supported",
        p,
    );
    let r = t.call_raw("POST", p, Some("application/json"), "  ").await;
    assert_spring_error(
        &r,
        400,
        Some("org.springframework.http.converter.HttpMessageNotReadableException"),
        "No content to map due to end-of-input",
        p,
    );
    let r = t
        .call_raw("PATCH", p, Some("application/x-www-form-urlencoded"), "a=b")
        .await;
    assert_eq!(r.status.as_u16(), 415);
    let r = t
        .call_raw("POST", p, Some("application/json"), "{bad")
        .await;
    assert_spring_error(
        &r,
        400,
        Some("org.springframework.http.converter.HttpMessageNotReadableException"),
        "Could not read document",
        p,
    );
    let r = t.call_raw("POST", p, Some("application/json"), "").await;
    assert_spring_error(
        &r,
        400,
        Some("org.springframework.http.converter.HttpMessageNotReadableException"),
        "Required request body is missing",
        p,
    );
    let r = t.call_raw("POST", p, Some("application/json"), "[]").await;
    assert_eq!(r.status.as_u16(), 400);
    let r = t.call_json("POST", p, json!({"itemId": null})).await;
    assert_spring_error(
        &r,
        500,
        Some("javax.validation.ConstraintViolationException"),
        "No message available",
        p,
    );
    // charset parameter is accepted, coercions match Jackson
    let r = t
        .call_raw(
            "POST",
            p,
            Some("application/json;charset=UTF-8"),
            r#"{"itemId":5,"quantity":"3","unitPrice":"1.5","x":1}"#,
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    let v = r.json();
    assert_eq!(
        (
            v["itemId"].clone(),
            v["quantity"].clone(),
            v["unitPrice"].clone()
        ),
        (json!("5"), json!(3), json!(1.5))
    );
    let r = t.call_json("POST", p, json!({})).await;
    assert_eq!(r.json()["itemId"], "");
    assert_eq!(r.json()["unitPrice"], json!(0.0));
    assert!(r.body.contains(r#""unitPrice":0.0"#));
    let r = t
        .call_json("POST", p, json!({"id": "abc", "itemId": "b4"}))
        .await;
    assert_eq!(
        r.json(),
        json!({"id": "abc", "itemId": "b4", "quantity": 1, "unitPrice": 0.0})
    );
}

#[tokio::test]
async fn delete_cart_is_202_even_when_missing() {
    let t = TestApp::new();
    t.call_json("POST", "/carts/c1/items", json!({"itemId": "a"}))
        .await;
    let r = t.call("DELETE", "/carts/c1").await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.body, "");
    assert_eq!(t.repo.cart_count(), 0);
    assert_eq!(
        t.call("DELETE", "/carts/never").await.status,
        StatusCode::ACCEPTED
    );
    assert_eq!(t.repo.cart_count(), 0);
}

#[tokio::test]
async fn merge_carts() {
    let t = TestApp::new();
    t.call_json(
        "POST",
        "/carts/cust/items",
        json!({"itemId": "a", "quantity": 3}),
    )
    .await;
    t.call_json("POST", "/carts/sess/items", json!({"itemId": "a"}))
        .await;
    t.call_json("POST", "/carts/sess/items", json!({"itemId": "s"}))
        .await;

    let r = t.call("GET", "/carts/cust/merge").await;
    assert_spring_error(
        &r,
        400,
        Some("org.springframework.web.bind.MissingServletRequestParameterException"),
        "Required String parameter 'sessionId' is not present",
        "/carts/cust/merge",
    );

    let r = t.call("GET", "/carts/cust/merge?sessionId=sess").await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.body, "");
    let items = t.call("GET", "/carts/cust/items").await.json();
    let ids: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["itemId"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, ["a", "a", "s"]);
    assert_eq!(t.call("GET", "/carts/sess/items").await.body, "[]");
}

#[tokio::test]
async fn unknown_routes_and_methods() {
    let t = TestApp::new();
    let r = t.call("GET", "/nothing").await;
    assert_spring_error(&r, 404, None, "No message available", "/nothing");
    let r = t.call("GET", "/carts").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = t.call("PUT", "/carts/c1").await;
    assert_spring_error(
        &r,
        405,
        Some("org.springframework.web.HttpRequestMethodNotSupportedException"),
        "Request method 'PUT' not supported",
        "/carts/c1",
    );
    let r = t.call("POST", "/carts/c1").await;
    assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn health_reports_database_state() {
    let t = TestApp::new();
    let r = t.call("GET", "/health").await;
    assert_eq!(r.status, StatusCode::OK);
    let v = r.json();
    let h = v["health"].as_array().unwrap();
    assert_eq!(h.len(), 2);
    assert_eq!(
        (h[0]["service"].as_str(), h[0]["status"].as_str()),
        (Some("carts"), Some("OK"))
    );
    assert_eq!(
        (h[1]["service"].as_str(), h[1]["status"].as_str()),
        (Some("carts-db"), Some("OK"))
    );
    let date = h[0]["date"].as_str().unwrap();
    assert!(chrono::DateTime::parse_from_rfc3339(date).is_ok(), "{date}");
    assert!(date.ends_with('Z') && date.len() == 24, "{date}");

    t.repo.set_down(true);
    let v = t.call("GET", "/health").await.json();
    assert_eq!(v["health"][0]["status"], "OK");
    assert_eq!(v["health"][1]["status"], "err");
    // API calls fail with a 500 while the database is down
    assert_eq!(t.call("GET", "/carts/c1").await.status.as_u16(), 500);
}

#[tokio::test]
async fn metrics_histogram() {
    let t = TestApp::new();
    t.call("GET", "/carts/c1").await;
    t.call("GET", "/carts/c1/items").await;
    t.call("GET", "/carts/c1/items/x").await;
    t.call("GET", "/health").await;
    t.call("GET", "/nothing").await;
    let r = t.call("GET", "/metrics").await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.content_type.unwrap().starts_with("text/plain"));
    let m = r.body;
    assert!(
        m.contains("# TYPE request_duration_seconds histogram"),
        "{m}"
    );
    for line in [
        r#"request_duration_seconds_count{method="GET",path="/carts/{customerId}",route="/carts/{customerId}",service="carts",status_code="200"} 1"#,
        r#"request_duration_seconds_count{method="GET",path="/carts/{customerId}/items",route="/carts/{customerId}/items",service="carts",status_code="200"} 1"#,
        r#"request_duration_seconds_count{method="GET",path="/carts/{customerId}/items/{itemId}",route="/carts/{customerId}/items/{itemId}",service="carts",status_code="500"} 1"#,
        r#"request_duration_seconds_count{method="GET",path="/health",route="/health",service="carts",status_code="200"} 1"#,
        r#"le="0.005""#,
        r#"le="0.075""#,
        r#"le="7.5""#,
        r#"le="10""#,
    ] {
        assert!(m.contains(line), "missing {line} in\n{m}");
    }
    assert!(!m.contains("/nothing"));
    assert!(!m.contains(r#"route="/metrics""#));
}
