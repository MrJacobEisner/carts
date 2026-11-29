//! HTTP API, wire-compatible with the Java `CartsController`, `ItemsController` and `HealthCheckController`.

use crate::metrics::{self, Metrics};
use crate::model::{CartJson, ItemRequest};
use crate::service::{self, ServiceError};
use crate::store::Store;
use axum::body::Bytes;
use axum::extract::{OriginalUri, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{middleware, Router};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tower_http::normalize_path::{NormalizePath, NormalizePathLayer};
use tower_layer::Layer;

const JSON_UTF8: &str = "application/json;charset=UTF-8";
const PROMETHEUS_TEXT: &str = "text/plain; version=0.0.4;charset=utf-8";

pub struct AppState<S> {
    pub store: Arc<S>,
    pub metrics: Arc<Metrics>,
}

impl<S> Clone for AppState<S> {
    fn clone(&self) -> Self {
        AppState {
            store: self.store.clone(),
            metrics: self.metrics.clone(),
        }
    }
}

pub fn router<S: Store>(store: Arc<S>, metrics: Arc<Metrics>) -> Router {
    let state = AppState {
        store,
        metrics: metrics.clone(),
    };
    Router::new()
        .route(
            "/carts/{customerId}",
            get(get_cart::<S>).delete(delete_cart::<S>),
        )
        .route("/carts/{customerId}/merge", get(merge::<S>))
        .route(
            "/carts/{customerId}/items",
            get(get_items::<S>)
                .post(add_item::<S>)
                .patch(update_item::<S>),
        )
        .route(
            "/carts/{customerId}/items/{itemId}",
            get(get_item::<S>).delete(remove_item::<S>),
        )
        .route("/health", get(health::<S>))
        .route("/metrics", get(metrics_text::<S>))
        .route_layer(middleware::from_fn_with_state(metrics, metrics::track))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .with_state(state)
}

/// The full service; trailing slashes are ignored like Spring MVC's trailing-slash matching.
pub fn app<S: Store>(store: Arc<S>, metrics: Arc<Metrics>) -> NormalizePath<Router> {
    NormalizePathLayer::trim_trailing_slash().layer(router(store, metrics))
}

fn json<T: Serialize>(status: StatusCode, value: &T) -> Response {
    match serde_json::to_vec(value) {
        Ok(body) => (status, [(header::CONTENT_TYPE, JSON_UTF8)], body).into_response(),
        Err(e) => {
            tracing::error!(error = %e, "failed to serialize response");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Error body in the shape produced by Spring Boot's `BasicErrorController`.
struct ApiError {
    status: StatusCode,
    exception: Option<&'static str>,
    message: String,
}

impl ApiError {
    fn new(
        status: StatusCode,
        exception: Option<&'static str>,
        message: impl Into<String>,
    ) -> Self {
        ApiError {
            status,
            exception,
            message: message.into(),
        }
    }

    fn respond(self, path: &str) -> Response {
        #[derive(Serialize)]
        struct Body<'a> {
            timestamp: u64,
            status: u16,
            error: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            exception: Option<&'a str>,
            message: &'a str,
            path: &'a str,
        }
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or_default();
        json(
            self.status,
            &Body {
                timestamp,
                status: self.status.as_u16(),
                error: self.status.canonical_reason().unwrap_or(""),
                exception: self.exception,
                message: &self.message,
                path,
            },
        )
    }
}

impl From<ServiceError> for ApiError {
    fn from(e: ServiceError) -> Self {
        let status = StatusCode::INTERNAL_SERVER_ERROR;
        match e {
            ServiceError::ItemNotFound => ApiError::new(
                status,
                Some("java.lang.IllegalArgumentException"),
                "Cannot find item in cart",
            ),
            ServiceError::InvalidItem => ApiError::new(
                status,
                Some("javax.validation.ConstraintViolationException"),
                "No message available",
            ),
            ServiceError::Store(e) => {
                tracing::error!(error = %e, "store failure");
                ApiError::new(
                    status,
                    Some("org.springframework.dao.DataAccessResourceFailureException"),
                    e.to_string(),
                )
            }
        }
    }
}

fn reply<T: Serialize>(
    result: service::Result<T>,
    status: StatusCode,
    uri: &OriginalUri,
) -> Response {
    match result {
        Ok(value) => json(status, &value),
        Err(e) => ApiError::from(e).respond(uri.path()),
    }
}

fn accepted(result: service::Result<()>, uri: &OriginalUri) -> Response {
    match result {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(e) => ApiError::from(e).respond(uri.path()),
    }
}

/// Mirrors `@RequestBody` with `consumes = application/json`.
fn parse_item(headers: &HeaderMap, body: &Bytes) -> Result<ItemRequest, ApiError> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let essence = content_type.split(';').next().unwrap_or("").trim();
    if !essence.eq_ignore_ascii_case("application/json") {
        return Err(ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Some("org.springframework.web.HttpMediaTypeNotSupportedException"),
            format!("Content type '{content_type}' not supported"),
        ));
    }
    let unreadable = "org.springframework.http.converter.HttpMessageNotReadableException";
    if body.iter().all(u8::is_ascii_whitespace) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            Some(unreadable),
            "Required request body is missing",
        ));
    }
    serde_json::from_slice(body).map_err(|e| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            Some(unreadable),
            format!("Could not read document: {e}"),
        )
    })
}

async fn get_cart<S: Store>(
    State(st): State<AppState<S>>,
    Path(customer_id): Path<String>,
    uri: OriginalUri,
) -> Response {
    let result = service::cart(&*st.store, &customer_id).await;
    match result {
        Ok(cart) => json(
            StatusCode::OK,
            &CartJson {
                customer_id: &cart.customer_id,
            },
        ),
        Err(e) => ApiError::from(e).respond(uri.path()),
    }
}

async fn delete_cart<S: Store>(
    State(st): State<AppState<S>>,
    Path(customer_id): Path<String>,
    uri: OriginalUri,
) -> Response {
    accepted(service::delete_cart(&*st.store, &customer_id).await, &uri)
}

#[derive(Deserialize)]
struct MergeParams {
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
}

async fn merge<S: Store>(
    State(st): State<AppState<S>>,
    Path(customer_id): Path<String>,
    Query(params): Query<MergeParams>,
    uri: OriginalUri,
) -> Response {
    let Some(session_id) = params.session_id else {
        return ApiError::new(
            StatusCode::BAD_REQUEST,
            Some("org.springframework.web.bind.MissingServletRequestParameterException"),
            "Required String parameter 'sessionId' is not present",
        )
        .respond(uri.path());
    };
    tracing::debug!(%customer_id, %session_id, "merging carts");
    accepted(
        service::merge(&*st.store, &customer_id, &session_id).await,
        &uri,
    )
}

async fn get_items<S: Store>(
    State(st): State<AppState<S>>,
    Path(customer_id): Path<String>,
    uri: OriginalUri,
) -> Response {
    reply(
        service::items(&*st.store, &customer_id).await,
        StatusCode::OK,
        &uri,
    )
}

async fn get_item<S: Store>(
    State(st): State<AppState<S>>,
    Path((customer_id, item_id)): Path<(String, String)>,
    uri: OriginalUri,
) -> Response {
    reply(
        service::item(&*st.store, &customer_id, &item_id).await,
        StatusCode::OK,
        &uri,
    )
}

async fn add_item<S: Store>(
    State(st): State<AppState<S>>,
    Path(customer_id): Path<String>,
    uri: OriginalUri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    match parse_item(&headers, &body) {
        Ok(request) => reply(
            service::add_item(&*st.store, &customer_id, request).await,
            StatusCode::CREATED,
            &uri,
        ),
        Err(e) => e.respond(uri.path()),
    }
}

async fn update_item<S: Store>(
    State(st): State<AppState<S>>,
    Path(customer_id): Path<String>,
    uri: OriginalUri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    match parse_item(&headers, &body) {
        Ok(request) => accepted(
            service::update_item(&*st.store, &customer_id, request).await,
            &uri,
        ),
        Err(e) => e.respond(uri.path()),
    }
}

async fn remove_item<S: Store>(
    State(st): State<AppState<S>>,
    Path((customer_id, item_id)): Path<(String, String)>,
    uri: OriginalUri,
) -> Response {
    accepted(
        service::remove_item(&*st.store, &customer_id, &item_id).await,
        &uri,
    )
}

#[derive(Serialize)]
struct HealthCheck<'a> {
    service: &'a str,
    status: &'a str,
    date: &'a str,
}

#[derive(Serialize)]
struct Health<'a> {
    health: [HealthCheck<'a>; 2],
}

async fn health<S: Store>(State(st): State<AppState<S>>) -> Response {
    let format = time::macros::format_description!(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z"
    );
    let date = time::OffsetDateTime::now_utc()
        .format(&format)
        .unwrap_or_default();
    let db_status = match st.store.ping().await {
        Ok(()) => "OK",
        Err(e) => {
            tracing::warn!(error = %e, "database health check failed");
            "err"
        }
    };
    json(
        StatusCode::OK,
        &Health {
            health: [
                HealthCheck {
                    service: "carts",
                    status: "OK",
                    date: &date,
                },
                HealthCheck {
                    service: "carts-db",
                    status: db_status,
                    date: &date,
                },
            ],
        },
    )
}

async fn metrics_text<S: Store>(State(st): State<AppState<S>>) -> Response {
    (
        [(header::CONTENT_TYPE, PROMETHEUS_TEXT)],
        st.metrics.render(),
    )
        .into_response()
}

async fn not_found(uri: OriginalUri) -> Response {
    ApiError::new(StatusCode::NOT_FOUND, None, "No message available").respond(uri.path())
}

async fn method_not_allowed(method: axum::http::Method, uri: OriginalUri) -> Response {
    ApiError::new(
        StatusCode::METHOD_NOT_ALLOWED,
        Some("org.springframework.web.HttpRequestMethodNotSupportedException"),
        format!("Request method '{method}' not supported"),
    )
    .respond(uri.path())
}
