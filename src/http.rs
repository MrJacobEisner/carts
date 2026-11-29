//! HTTP API. Routes, status codes and bodies follow the Java service:
//!
//! | Method | Path                                | Status | Body                 |
//! |--------|-------------------------------------|--------|----------------------|
//! | GET    | /carts/{customerId}                 | 200    | `{"customerId": ..}` |
//! | DELETE | /carts/{customerId}                 | 202    | empty                |
//! | GET    | /carts/{customerId}/merge?sessionId | 202    | empty                |
//! | GET    | /carts/{customerId}/items           | 200    | `[Item, ...]`        |
//! | POST   | /carts/{customerId}/items           | 201    | `Item`               |
//! | PATCH  | /carts/{customerId}/items           | 202    | empty                |
//! | GET    | /carts/{customerId}/items/{itemId}  | 200    | `Item`               |
//! | DELETE | /carts/{customerId}/items/{itemId}  | 202    | empty                |
//! | GET    | /health                             | 200    | `{"health": [...]}`  |
//! | GET    | /metrics                            | 200    | Prometheus text      |
//!
//! Errors use Spring Boot 1.x's default error body:
//! `{"timestamp", "status", "error", "exception", "message", "path"}`.

use std::collections::HashMap;

use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use serde::Serialize;

use crate::metrics::{self, Metrics};
use crate::model::{CartView, InputError, Item, parse_item_input, strip_suffix_extension};
use crate::service::{CartService, ServiceError};

pub const JSON_CONTENT_TYPE: &str = "application/json;charset=UTF-8";

#[derive(Clone)]
pub struct AppState {
    pub service: CartService,
    pub metrics: Metrics,
}

/// Builds the application router. Wrap it with
/// [`tower_http::normalize_path::NormalizePathLayer`] (see [`app`]) to get
/// Spring's trailing-slash tolerance.
pub fn router(state: AppState) -> Router {
    Router::new()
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
        .route("/health", get(health))
        .route("/metrics", get(metrics_endpoint))
        .route_layer(middleware::from_fn_with_state(
            state.metrics.clone(),
            metrics::track,
        ))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(middleware::from_fn(render_errors))
        .with_state(state)
}

/// The router wrapped so that `/carts/c1/` is treated like `/carts/c1`.
pub fn app(state: AppState) -> tower_http::normalize_path::NormalizePath<Router> {
    use tower::Layer;
    tower_http::normalize_path::NormalizePathLayer::trim_trailing_slash().layer(router(state))
}

// ---------------------------------------------------------------------------
// Errors

/// Error details attached to a response; [`render_errors`] turns them into
/// the Spring Boot error JSON (which needs the request path).
#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: StatusCode,
    pub exception: Option<&'static str>,
    pub message: String,
}

impl ApiError {
    fn new(
        status: StatusCode,
        exception: Option<&'static str>,
        message: impl Into<String>,
    ) -> ApiError {
        ApiError {
            status,
            exception,
            message: message.into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> ApiError {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            Some("org.springframework.http.converter.HttpMessageNotReadableException"),
            message,
        )
    }
}

impl From<ServiceError> for ApiError {
    fn from(e: ServiceError) -> ApiError {
        match e {
            ServiceError::ItemNotFound => ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                Some("java.lang.IllegalArgumentException"),
                "Cannot find item in cart",
            ),
            ServiceError::InvalidItem => ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                Some("javax.validation.ConstraintViolationException"),
                "No message available",
            ),
            ServiceError::Database(err) => {
                tracing::error!(error = %err, "database error");
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Some("org.springframework.dao.DataAccessResourceFailureException"),
                    err.to_string(),
                )
            }
        }
    }
}

impl From<InputError> for ApiError {
    fn from(e: InputError) -> ApiError {
        ApiError::bad_request(e.0)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = self.status;
        (status, Extension(self)).into_response()
    }
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    timestamp: i64,
    status: u16,
    error: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    exception: Option<&'a str>,
    message: &'a str,
    path: &'a str,
}

async fn render_errors(req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let mut response = next.run(req).await;
    let Some(err) = response.extensions_mut().remove::<ApiError>() else {
        return response;
    };
    let body = ErrorBody {
        timestamp: chrono::Utc::now().timestamp_millis(),
        status: err.status.as_u16(),
        error: err.status.canonical_reason().unwrap_or(""),
        exception: err.exception,
        message: &err.message,
        path: &path,
    };
    let mut out = json_response(err.status, &body);
    if err.status == StatusCode::NOT_FOUND {
        // Spring Data REST's content negotiation made unmapped paths HAL.
        out.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/hal+json;charset=UTF-8"),
        );
    }
    // Keep headers such as `Allow` set by the handler.
    for (k, v) in response.headers() {
        if k != header::CONTENT_TYPE && k != header::CONTENT_LENGTH {
            out.headers_mut().insert(k.clone(), v.clone());
        }
    }
    out
}

async fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, None, "No message available")
}

async fn method_not_allowed(method: Method) -> ApiError {
    ApiError::new(
        StatusCode::METHOD_NOT_ALLOWED,
        Some("org.springframework.web.HttpRequestMethodNotSupportedException"),
        format!("Request method '{method}' not supported"),
    )
}

// ---------------------------------------------------------------------------
// Helpers

fn json_response<T: Serialize>(status: StatusCode, value: &T) -> Response {
    match serde_json::to_vec(value) {
        Ok(body) => {
            let mut r = Response::new(Body::from(body));
            *r.status_mut() = status;
            r.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(JSON_CONTENT_TYPE),
            );
            r
        }
        Err(e) => {
            tracing::error!(error = %e, "failed to serialise response");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn accepted() -> Response {
    StatusCode::ACCEPTED.into_response()
}

/// Spring's `consumes = application/json` check (parameters such as
/// `charset` are allowed). A missing header counted as
/// `null` in the error message.
fn require_json(headers: &HeaderMap) -> Result<(), ApiError> {
    let raw = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.trim().is_empty())
        .unwrap_or("null");
    let essence = raw.split(';').next().unwrap_or("").trim();
    if essence.eq_ignore_ascii_case("application/json") {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Some("org.springframework.web.HttpMediaTypeNotSupportedException"),
            format!("Content type '{raw}' not supported"),
        ))
    }
}

const ADD_SIGNATURE: &str = "public works.weave.socks.cart.entities.Item works.weave.socks.cart.controllers.ItemsController.addToCart(java.lang.String,works.weave.socks.cart.entities.Item)";
const UPDATE_SIGNATURE: &str = "public void works.weave.socks.cart.controllers.ItemsController.updateItem(java.lang.String,works.weave.socks.cart.entities.Item)";

fn read_item(
    headers: &HeaderMap,
    body: &Bytes,
    signature: &str,
) -> Result<crate::model::ItemInput, ApiError> {
    require_json(headers)?;
    if body.is_empty() {
        return Err(ApiError::bad_request(format!(
            "Required request body is missing: {signature}"
        )));
    }
    Ok(parse_item_input(body)?)
}

// ---------------------------------------------------------------------------
// Handlers

async fn get_cart(
    State(st): State<AppState>,
    Path(customer_id): Path<String>,
) -> Result<Response, ApiError> {
    let customer_id = strip_suffix_extension(&customer_id);
    let cart = st.service.cart(customer_id).await?;
    Ok(json_response(
        StatusCode::OK,
        &CartView {
            customer_id: &cart.customer_id,
        },
    ))
}

async fn delete_cart(
    State(st): State<AppState>,
    Path(customer_id): Path<String>,
) -> Result<Response, ApiError> {
    st.service
        .delete_cart(strip_suffix_extension(&customer_id))
        .await?;
    Ok(accepted())
}

async fn merge_carts(
    State(st): State<AppState>,
    Path(customer_id): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let Some(session_id) = params.get("sessionId") else {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            Some("org.springframework.web.bind.MissingServletRequestParameterException"),
            "Required String parameter 'sessionId' is not present",
        ));
    };
    tracing::debug!(customer_id, session_id, "merge carts");
    st.service.merge(&customer_id, session_id).await?;
    Ok(accepted())
}

async fn get_items(
    State(st): State<AppState>,
    Path(customer_id): Path<String>,
) -> Result<Response, ApiError> {
    let items: Vec<Option<Item>> = st.service.items(&customer_id).await?;
    Ok(json_response(StatusCode::OK, &items))
}

async fn add_item(
    State(st): State<AppState>,
    Path(customer_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let input = read_item(&headers, &body, ADD_SIGNATURE)?;
    let item = st.service.add_item(&customer_id, input).await?;
    tracing::debug!(customer_id, ?item, "added item");
    Ok(json_response(StatusCode::CREATED, &item))
}

async fn update_item(
    State(st): State<AppState>,
    Path(customer_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let input = read_item(&headers, &body, UPDATE_SIGNATURE)?;
    st.service.update_item(&customer_id, input).await?;
    Ok(accepted())
}

async fn get_item(
    State(st): State<AppState>,
    Path((customer_id, item_id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let item = st.service.get_item(&customer_id, &item_id).await?;
    Ok(json_response(StatusCode::OK, &item))
}

async fn remove_item(
    State(st): State<AppState>,
    Path((customer_id, item_id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    st.service.remove_item(&customer_id, &item_id).await?;
    Ok(accepted())
}

#[derive(Serialize)]
struct HealthCheck<'a> {
    service: &'a str,
    status: &'a str,
    date: &'a str,
}

async fn health(State(st): State<AppState>) -> Response {
    let date = chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string();
    let db_status = match st.service.repository().ping().await {
        Ok(()) => "OK",
        Err(e) => {
            tracing::warn!(error = %e, "health check: database unavailable");
            "err"
        }
    };
    let body = serde_json::json!({
        "health": [
            HealthCheck { service: "carts", status: "OK", date: &date },
            HealthCheck { service: "carts-db", status: db_status, date: &date },
        ]
    });
    json_response(StatusCode::OK, &body)
}

async fn metrics_endpoint(State(st): State<AppState>) -> Response {
    let mut r = Response::new(Body::from(st.metrics.render()));
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
    );
    r
}
