//! HTTP routes, mirroring the Spring MVC controllers of the Java service
//! (`CartsController`, `ItemsController`, `HealthCheckController`) and the
//! read-only part of the Spring Data REST `items` repository export.
#![allow(clippy::result_large_err)] // handlers short-circuit with ready-made error Responses

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{OriginalUri, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, MethodRouter};
use axum::Router;
use chrono::{SecondsFormat, Utc};

use crate::json::J;
use crate::metrics;
use crate::model::{id_from_string, id_to_string, parse_item, Item};
use crate::store::{Store, StoreError};

pub type AppState = Arc<dyn Store>;

const JSON: &str = "application/json;charset=UTF-8";
const HAL_JSON: &str = "application/hal+json;charset=UTF-8";
const NOT_FOUND_IN_CART: &str = "Cannot find item in cart";

/// Build the application router.
pub fn app(store: AppState) -> Router {
    metrics::init();
    Router::new()
        .route(
            "/carts/:customerId",
            allow(get(get_cart).delete(delete_cart), "GET, DELETE"),
        )
        .route("/carts/:customerId/merge", allow(get(merge), "GET"))
        .route(
            "/carts/:customerId/items",
            allow(
                get(get_items).post(add_item).patch(update_item),
                "GET, POST, PATCH",
            ),
        )
        .route(
            "/carts/:customerId/items/:itemId",
            allow(get(get_item).delete(remove_item), "GET, DELETE"),
        )
        .route("/health", allow(get(health), "GET"))
        .route("/metrics", allow(get(metrics_handler), "GET"))
        .route("/", allow(get(hal_root), "GET"))
        .route("/items", allow(get(hal_items), "GET"))
        .route("/items/:id", allow(get(hal_item), "GET"))
        .route_layer(axum::middleware::from_fn(metrics::track))
        .fallback(not_found)
        .with_state(store)
}

fn allow(r: MethodRouter<AppState>, methods: &'static str) -> MethodRouter<AppState> {
    r.fallback(
        move |method: Method, OriginalUri(uri): OriginalUri| async move {
            let mut resp = error(
                StatusCode::METHOD_NOT_ALLOWED,
                "org.springframework.web.HttpRequestMethodNotSupportedException",
                &format!("Request method '{method}' not supported"),
                uri.path(),
            );
            resp.headers_mut()
                .insert(header::ALLOW, HeaderValue::from_static(methods));
            resp
        },
    )
}

// ---------------------------------------------------------------- helpers

fn json_response(status: StatusCode, content_type: &'static str, body: String) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, HeaderValue::from_static(content_type))],
        body,
    )
        .into_response()
}

fn ok_json(status: StatusCode, j: J) -> Response {
    json_response(status, JSON, j.compact())
}

fn reason(status: StatusCode) -> &'static str {
    status.canonical_reason().unwrap_or("Unknown")
}

/// Spring Boot `BasicErrorController` style error body.
pub fn error(status: StatusCode, exception: &str, message: &str, path: &str) -> Response {
    let body = J::obj(vec![
        ("timestamp", J::int(Utc::now().timestamp_millis())),
        ("status", J::int(status.as_u16() as i64)),
        ("error", J::str(reason(status))),
        ("exception", J::str(exception)),
        ("message", J::str(message)),
        ("path", J::str(path)),
    ]);
    ok_json(status, body)
}

fn store_error(e: StoreError, path: &str) -> Response {
    tracing::error!(error = %e, path, "database error");
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "org.springframework.dao.DataAccessResourceFailureException",
        &e.0,
        path,
    )
}

fn item_not_found(path: &str) -> Response {
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "java.lang.IllegalArgumentException",
        NOT_FOUND_IN_CART,
        path,
    )
}

type Res = Result<Response, Response>;

fn flatten(r: Res) -> Response {
    r.unwrap_or_else(|e| e)
}

/// Checks the request content type against `consumes = application/json`
/// and parses the item body.
fn read_item(
    headers: &HeaderMap,
    body: &Bytes,
    path: &str,
    method_sig: &str,
) -> Result<Item, Response> {
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let mime = ct
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if mime != "application/json" {
        return Err(error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "org.springframework.web.HttpMediaTypeNotSupportedException",
            &format!("Content type '{ct}' not supported"),
            path,
        ));
    }
    if body.iter().all(|b| b.is_ascii_whitespace()) {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "org.springframework.http.converter.HttpMessageNotReadableException",
            &format!("Required request body is missing: {method_sig}"),
            path,
        ));
    }
    parse_item(body).map_err(|e| {
        error(
            StatusCode::BAD_REQUEST,
            "org.springframework.http.converter.HttpMessageNotReadableException",
            &e.0,
            path,
        )
    })
}

// ---------------------------------------------------------------- carts

async fn get_cart(
    State(store): State<AppState>,
    Path(customer_id): Path<String>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    match store.find_or_create_cart(&customer_id).await {
        Ok(cart) => ok_json(
            StatusCode::OK,
            J::obj(vec![("customerId", J::str(cart.customer_id))]),
        ),
        Err(e) => store_error(e, uri.path()),
    }
}

async fn delete_cart(
    State(store): State<AppState>,
    Path(customer_id): Path<String>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let path = uri.path();
    flatten(
        async {
            let cart = store
                .find_or_create_cart(&customer_id)
                .await
                .map_err(|e| store_error(e, path))?;
            store
                .delete_cart(&cart.id)
                .await
                .map_err(|e| store_error(e, path))?;
            Ok(StatusCode::ACCEPTED.into_response())
        }
        .await,
    )
}

async fn merge(
    State(store): State<AppState>,
    Path(customer_id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let path = uri.path();
    let Some(session_id) = q.get("sessionId") else {
        return error(
            StatusCode::BAD_REQUEST,
            "org.springframework.web.bind.MissingServletRequestParameterException",
            "Required String parameter 'sessionId' is not present",
            path,
        );
    };
    tracing::debug!(%customer_id, %session_id, "merge carts");
    flatten(
        async {
            let se = |e| store_error(e, path);
            let session = store.find_or_create_cart(session_id).await.map_err(se)?;
            let customer = store.find_or_create_cart(&customer_id).await.map_err(se)?;
            store
                .push_cart_items(&customer.id, &session.items)
                .await
                .map_err(se)?;
            store.delete_cart(&session.id).await.map_err(se)?;
            Ok(StatusCode::ACCEPTED.into_response())
        }
        .await,
    )
}

// ---------------------------------------------------------------- items

async fn get_items(
    State(store): State<AppState>,
    Path(customer_id): Path<String>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let path = uri.path();
    flatten(
        async {
            let se = |e| store_error(e, path);
            let cart = store.find_or_create_cart(&customer_id).await.map_err(se)?;
            let items = store.load_items(&cart.items).await.map_err(se)?;
            let arr = items
                .iter()
                .map(|i| i.as_ref().map(Item::to_json).unwrap_or(J::Null))
                .collect();
            Ok(ok_json(StatusCode::OK, J::Arr(arr)))
        }
        .await,
    )
}

async fn get_item(
    State(store): State<AppState>,
    Path((customer_id, item_id)): Path<(String, String)>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let path = uri.path();
    flatten(
        async {
            let se = |e| store_error(e, path);
            let cart = store.find_or_create_cart(&customer_id).await.map_err(se)?;
            let items = store.load_items(&cart.items).await.map_err(se)?;
            let found = items
                .into_iter()
                .flatten()
                .find(|i| i.same_item_id(Some(&item_id)))
                .ok_or_else(|| item_not_found(path))?;
            Ok(ok_json(StatusCode::OK, found.to_json()))
        }
        .await,
    )
}

async fn add_item(
    State(store): State<AppState>,
    Path(customer_id): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = uri.path();
    flatten(
        async {
            let item = read_item(
                &headers,
                &body,
                path,
                "public works.weave.socks.cart.entities.Item works.weave.socks.cart.controllers.ItemsController.addToCart(java.lang.String,works.weave.socks.cart.entities.Item)",
            )?;
            let se = |e| store_error(e, path);
            let cart = store.find_or_create_cart(&customer_id).await.map_err(se)?;
            let items = store.load_items(&cart.items).await.map_err(se)?;
            let found = items
                .into_iter()
                .flatten()
                .find(|i| i.same_item_id(item.item_id.as_deref()));
            match found {
                Some(existing) => {
                    let updated = Item {
                        quantity: existing.quantity + 1,
                        ..existing
                    };
                    tracing::debug!(%customer_id, ?updated, "found item in cart, incrementing");
                    let saved = store.save_item(&updated).await.map_err(se)?;
                    Ok(ok_json(StatusCode::CREATED, saved.to_json()))
                }
                None => {
                    if item.item_id.is_none() {
                        return Err(error(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "javax.validation.ConstraintViolationException",
                            "No message available",
                            path,
                        ));
                    }
                    let saved = store.save_item(&item).await.map_err(se)?;
                    tracing::debug!(%customer_id, ?saved, "creating item");
                    let id = saved.id.clone().expect("saved item has an id");
                    store
                        .push_cart_items(&cart.id, std::slice::from_ref(&id))
                        .await
                        .map_err(se)?;
                    Ok(ok_json(StatusCode::CREATED, saved.to_json()))
                }
            }
        }
        .await,
    )
}

async fn update_item(
    State(store): State<AppState>,
    Path(customer_id): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = uri.path();
    flatten(
        async {
            let item = read_item(
                &headers,
                &body,
                path,
                "public void works.weave.socks.cart.controllers.ItemsController.updateItem(java.lang.String,works.weave.socks.cart.entities.Item)",
            )?;
            let se = |e| store_error(e, path);
            let cart = store.find_or_create_cart(&customer_id).await.map_err(se)?;
            let items = store.load_items(&cart.items).await.map_err(se)?;
            let found = items
                .into_iter()
                .flatten()
                .find(|i| i.same_item_id(item.item_id.as_deref()))
                .ok_or_else(|| item_not_found(path))?;
            let merged = Item {
                quantity: item.quantity,
                ..found
            };
            store.save_item(&merged).await.map_err(se)?;
            Ok(StatusCode::ACCEPTED.into_response())
        }
        .await,
    )
}

async fn remove_item(
    State(store): State<AppState>,
    Path((customer_id, item_id)): Path<(String, String)>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let path = uri.path();
    flatten(
        async {
            let se = |e| store_error(e, path);
            let cart = store.find_or_create_cart(&customer_id).await.map_err(se)?;
            let items = store.load_items(&cart.items).await.map_err(se)?;
            let idx = items
                .iter()
                .position(|i| i.as_ref().is_some_and(|i| i.same_item_id(Some(&item_id))))
                .ok_or_else(|| item_not_found(path))?;
            let found = items[idx].clone().expect("matched item present");
            let mut refs = cart.items.clone();
            refs.remove(idx);
            store.set_cart_items(&cart.id, &refs).await.map_err(se)?;
            if let Some(id) = &found.id {
                store.delete_item(id).await.map_err(se)?;
            }
            Ok(StatusCode::ACCEPTED.into_response())
        }
        .await,
    )
}

// ---------------------------------------------------------------- health / metrics

async fn health(State(store): State<AppState>) -> Response {
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let db_status = match store.ping().await {
        Ok(()) => "OK",
        Err(e) => {
            tracing::warn!(error = %e, "health check: database unavailable");
            "err"
        }
    };
    let check = |service: &str, status: &str| {
        J::obj(vec![
            ("service", J::str(service)),
            ("status", J::str(status)),
            ("date", J::str(now.clone())),
        ])
    };
    ok_json(
        StatusCode::OK,
        J::obj(vec![(
            "health",
            J::Arr(vec![check("carts", "OK"), check("carts-db", db_status)]),
        )]),
    )
}

async fn metrics_handler() -> Response {
    (
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; version=0.0.4;charset=utf-8"),
        )],
        metrics::render(),
    )
        .into_response()
}

async fn not_found(OriginalUri(uri): OriginalUri) -> Response {
    let body = J::obj(vec![
        ("timestamp", J::int(Utc::now().timestamp_millis())),
        ("status", J::int(404)),
        ("error", J::str("Not Found")),
        ("message", J::str("No message available")),
        ("path", J::str(uri.path())),
    ]);
    json_response(StatusCode::NOT_FOUND, HAL_JSON, body.compact())
}

// ---------------------------------------------------------------- Spring Data REST (read-only)

fn base_url(headers: &HeaderMap) -> String {
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("localhost");
    format!("http://{host}")
}

fn href(url: String) -> J {
    J::obj(vec![("href", J::Str(url))])
}

fn hal_item_json(item: &Item, base: &str) -> J {
    let self_url = format!(
        "{base}/items/{}",
        item.id.as_ref().map(id_to_string).unwrap_or_default()
    );
    J::obj(vec![
        (
            "itemId",
            item.item_id.clone().map(J::Str).unwrap_or(J::Null),
        ),
        ("quantity", J::int(item.quantity as i64)),
        ("unitPrice", J::float(item.unit_price)),
        (
            "_links",
            J::obj(vec![
                ("self", href(self_url.clone())),
                ("item", href(self_url)),
            ]),
        ),
    ])
}

async fn hal_root(headers: HeaderMap) -> Response {
    let base = base_url(&headers);
    let body = J::obj(vec![(
        "_links",
        J::obj(vec![
            (
                "items",
                J::obj(vec![
                    ("href", J::Str(format!("{base}/items{{?page,size,sort}}"))),
                    ("templated", J::Bool(true)),
                ]),
            ),
            ("profile", href(format!("{base}/profile"))),
        ]),
    )]);
    json_response(StatusCode::OK, HAL_JSON, body.pretty())
}

async fn hal_items(
    State(store): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let base = base_url(&headers);
    let page: u64 = q.get("page").and_then(|p| p.parse().ok()).unwrap_or(0);
    let size: u64 = q
        .get("size")
        .and_then(|p| p.parse().ok())
        .filter(|s| *s > 0)
        .unwrap_or(20)
        .min(1000);
    let (items, total) = match store.list_items(page * size, size as i64).await {
        Ok(r) => r,
        Err(e) => return store_error(e, uri.path()),
    };
    let total_pages = total.div_ceil(size);
    let page_url = |p: u64| format!("{base}/items?page={p}&size={size}");
    let mut links = Vec::new();
    if total_pages > 1 {
        links.push(("first", href(page_url(0))));
        if page > 0 {
            links.push(("prev", href(page_url(page - 1))));
        }
    }
    links.push(("self", href(format!("{base}/items"))));
    if total_pages > 1 {
        if page + 1 < total_pages {
            links.push(("next", href(page_url(page + 1))));
        }
        links.push(("last", href(page_url(total_pages - 1))));
    }
    links.push(("profile", href(format!("{base}/profile/items"))));
    let body = J::obj(vec![
        (
            "_embedded",
            J::obj(vec![(
                "items",
                J::Arr(items.iter().map(|i| hal_item_json(i, &base)).collect()),
            )]),
        ),
        ("_links", J::obj(links)),
        (
            "page",
            J::obj(vec![
                ("size", J::int(size as i64)),
                ("totalElements", J::int(total as i64)),
                ("totalPages", J::int(total_pages as i64)),
                ("number", J::int(page as i64)),
            ]),
        ),
    ]);
    json_response(StatusCode::OK, HAL_JSON, body.pretty())
}

async fn hal_item(
    State(store): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    match store.find_item(&id_from_string(&id)).await {
        Ok(Some(item)) => json_response(
            StatusCode::OK,
            HAL_JSON,
            hal_item_json(&item, &base_url(&headers)).pretty(),
        ),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => store_error(e, uri.path()),
    }
}
