//! HTTP API. Routes, status codes, headers and bodies match the Spring Boot carts service,
//! including its Spring Data REST `/items` resource and Spring-style error bodies.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{MatchedPath, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::{Value, json};
use tower::Layer;
use tower_http::normalize_path::{NormalizePath, NormalizePathLayer};

use crate::metrics::{Metrics, SERVICE_NAME};
use crate::model::{Item, JavaFloat};
use crate::service::{CartError, CartService};
use crate::store::{PageRequest, Sort, SortField};

pub const JSON: &str = "application/json;charset=UTF-8";
pub const HAL_JSON: &str = "application/hal+json;charset=UTF-8";
pub const ALPS_JSON: &str = "application/alps+json;charset=UTF-8";
pub const PROMETHEUS_TEXT: &str = "text/plain; version=0.0.4; charset=utf-8";

const HEALTH_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_PAGE_SIZE: u64 = 20;
const MAX_PAGE_SIZE: u64 = 1000;

#[derive(Clone)]
pub struct AppState {
    pub service: Arc<CartService>,
    pub metrics: Arc<Metrics>,
}

#[derive(Clone)]
struct RouteTemplate(String);

/// Builds the service with Spring's trailing-slash matching (`/carts/1/` == `/carts/1`).
pub fn app(state: AppState) -> NormalizePath<Router> {
    NormalizePathLayer::trim_trailing_slash().layer(router(state))
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/metrics", get(metrics))
        .route("/carts/{customerId}", get(get_cart).delete(delete_cart))
        .route("/carts/{customerId}/merge", get(merge_carts))
        .route(
            "/carts/{customerId}/items",
            get(get_items).post(add_item).patch(update_item),
        )
        .route(
            "/carts/{customerId}/items/{itemId}",
            get(get_item).delete(remove_item),
        )
        .route("/", get(rest_root))
        .route("/profile", get(profile))
        .route("/profile/items", get(profile_items))
        .route("/items", get(list_items).post(create_item))
        .route(
            "/items/{id}",
            get(get_item_resource)
                .put(put_item_resource)
                .patch(patch_item_resource)
                .delete(delete_item_resource),
        )
        .route_layer(middleware::from_fn(tag_route))
        .fallback(not_found)
        .layer(middleware::from_fn_with_state(state.clone(), observe))
        .with_state(state)
}

async fn tag_route(matched: MatchedPath, req: Request, next: Next) -> Response {
    let template = matched.as_str().to_string();
    let mut res = next.run(req).await;
    res.extensions_mut().insert(RouteTemplate(template));
    res
}

/// Records request metrics and turns axum's bare 405 responses into Spring-style errors.
async fn observe(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let start = Instant::now();
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let mut res = next.run(req).await;
    if res.status() == StatusCode::METHOD_NOT_ALLOWED {
        let allow = res.headers().get(header::ALLOW).cloned();
        res = error_response(
            StatusCode::METHOD_NOT_ALLOWED,
            Some("org.springframework.web.HttpRequestMethodNotSupportedException"),
            &format!("Request method '{method}' not supported"),
            &path,
            JSON,
        );
        if let Some(allow) = allow {
            res.headers_mut().insert(header::ALLOW, allow);
        }
    }
    if let Some(RouteTemplate(route)) = res.extensions().get::<RouteTemplate>()
        && route != "/metrics"
    {
        state.metrics.observe(
            method.as_str(),
            route,
            res.status().as_u16(),
            start.elapsed().as_secs_f64(),
        );
    }
    res
}

fn timestamp_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Spring Boot's default error body.
pub fn error_response(
    status: StatusCode,
    exception: Option<&str>,
    message: &str,
    path: &str,
    content_type: &'static str,
) -> Response {
    let mut body = serde_json::Map::new();
    body.insert("timestamp".into(), json!(timestamp_millis()));
    body.insert("status".into(), json!(status.as_u16()));
    body.insert(
        "error".into(),
        json!(status.canonical_reason().unwrap_or("Error")),
    );
    if let Some(exception) = exception {
        body.insert("exception".into(), json!(exception));
    }
    body.insert("message".into(), json!(message));
    body.insert("path".into(), json!(path));
    let mut res = with_body(status, content_type, Value::Object(body).to_string());
    if status.is_server_error() || status == StatusCode::BAD_REQUEST {
        res.headers_mut()
            .insert(header::CONNECTION, HeaderValue::from_static("close"));
    }
    res
}

fn with_body(status: StatusCode, content_type: &'static str, body: String) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, HeaderValue::from_static(content_type))],
        body,
    )
        .into_response()
}

fn json_response<T: serde::Serialize>(status: StatusCode, value: &T) -> Response {
    with_body(
        status,
        JSON,
        serde_json::to_string(value).unwrap_or_else(|_| "null".into()),
    )
}

fn hal_response(status: StatusCode, value: Value) -> Response {
    with_body(status, HAL_JSON, value.to_string())
}

fn empty(status: StatusCode) -> Response {
    (status, Body::empty()).into_response()
}

fn cart_error(err: CartError, path: &str) -> Response {
    match err {
        CartError::ItemNotFound => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            Some("java.lang.IllegalArgumentException"),
            "Cannot find item in cart",
            path,
            JSON,
        ),
        CartError::Validation => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            Some("javax.validation.ConstraintViolationException"),
            "No message available",
            path,
            JSON,
        ),
        CartError::Store(e) => {
            tracing::error!("store error on {path}: {e:#}");
            error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                Some("org.springframework.dao.DataAccessResourceFailureException"),
                &format!("{e:#}"),
                path,
                JSON,
            )
        }
    }
}

async fn not_found(uri: Uri) -> Response {
    error_response(
        StatusCode::NOT_FOUND,
        None,
        "No message available",
        uri.path(),
        HAL_JSON,
    )
}

/// `produces = application/json` handlers answer 406 when the client cannot accept JSON.
fn accepts_json(headers: &HeaderMap) -> bool {
    let values: Vec<&str> = headers
        .get_all(header::ACCEPT)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    if values.is_empty() {
        return true;
    }
    values
        .iter()
        .flat_map(|v| v.split(','))
        .map(|r| {
            r.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
        .any(|r| r.is_empty() || r == "*/*" || r == "application/*" || r == "application/json")
}

fn not_acceptable(path: &str) -> Response {
    error_response(
        StatusCode::NOT_ACCEPTABLE,
        Some("org.springframework.web.HttpMediaTypeNotAcceptableException"),
        "Could not find acceptable representation",
        path,
        HAL_JSON,
    )
}

fn content_type(headers: &HeaderMap) -> String {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string()
}

fn media_type(ct: &str) -> String {
    ct.split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

/// Parses a JSON request body into an [`Item`], producing Spring's 415/400 errors on bad input.
fn parse_item_body(
    headers: &HeaderMap,
    body: &Bytes,
    path: &str,
    accept: impl Fn(&str) -> bool,
) -> Result<Item, Box<Response>> {
    let ct = content_type(headers);
    if !accept(&media_type(&ct)) {
        return Err(Box::new(error_response(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Some("org.springframework.web.HttpMediaTypeNotSupportedException"),
            &format!("Content type '{ct}' not supported"),
            path,
            JSON,
        )));
    }
    let unreadable = |msg: String| {
        Box::new(error_response(
            StatusCode::BAD_REQUEST,
            Some("org.springframework.http.converter.HttpMessageNotReadableException"),
            &msg,
            path,
            JSON,
        ))
    };
    if body.iter().all(u8::is_ascii_whitespace) {
        return Err(unreadable("Required request body is missing".into()));
    }
    let value: Value = serde_json::from_slice(body)
        .map_err(|e| unreadable(format!("Could not read document: {e}")))?;
    Item::from_json(&value).map_err(|e| unreadable(format!("Could not read document: {e}")))
}

fn is_json(media: &str) -> bool {
    media == "application/json"
}

fn is_rest_json(media: &str) -> bool {
    media == "application/json"
        || media == "application/hal+json"
        || (media.starts_with("application/") && media.ends_with("+json"))
}

/// Spring's suffix pattern matching: `/carts/{customerId}` treats `a.b` as `a` (extension `b`).
fn strip_suffix(customer_id: &str) -> &str {
    customer_id
        .rfind('.')
        .map_or(customer_id, |pos| &customer_id[..pos])
}

// ----- health & metrics -----------------------------------------------------------------------

async fn health(State(state): State<AppState>) -> Response {
    let date = chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string();
    let db_ok = matches!(
        tokio::time::timeout(HEALTH_TIMEOUT, state.service.store().ping()).await,
        Ok(Ok(()))
    );
    json_response(
        StatusCode::OK,
        &json!({
            "health": [
                { "service": SERVICE_NAME, "status": "OK", "date": date },
                { "service": "carts-db", "status": if db_ok { "OK" } else { "err" }, "date": date },
            ]
        }),
    )
}

async fn metrics(State(state): State<AppState>) -> Response {
    with_body(StatusCode::OK, PROMETHEUS_TEXT, state.metrics.render())
}

// ----- carts ----------------------------------------------------------------------------------

async fn get_cart(
    State(state): State<AppState>,
    Path(customer_id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if !accepts_json(&headers) {
        return not_acceptable(uri.path());
    }
    match state.service.get_cart(strip_suffix(&customer_id)).await {
        Ok(cart) => json_response(StatusCode::OK, &cart),
        Err(e) => cart_error(e, uri.path()),
    }
}

async fn delete_cart(
    State(state): State<AppState>,
    Path(customer_id): Path<String>,
    uri: Uri,
) -> Response {
    match state.service.delete_cart(strip_suffix(&customer_id)).await {
        Ok(()) => empty(StatusCode::ACCEPTED),
        Err(e) => cart_error(e, uri.path()),
    }
}

async fn merge_carts(
    State(state): State<AppState>,
    Path(customer_id): Path<String>,
    Query(params): Query<Vec<(String, String)>>,
    uri: Uri,
) -> Response {
    let Some((_, session_id)) = params.iter().find(|(k, _)| k == "sessionId") else {
        return error_response(
            StatusCode::BAD_REQUEST,
            Some("org.springframework.web.bind.MissingServletRequestParameterException"),
            "Required String parameter 'sessionId' is not present",
            uri.path(),
            JSON,
        );
    };
    tracing::debug!("merge carts request received for ids: {customer_id} and {session_id}");
    match state.service.merge(&customer_id, session_id).await {
        Ok(()) => empty(StatusCode::ACCEPTED),
        Err(e) => cart_error(e, uri.path()),
    }
}

// ----- cart items -----------------------------------------------------------------------------

async fn get_items(
    State(state): State<AppState>,
    Path(customer_id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if !accepts_json(&headers) {
        return not_acceptable(uri.path());
    }
    match state.service.get_items(&customer_id).await {
        Ok(items) => json_response(StatusCode::OK, &items),
        Err(e) => cart_error(e, uri.path()),
    }
}

async fn get_item(
    State(state): State<AppState>,
    Path((customer_id, item_id)): Path<(String, String)>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if !accepts_json(&headers) {
        return not_acceptable(uri.path());
    }
    match state.service.get_item(&customer_id, &item_id).await {
        Ok(item) => json_response(StatusCode::OK, &item),
        Err(e) => cart_error(e, uri.path()),
    }
}

async fn add_item(
    State(state): State<AppState>,
    Path(customer_id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    let item = match parse_item_body(&headers, &body, uri.path(), is_json) {
        Ok(item) => item,
        Err(res) => return *res,
    };
    match state.service.add_item(&customer_id, item).await {
        Ok(item) => json_response(StatusCode::CREATED, &item),
        Err(e) => cart_error(e, uri.path()),
    }
}

async fn update_item(
    State(state): State<AppState>,
    Path(customer_id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    let item = match parse_item_body(&headers, &body, uri.path(), is_json) {
        Ok(item) => item,
        Err(res) => return *res,
    };
    match state.service.update_item(&customer_id, item).await {
        Ok(()) => empty(StatusCode::ACCEPTED),
        Err(e) => cart_error(e, uri.path()),
    }
}

async fn remove_item(
    State(state): State<AppState>,
    Path((customer_id, item_id)): Path<(String, String)>,
    uri: Uri,
) -> Response {
    match state.service.remove_item(&customer_id, &item_id).await {
        Ok(()) => empty(StatusCode::ACCEPTED),
        Err(e) => cart_error(e, uri.path()),
    }
}

// ----- Spring Data REST `/items` repository ---------------------------------------------------

fn base_url(headers: &HeaderMap) -> String {
    let get = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let proto = get("x-forwarded-proto").unwrap_or_else(|| "http".into());
    let host = get("x-forwarded-host")
        .or_else(|| get(header::HOST.as_str()))
        .unwrap_or_else(|| "localhost".into());
    format!("{proto}://{host}")
}

fn item_resource(item: &Item, base: &str) -> Value {
    let href = format!("{base}/items/{}", item.id.as_deref().unwrap_or_default());
    json!({
        "itemId": item.item_id,
        "quantity": item.quantity,
        "unitPrice": JavaFloat(item.unit_price),
        "_links": { "self": { "href": href }, "item": { "href": href } },
    })
}

async fn rest_root(headers: HeaderMap) -> Response {
    let base = base_url(&headers);
    hal_response(
        StatusCode::OK,
        json!({
            "_links": {
                "items": { "href": format!("{base}/items{{?page,size,sort}}"), "templated": true },
                "profile": { "href": format!("{base}/profile") },
            }
        }),
    )
}

async fn profile(headers: HeaderMap) -> Response {
    let base = base_url(&headers);
    hal_response(
        StatusCode::OK,
        json!({
            "_links": {
                "self": { "href": format!("{base}/profile") },
                "items": { "href": format!("{base}/profile/items") },
            }
        }),
    )
}

async fn profile_items(headers: HeaderMap) -> Response {
    let base = base_url(&headers);
    let doc = |value: &str| json!({ "value": value, "format": "TEXT" });
    let body = json!({
        "alps": {
            "version": "1.0",
            "descriptors": [
                {
                    "id": "item-representation",
                    "href": format!("{base}/profile/items"),
                    "descriptors": [
                        { "name": "itemId", "type": "SEMANTIC" },
                        { "name": "quantity", "type": "SEMANTIC" },
                        { "name": "unitPrice", "type": "SEMANTIC" },
                    ],
                },
                { "id": "create-items", "name": "items", "type": "UNSAFE", "rt": "#item-representation" },
                {
                    "id": "get-items", "name": "items", "type": "SAFE", "rt": "#item-representation",
                    "descriptors": [
                        { "name": "page", "doc": doc("The page to return."), "type": "SEMANTIC" },
                        { "name": "size", "doc": doc("The size of the page to return."), "type": "SEMANTIC" },
                        { "name": "sort", "doc": doc("The sorting criteria to use to calculate the content of the page."), "type": "SEMANTIC" },
                    ],
                },
                { "id": "update-item", "name": "item", "type": "IDEMPOTENT", "rt": "#item-representation" },
                { "id": "delete-item", "name": "item", "type": "IDEMPOTENT", "rt": "#item-representation" },
                { "id": "get-item", "name": "item", "type": "SAFE", "rt": "#item-representation" },
                { "id": "patch-item", "name": "item", "type": "UNSAFE", "rt": "#item-representation" },
            ],
        }
    });
    with_body(StatusCode::OK, ALPS_JSON, body.to_string())
}

fn sort_field(name: &str) -> Option<SortField> {
    match name.trim() {
        "id" => Some(SortField::Id),
        "itemId" => Some(SortField::ItemId),
        "quantity" => Some(SortField::Quantity),
        "unitPrice" => Some(SortField::UnitPrice),
        _ => None,
    }
}

/// Parses Spring Data's `page`, `size` and `sort=prop[,prop...][,asc|desc]` parameters.
pub fn page_request(params: &[(String, String)]) -> (PageRequest, Vec<String>) {
    let mut page = PageRequest {
        page: 0,
        size: DEFAULT_PAGE_SIZE,
        sort: Vec::new(),
    };
    let mut raw_sorts = Vec::new();
    for (key, value) in params {
        match key.as_str() {
            "page" => page.page = value.trim().parse().unwrap_or(0),
            "size" => {
                page.size = match value.trim().parse::<u64>() {
                    Ok(0) | Err(_) => DEFAULT_PAGE_SIZE,
                    Ok(n) => n.min(MAX_PAGE_SIZE),
                }
            }
            "sort" => {
                raw_sorts.push(value.clone());
                let mut parts: Vec<&str> = value.split(',').collect();
                let ascending = match parts.last().map(|p| p.trim().to_ascii_lowercase()) {
                    Some(d) if d == "desc" => {
                        parts.pop();
                        false
                    }
                    Some(d) if d == "asc" => {
                        parts.pop();
                        true
                    }
                    _ => true,
                };
                page.sort.extend(
                    parts
                        .into_iter()
                        .filter_map(sort_field)
                        .map(|field| Sort { field, ascending }),
                );
            }
            _ => {}
        }
    }
    (page, raw_sorts)
}

async fn list_items(
    State(state): State<AppState>,
    Query(params): Query<Vec<(String, String)>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let base = base_url(&headers);
    let (page, raw_sorts) = page_request(&params);
    let (items, total) = match state.service.store().find_items(&page).await {
        Ok(r) => r,
        Err(e) => return cart_error(CartError::Store(e), uri.path()),
    };
    let total_pages = total.div_ceil(page.size);
    let link = |p: u64| {
        let mut href = format!("{base}/items?page={p}&size={}", page.size);
        for s in &raw_sorts {
            href.push_str("&sort=");
            href.push_str(s);
        }
        json!({ "href": href })
    };
    let has_prev = page.page > 0;
    let has_next = page.page + 1 < total_pages;
    let mut links = serde_json::Map::new();
    if has_prev || has_next {
        links.insert("first".into(), link(0));
    }
    if has_prev {
        links.insert("prev".into(), link(page.page - 1));
    }
    links.insert("self".into(), json!({ "href": format!("{base}/items") }));
    if has_next {
        links.insert("next".into(), link(page.page + 1));
    }
    if has_prev || has_next {
        links.insert("last".into(), link(total_pages.saturating_sub(1)));
    }
    links.insert(
        "profile".into(),
        json!({ "href": format!("{base}/profile/items") }),
    );
    let embedded: Vec<Value> = items.iter().map(|i| item_resource(i, &base)).collect();
    hal_response(
        StatusCode::OK,
        json!({
            "_embedded": { "items": embedded },
            "_links": links,
            "page": {
                "size": page.size,
                "totalElements": total,
                "totalPages": total_pages,
                "number": page.page,
            },
        }),
    )
}

fn store_error(e: anyhow::Error, path: &str) -> Response {
    cart_error(CartError::Store(e), path)
}

async fn create_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    let mut item = match parse_item_body(&headers, &body, uri.path(), is_rest_json) {
        Ok(item) => item,
        Err(res) => return *res,
    };
    item.id = None;
    if item.item_id.is_none() {
        return cart_error(CartError::Validation, uri.path());
    }
    match state.service.store().save_item(item).await {
        Ok(saved) => {
            let base = base_url(&headers);
            let location = format!("{base}/items/{}", saved.id.as_deref().unwrap_or_default());
            let mut res = hal_response(StatusCode::CREATED, item_resource(&saved, &base));
            if let Ok(v) = HeaderValue::from_str(&location) {
                res.headers_mut().insert(header::LOCATION, v);
            }
            res
        }
        Err(e) => store_error(e, uri.path()),
    }
}

async fn get_item_resource(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    match state.service.store().find_item(&id).await {
        Ok(Some(item)) => hal_response(StatusCode::OK, item_resource(&item, &base_url(&headers))),
        Ok(None) => empty(StatusCode::NOT_FOUND),
        Err(e) => store_error(e, uri.path()),
    }
}

/// Spring Data REST returns the updated resource only when the client sent an `Accept` header.
fn update_response(headers: &HeaderMap, status_with_body: StatusCode, item: &Item) -> Response {
    if headers.contains_key(header::ACCEPT) {
        hal_response(status_with_body, item_resource(item, &base_url(headers)))
    } else if status_with_body == StatusCode::CREATED {
        empty(StatusCode::CREATED)
    } else {
        empty(StatusCode::NO_CONTENT)
    }
}

async fn put_item_resource(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    let mut item = match parse_item_body(&headers, &body, uri.path(), is_rest_json) {
        Ok(item) => item,
        Err(res) => return *res,
    };
    if item.item_id.is_none() {
        return cart_error(CartError::Validation, uri.path());
    }
    let store = state.service.store();
    let existed = match store.find_item(&id).await {
        Ok(found) => found.is_some(),
        Err(e) => return store_error(e, uri.path()),
    };
    item.id = Some(id);
    match store.save_item(item).await {
        Ok(saved) => {
            let status = if existed {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            let mut res = update_response(&headers, status, &saved);
            let location = format!(
                "{}/items/{}",
                base_url(&headers),
                saved.id.as_deref().unwrap_or_default()
            );
            if let Ok(v) = HeaderValue::from_str(&location) {
                res.headers_mut().insert(header::LOCATION, v);
            }
            res
        }
        Err(e) => store_error(e, uri.path()),
    }
}

async fn patch_item_resource(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    // Validate the media type and JSON syntax first, then merge only the supplied fields.
    if let Err(res) = parse_item_body(&headers, &body, uri.path(), is_rest_json) {
        return *res;
    }
    let patch: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let store = state.service.store();
    let existing = match store.find_item(&id).await {
        Ok(Some(item)) => item,
        Ok(None) => return empty(StatusCode::NOT_FOUND),
        Err(e) => return store_error(e, uri.path()),
    };
    let mut merged = serde_json::Map::new();
    merged.insert("itemId".into(), json!(existing.item_id));
    merged.insert("quantity".into(), json!(existing.quantity));
    merged.insert("unitPrice".into(), json!(existing.unit_price));
    if let Value::Object(fields) = patch {
        for (k, v) in fields {
            if k != "id" {
                merged.insert(k, v);
            }
        }
    }
    let mut item = match Item::from_json(&Value::Object(merged)) {
        Ok(item) => item,
        Err(msg) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                Some("org.springframework.http.converter.HttpMessageNotReadableException"),
                &format!("Could not read document: {msg}"),
                uri.path(),
                JSON,
            );
        }
    };
    if item.item_id.is_none() {
        return cart_error(CartError::Validation, uri.path());
    }
    item.id = existing.id;
    match store.save_item(item).await {
        Ok(saved) => update_response(&headers, StatusCode::OK, &saved),
        Err(e) => store_error(e, uri.path()),
    }
}

async fn delete_item_resource(
    State(state): State<AppState>,
    Path(id): Path<String>,
    method: Method,
    uri: Uri,
) -> Response {
    debug_assert_eq!(method, Method::DELETE);
    let store = state.service.store();
    match store.find_item(&id).await {
        Ok(Some(item)) => match store.delete_item(&item).await {
            Ok(()) => empty(StatusCode::NO_CONTENT),
            Err(e) => store_error(e, uri.path()),
        },
        Ok(None) => empty(StatusCode::NOT_FOUND),
        Err(e) => store_error(e, uri.path()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_header_negotiation() {
        let mut h = HeaderMap::new();
        assert!(accepts_json(&h));
        h.insert(
            header::ACCEPT,
            HeaderValue::from_static("application/hal+json"),
        );
        assert!(!accepts_json(&h));
        h.insert(
            header::ACCEPT,
            HeaderValue::from_static("text/html, application/json;q=0.9"),
        );
        assert!(accepts_json(&h));
        h.insert(header::ACCEPT, HeaderValue::from_static("*/*"));
        assert!(accepts_json(&h));
    }

    #[test]
    fn suffix_stripping() {
        assert_eq!(strip_suffix("a.b"), "a");
        assert_eq!(strip_suffix("a.b.c"), "a.b");
        assert_eq!(
            strip_suffix("579f21ae98684924944651bf"),
            "579f21ae98684924944651bf"
        );
    }

    #[test]
    fn page_params() {
        let params = vec![
            ("page".to_string(), "2".to_string()),
            ("size".to_string(), "5000".to_string()),
            ("sort".to_string(), "unitPrice,itemId,desc".to_string()),
            ("sort".to_string(), "bogus".to_string()),
        ];
        let (page, raw) = page_request(&params);
        assert_eq!(page.page, 2);
        assert_eq!(page.size, MAX_PAGE_SIZE);
        assert_eq!(
            page.sort,
            vec![
                Sort {
                    field: SortField::UnitPrice,
                    ascending: false
                },
                Sort {
                    field: SortField::ItemId,
                    ascending: false
                },
            ]
        );
        assert_eq!(raw.len(), 2);
        let (page, _) = page_request(&[("size".into(), "x".into()), ("page".into(), "-1".into())]);
        assert_eq!((page.page, page.size), (0, DEFAULT_PAGE_SIZE));
    }

    #[test]
    fn base_url_prefers_forwarded_headers() {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, HeaderValue::from_static("carts"));
        assert_eq!(base_url(&h), "http://carts");
        h.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        h.insert("x-forwarded-host", HeaderValue::from_static("shop.example"));
        assert_eq!(base_url(&h), "https://shop.example");
    }
}
