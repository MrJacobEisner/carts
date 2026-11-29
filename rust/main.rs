mod store;

use std::{
    env,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{MatchedPath, Path, Query, Request, State, rejection::JsonRejection},
    http::{StatusCode, header::CONTENT_TYPE},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{SecondsFormat, Utc};
use mongodb::{
    Client,
    bson::{Bson, doc, oid::ObjectId},
    options::ClientOptions,
};
use prometheus::{Encoder, HistogramOpts, HistogramVec, Registry, TextEncoder};
use serde::Deserialize;
use serde_json::{Value, json};
use store::{Item, ItemInput, Store, bson_id};

#[derive(Clone)]
struct App {
    store: Arc<Store>,
    registry: Registry,
    request_duration: HistogramVec,
}

#[derive(Debug)]
enum ApiError {
    Database(mongodb::error::Error),
    Body(JsonRejection),
    MissingItem,
}

impl From<mongodb::error::Error> for ApiError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Database(error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, error, message) = match self {
            Self::Database(cause) => {
                eprintln!("Cart database operation failed: {cause}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Internal Server Error",
                    "Cart database operation failed",
                )
            }
            Self::Body(rejection) if rejection.status() == StatusCode::UNSUPPORTED_MEDIA_TYPE => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Unsupported Media Type",
                "Expected application/json",
            ),
            Self::Body(_) => (StatusCode::BAD_REQUEST, "Bad Request", "Invalid cart item"),
            Self::MissingItem => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal Server Error",
                "Cannot find item in cart",
            ),
        };
        (
            status,
            Json(json!({
                "timestamp": Utc::now().timestamp_millis(),
                "status": status.as_u16(),
                "error": error,
                "message": message,
            })),
        )
            .into_response()
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let port = env::args()
        .find_map(|arg| arg.strip_prefix("--port=").map(str::to_owned))
        .or_else(|| env::var("PORT").or_else(|_| env::var("port")).ok())
        .unwrap_or_else(|| "8081".into())
        .parse::<u16>()?;
    let uri = env::var("MONGODB_URI").unwrap_or_else(|_| {
        let host = env::var("DB")
            .or_else(|_| env::var("db"))
            .unwrap_or_else(|_| "carts-db".into());
        format!("mongodb://{host}:27017/data")
    });
    let mut options = ClientOptions::parse(uri).await?;
    options
        .server_selection_timeout
        .get_or_insert(Duration::from_secs(10));
    let client = Client::with_options(options)?;
    let store = Arc::new(Store::new(
        client
            .default_database()
            .unwrap_or_else(|| client.database("data")),
    ));
    // Database readiness is reported by /health even if Mongo starts after carts.
    tokio::spawn({
        let store = Arc::clone(&store);
        async move {
            if let Err(error) = store.index().await {
                eprintln!("Unable to create the cart customer index: {error}");
            }
        }
    });
    let registry = Registry::new();
    let request_duration = HistogramVec::new(
        HistogramOpts::new("request_duration_seconds", "Request duration in seconds."),
        &["name", "method", "route", "status_code"],
    )?;
    registry.register(Box::new(request_duration.clone()))?;
    let legacy_duration = HistogramVec::new(
        HistogramOpts::new(
            "http_request_duration_seconds",
            "Request duration in seconds.",
        ),
        &["service", "method", "path", "status_code"],
    )?;
    registry.register(Box::new(legacy_duration.clone()))?;
    let app = App {
        store,
        registry,
        request_duration,
    };
    let router = Router::new()
        .route("/carts/{customerId}", get(get_cart).delete(delete_cart))
        .route(
            "/carts/{customerId}/items",
            get(list_items).post(add_item).patch(update_item),
        )
        .route(
            "/carts/{customerId}/items/{itemId}",
            get(get_item).delete(delete_item),
        )
        .route("/carts/{customerId}/merge", get(merge_cart))
        .route("/health", get(health))
        .route("/metrics", get(metrics))
        .layer(middleware::from_fn_with_state(
            (app.request_duration.clone(), legacy_duration),
            monitor,
        ))
        .with_state(app);
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port))).await?;
    eprintln!("Carts listening on {}", listener.local_addr()?);
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
}

async fn shutdown() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate()).expect("could not listen for SIGTERM");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}

async fn get_cart(
    State(app): State<App>,
    Path(customer_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let _lock = app.store.lock(&customer_id).await;
    let cart = app.store.cart(&customer_id).await?;
    Ok(Json(json!({"customerId": cart.customer_id})))
}

async fn delete_cart(
    State(app): State<App>,
    Path(customer_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let _lock = app.store.lock(&customer_id).await;
    app.store.delete_cart(&customer_id).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn list_items(
    State(app): State<App>,
    Path(customer_id): Path<String>,
) -> Result<Json<Vec<ItemInput>>, ApiError> {
    let _lock = app.store.lock(&customer_id).await;
    let cart = app.store.cart(&customer_id).await?;
    let items = app.store.contents(&cart).await?;
    Ok(Json(items.into_iter().map(ItemInput::from).collect()))
}

async fn get_item(
    State(app): State<App>,
    Path((customer_id, item_id)): Path<(String, String)>,
) -> Result<Json<ItemInput>, ApiError> {
    let _lock = app.store.lock(&customer_id).await;
    let cart = app.store.cart(&customer_id).await?;
    let item = find_item(app.store.contents(&cart).await?, &item_id)?;
    Ok(Json(item.into()))
}

async fn add_item(
    State(app): State<App>,
    Path(customer_id): Path<String>,
    body: Result<Json<ItemInput>, JsonRejection>,
) -> Result<(StatusCode, Json<ItemInput>), ApiError> {
    let Json(input) = body.map_err(ApiError::Body)?;
    let _lock = app.store.lock(&customer_id).await;
    let cart = app.store.cart(&customer_id).await?;
    let items = app.store.contents(&cart).await?;
    let saved = match items.into_iter().find(|item| item.item_id == input.item_id) {
        Some(mut item) => {
            item.quantity = item.quantity.wrapping_add(1);
            app.store.set_quantity(&item, item.quantity).await?;
            item
        }
        None => {
            let id = input
                .id
                .as_deref()
                .map(bson_id)
                .unwrap_or_else(|| Bson::ObjectId(ObjectId::new()));
            let item = app.store.save_item(id, input).await?;
            app.store.attach(&cart, &item).await?;
            item
        }
    };
    Ok((StatusCode::CREATED, Json(saved.into())))
}

async fn update_item(
    State(app): State<App>,
    Path(customer_id): Path<String>,
    body: Result<Json<ItemInput>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    let Json(input) = body.map_err(ApiError::Body)?;
    let _lock = app.store.lock(&customer_id).await;
    let cart = app.store.cart(&customer_id).await?;
    let item = find_item(app.store.contents(&cart).await?, &input.item_id)?;
    app.store.set_quantity(&item, input.quantity).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn delete_item(
    State(app): State<App>,
    Path((customer_id, item_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let _lock = app.store.lock(&customer_id).await;
    let cart = app.store.cart(&customer_id).await?;
    let item = find_item(app.store.contents(&cart).await?, &item_id)?;
    app.store.remove(&cart, &item).await?;
    Ok(StatusCode::ACCEPTED)
}

fn find_item(items: Vec<Item>, item_id: &str) -> Result<Item, ApiError> {
    items
        .into_iter()
        .find(|item| item.item_id == item_id)
        .ok_or(ApiError::MissingItem)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergeQuery {
    session_id: String,
}

async fn merge_cart(
    State(app): State<App>,
    Path(customer_id): Path<String>,
    Query(query): Query<MergeQuery>,
) -> Result<StatusCode, ApiError> {
    let _locks = app.store.lock_pair(&customer_id, &query.session_id).await;
    app.store.merge(&customer_id, &query.session_id).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn health(State(app): State<App>) -> Json<Value> {
    let date = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let database_ok = app
        .store
        .database
        .run_command(doc! { "ping": 1 }, None)
        .await
        .is_ok();
    Json(json!({"health": [
        {"service": "carts", "status": "OK", "date": date},
        {"service": "carts-db", "status": if database_ok { "OK" } else { "err" }, "date": date}
    ]}))
}

async fn monitor(
    State((duration, legacy_duration)): State<(HistogramVec, HistogramVec)>,
    request: Request,
    next: Next,
) -> Response {
    let timestamp = Instant::now();
    let method = request.method().clone();
    let route = request.extensions().get::<MatchedPath>().cloned();
    let response = next.run(request).await;
    if let Some(route) = route {
        let status = response.status().as_str();
        let labels = ["carts", method.as_str(), route.as_str(), status];
        let elapsed = timestamp.elapsed().as_secs_f64();
        duration.with_label_values(&labels).observe(elapsed);
        legacy_duration.with_label_values(&labels).observe(elapsed);
    }
    response
}

async fn metrics(State(app): State<App>) -> Response {
    let encoder = TextEncoder::new();
    match encoder.encode_to_string(&app.registry.gather()) {
        Ok(body) => ([(CONTENT_TYPE, encoder.format_type())], body).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
