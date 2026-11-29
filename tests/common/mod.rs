#![allow(dead_code)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use tower::ServiceExt;

pub struct Resp {
    pub status: StatusCode,
    pub content_type: String,
    pub allow: Option<String>,
    pub body: String,
}

impl Resp {
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("bad json {e}: {}", self.body))
    }
}

pub async fn call(app: &Router, method: &str, uri: &str, body: Option<&str>) -> Resp {
    call_ct(app, method, uri, body, "application/json").await
}

pub async fn call_ct(app: &Router, method: &str, uri: &str, body: Option<&str>, ct: &str) -> Resp {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "carts");
    if body.is_some() {
        req = req.header("content-type", ct);
    }
    let req = req
        .body(
            body.map(|b| Body::from(b.to_string()))
                .unwrap_or_else(Body::empty),
        )
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let header = |n: &str| {
        resp.headers()
            .get(n)
            .map(|v| v.to_str().unwrap().to_string())
    };
    let content_type = header("content-type").unwrap_or_default();
    let allow = header("allow");
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    Resp {
        status,
        content_type,
        allow,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

/// Exercise the full cart flow used by the front-end and orders against any
/// store and verify the Java-compatible responses.
pub async fn cart_flow(app: &Router, cust: &str) {
    let r = call(app, "GET", &format!("/carts/{cust}"), None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.content_type, "application/json;charset=UTF-8");
    assert_eq!(r.body, format!(r#"{{"customerId":"{cust}"}}"#));

    let r = call(app, "GET", &format!("/carts/{cust}/items"), None).await;
    assert_eq!((r.status, r.body.as_str()), (StatusCode::OK, "[]"));

    let items = format!("/carts/{cust}/items");
    let r = call(
        app,
        "POST",
        &items,
        Some(r#"{"itemId":"abc","unitPrice":9.99}"#),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED);
    let j = r.json();
    let id = j["id"].as_str().unwrap().to_string();
    assert_eq!(id.len(), 24);
    assert_eq!(
        r.body,
        format!(r#"{{"id":"{id}","itemId":"abc","quantity":1,"unitPrice":9.99}}"#)
    );

    // Second add increments the quantity, keeps the id.
    let r = call(
        app,
        "POST",
        &items,
        Some(r#"{"itemId":"abc","unitPrice":9.99}"#),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(
        r.body,
        format!(r#"{{"id":"{id}","itemId":"abc","quantity":2,"unitPrice":9.99}}"#)
    );

    let r = call(
        app,
        "POST",
        &items,
        Some(r#"{"itemId":"def","unitPrice":2,"quantity":3}"#),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert!(r
        .body
        .ends_with(r#""itemId":"def","quantity":3,"unitPrice":2.0}"#));

    let r = call(app, "GET", &items, None).await;
    assert_eq!(r.status, StatusCode::OK);
    let arr = r.json();
    assert_eq!(arr.as_array().unwrap().len(), 2);
    assert_eq!(arr[0]["quantity"], 2);
    assert_eq!(arr[1]["itemId"], "def");

    let r = call(app, "GET", &format!("{items}/abc"), None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["quantity"], 2);

    let r = call(app, "GET", &format!("{items}/nope"), None).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);
    let j = r.json();
    assert_eq!(j["exception"], "java.lang.IllegalArgumentException");
    assert_eq!(j["message"], "Cannot find item in cart");
    assert_eq!(j["path"], format!("{items}/nope"));

    let r = call(
        app,
        "PATCH",
        &items,
        Some(r#"{"itemId":"abc","quantity":7}"#),
    )
    .await;
    assert_eq!((r.status, r.body.as_str()), (StatusCode::ACCEPTED, ""));
    let r = call(app, "GET", &format!("{items}/abc"), None).await;
    assert_eq!(r.json()["quantity"], 7);
    assert_eq!(r.json()["unitPrice"], 9.99);

    let r = call(
        app,
        "PATCH",
        &items,
        Some(r#"{"itemId":"nope","quantity":7}"#),
    )
    .await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);

    let r = call(app, "DELETE", &format!("{items}/def"), None).await;
    assert_eq!((r.status, r.body.as_str()), (StatusCode::ACCEPTED, ""));
    let r = call(app, "DELETE", &format!("{items}/def"), None).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);

    // Merge a session cart into the customer cart.
    let sess = format!("{cust}-session");
    let r = call(
        app,
        "POST",
        &format!("/carts/{sess}/items"),
        Some(r#"{"itemId":"s1","unitPrice":1.5}"#),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED);
    let r = call(
        app,
        "GET",
        &format!("/carts/{cust}/merge?sessionId={sess}"),
        None,
    )
    .await;
    assert_eq!((r.status, r.body.as_str()), (StatusCode::ACCEPTED, ""));
    let r = call(app, "GET", &items, None).await;
    let ids: Vec<String> = r
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["itemId"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, ["abc", "s1"]);
    let r = call(app, "GET", &format!("/carts/{sess}/items"), None).await;
    assert_eq!(r.body, "[]");

    let r = call(app, "DELETE", &format!("/carts/{cust}"), None).await;
    assert_eq!((r.status, r.body.as_str()), (StatusCode::ACCEPTED, ""));
    let r = call(app, "GET", &items, None).await;
    assert_eq!(r.body, "[]");
}
